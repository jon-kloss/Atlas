//! File-owned evidence and shared resource identities. The resource's
//! context is the unit root, not the path of whichever file happened to
//! introduce it. Neither a symbol nor a single file owns the resource.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use atlas_adapt::resource::{Site, extract};
use atlas_core::{EdgeKind, FileKind, NodeFlags, NodeId, NodeKind, RepoPath, Result};
use atlas_graph::{EdgeRow, NodeRow, SiteRow, Store, WriteTx};
use atlas_walk::{FileEntry, Tree};

use crate::nodes::container_row;

/// Only a completed pass (including one with zero matches) writes "1".
/// Missing or empty means the next full walk must also visit unchanged files.
pub(crate) const COMPLETE: &str = "resource_projection";

fn script(f: &FileEntry) -> bool {
    matches!(
        f.lang,
        atlas_core::Lang::TypeScript | atlas_core::Lang::Tsx | atlas_core::Lang::JavaScript
    )
}

/// Identity and unit of a file in this walk, independent of route rules.
pub(crate) struct Source<'a> {
    context: Option<&'a RepoPath>,
    file: NodeId,
    path: &'a RepoPath,
}

impl<'a> Source<'a> {
    pub fn new(tree: &'a Tree, paths: &'a [RepoPath], ids: &[NodeId], i: usize) -> Self {
        Self {
            context: tree.file_unit[i].map(|u| &tree.units[u].root),
            file: ids[i],
            path: &paths[i],
        }
    }

    pub fn script(&self, f: &FileEntry, bytes: &[u8]) -> Vec<Site> {
        if !script(f) || f.flags.contains(NodeFlags::VIA_LINK) {
            return Vec::new();
        }
        self.extract(bytes)
    }

    /// SQL has no parse stage. Unchanged scripts also bypass that stage
    /// when adopting an older index. Retry a failed or stale read next walk.
    pub fn read(&self, root: &Path, f: &FileEntry, complete: &mut bool) -> Vec<Site> {
        if !(script(f) || self.path.as_bytes().ends_with(b".sql"))
            || !f.parse
            || f.is_symlink
            || matches!(f.kind, FileKind::Generated | FileKind::Vendored)
            || !(f.flags
                & (NodeFlags::GENERATED
                    | NodeFlags::VENDORED
                    | NodeFlags::MINIFIED
                    | NodeFlags::VIA_LINK
                    | NodeFlags::LFS_POINTER))
                .is_empty()
        {
            return Vec::new();
        }
        let Some(bytes) = source_bytes(root, f) else {
            *complete = false;
            return Vec::new();
        };
        self.extract(&bytes)
    }

    fn extract(&self, bytes: &[u8]) -> Vec<Site> {
        sites(
            self.context.unwrap_or(&RepoPath::root()),
            self.file,
            self.path,
            bytes,
        )
    }
}

/// The script path uses the parse stage's bytes on cache hits and misses.
fn sites(context: &RepoPath, file: NodeId, path: &RepoPath, bytes: &[u8]) -> Vec<Site> {
    std::str::from_utf8(bytes).map_or_else(|_| Vec::new(), |s| extract(context, file, path, s))
}

/// SQL has no grammar in the parser and unchanged legacy files have no
/// parse pass. Inspect only a bounded regular file matching the walk hash.
fn source_bytes(root: &Path, f: &FileEntry) -> Option<Vec<u8>> {
    let hash = f.hash?;
    let path = root.join(&f.rel_path);
    if !std::fs::symlink_metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(f.size.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 == f.size && blake3::hash(&bytes).as_bytes() == &hash).then_some(bytes)
}

type Key = (RepoPath, String);

struct Record {
    id: NodeId,
    parent: Option<NodeId>,
    owners: usize,
}

/// Kept by the writer across parse batches and by the updater across
/// edits. Rebuild from the committed store on a failed update, like taken.
#[derive(Default)]
pub(crate) struct Resources {
    records: BTreeMap<Key, Record>,
    touched: BTreeSet<Key>,
    by_file: HashMap<NodeId, BTreeSet<Key>>,
}

#[derive(Default)]
pub(crate) struct Batch {
    pub nodes: Vec<NodeRow>,
    pub removed: Vec<NodeId>,
    /// Outgoing rows to refresh in the live graph, including the source
    /// resource of a Receives edge whose consumer changed or disappeared.
    pub sources: BTreeSet<NodeId>,
    files: BTreeMap<NodeId, Rows>,
}

#[derive(Default)]
struct Rows {
    pub edges: Vec<EdgeRow>,
    pub sites: Vec<SiteRow>,
}

impl Batch {
    /// Call after upserting new files and before deleting old ones. A
    /// deleted file must still have a store number to clear its sites.
    pub fn write(&self, tx: &mut WriteTx<'_>) -> Result<()> {
        if !self.nodes.is_empty() {
            tx.upsert_nodes(&self.nodes)?;
        }
        for (&file, rows) in &self.files {
            tx.replace_resource_edges(file, &rows.edges, &rows.sites)?;
        }
        tx.delete_nodes(&self.removed)
    }
}

impl Resources {
    pub fn load(store: &Store) -> Result<Self> {
        let mut rows = Vec::new();
        store.for_each_node(&[NodeKind::Resource], |n| rows.push(n))?;
        let mut state = Self::default();
        for row in rows {
            let key = (row.path, row.name);
            let mut owners = 0;
            let incoming = store
                .edges_to(row.id)?
                .into_iter()
                .filter(|e| {
                    matches!(
                        e.kind,
                        EdgeKind::Reads
                            | EdgeKind::Writes
                            | EdgeKind::Sends
                            | EdgeKind::ConfiguredBy
                    )
                })
                .map(|e| e.src);
            let outgoing = store
                .edges_from(row.id)?
                .into_iter()
                .filter(|e| e.kind == EdgeKind::Receives)
                .map(|e| e.dst);
            for file in incoming.chain(outgoing) {
                if state.by_file.entry(file).or_default().insert(key.clone()) {
                    owners += 1;
                }
            }
            if owners == 0 {
                state.touched.insert(key.clone());
            }
            state.records.insert(
                key,
                Record {
                    id: row.id,
                    parent: row.parent,
                    owners,
                },
            );
        }
        Ok(state)
    }

    /// Call once per changed, removed or skipped file, even for zero hits.
    /// Keep old keys reserved until finish so a consumer moving between
    /// files in the same transaction cannot change the resource's id.
    pub fn replace(
        &mut self,
        batch: &mut Batch,
        file: NodeId,
        unit: Option<NodeId>,
        sites: Vec<Site>,
        taken: &mut HashSet<NodeId>,
    ) {
        if let Some(keys) = self.by_file.remove(&file) {
            for key in keys {
                let record = self.records.get_mut(&key).expect("known resource");
                record.owners -= 1;
                batch.sources.insert(record.id);
                self.touched.insert(key);
            }
        } else if sites.is_empty() {
            return;
        }

        batch.sources.insert(file);
        let mut lines = BTreeSet::new();
        let mut edges = BTreeMap::new();
        for site in sites {
            debug_assert_eq!(site.file, file);
            let key = (
                site.resource.context.clone(),
                site.resource.qualified_name(),
            );
            let record = self.records.entry(key.clone()).or_insert_with(|| {
                let mut id = site.resource.initial_id();
                let mut salt = 0;
                while !taken.insert(id) {
                    salt += 1;
                    id = NodeId::derive_salted(&key.0, &key.1, NodeKind::Resource, salt);
                }
                batch.nodes.push(container_row(
                    id,
                    unit,
                    NodeKind::Resource,
                    &key.0,
                    key.1.clone(),
                ));
                Record {
                    id,
                    parent: unit,
                    owners: 0,
                }
            });
            if record.parent != unit {
                record.parent = unit;
                batch.nodes.push(container_row(
                    record.id,
                    unit,
                    NodeKind::Resource,
                    &key.0,
                    key.1.clone(),
                ));
            }
            if self.by_file.entry(file).or_default().insert(key) {
                record.owners += 1;
            }
            let (src, dst) = site.endpoints(record.id);
            let kind = site.kind;
            batch.sources.insert(src);
            // edge_site represents distinct source lines, even when the
            // extractor can distinguish multiple byte positions on one line.
            if lines.insert(SiteRow {
                file,
                line: site.line,
                src,
                dst,
                kind,
            }) {
                let edge = edges.entry((src, dst, kind)).or_insert(EdgeRow {
                    src,
                    dst,
                    kind,
                    confidence: site.confidence,
                    count: 0,
                });
                edge.count += 1;
            }
        }
        batch.files.insert(
            file,
            Rows {
                edges: edges.into_values().collect(),
                sites: lines.into_iter().collect(),
            },
        );
    }

    pub fn finish(&mut self, batch: &mut Batch) {
        for key in std::mem::take(&mut self.touched) {
            if self.records[&key].owners == 0 {
                let record = self.records.remove(&key).expect("known resource");
                batch.sources.remove(&record.id);
                batch.removed.push(record.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_salted_resource_survives_a_warm_load_and_a_change_of_owner() {
        let root = RepoPath::root();
        let path = RepoPath::try_from("app.ts").unwrap();
        let file = NodeId::derive(&path, "", NodeKind::File);
        let observations = sites(&root, file, &path, b"process.env.PORT;");
        let collision = observations[0].resource.initial_id();
        let mut taken = HashSet::from([file, collision]);
        let mut state = Resources::default();
        let mut first = Batch::default();
        state.replace(&mut first, file, None, observations, &mut taken);
        state.finish(&mut first);
        let salted = first.nodes[0].id;
        assert_ne!(salted, collision);
        let mut store = Store::in_memory().unwrap();
        store
            .write(|tx| {
                tx.upsert_nodes(&[container_row(
                    file,
                    None,
                    NodeKind::File,
                    &path,
                    "app.ts".into(),
                )])?;
                first.write(tx)
            })
            .unwrap();
        let mut state = Resources::load(&store).unwrap();
        taken.remove(&collision);
        let other = RepoPath::try_from("worker.ts").unwrap();
        let next = NodeId::derive(&other, "", NodeKind::File);
        let mut edit = Batch::default();
        state.replace(&mut edit, file, None, vec![], &mut taken);
        state.replace(
            &mut edit,
            next,
            None,
            sites(&root, next, &other, b"process.env.PORT;"),
            &mut taken,
        );
        state.finish(&mut edit);
        assert!(edit.nodes.is_empty() && edit.removed.is_empty());
        assert_eq!(edit.files[&next].edges[0].dst, salted);
    }
}
