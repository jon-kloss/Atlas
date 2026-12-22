//! Incremental updates (SDD 18.2, story #82): bring the store up to date
//! after a watcher batch or a branch switch without indexing again.
//!
//! The rule that keeps this honest: an update writes what the cold index
//! ([`crate::index_cold`]) would write if it ran over the same store on the
//! same tree. So every step here is the cold index's own step, fed with the
//! whole current listing where the cold index would see the whole listing:
//!
//! - The listing is patched from [`atlas_walk::walk_paths`] over the touched
//!   paths, or replaced by a full [`atlas_walk::walk`] when `atlas.toml`
//!   changed, the batch is large or a symlink is involved.
//! - Units, the containment tree and identity are recomputed over the whole
//!   listing when a path was added or removed, or a manifest changed. A
//!   content-only save skips them: no id can change.
//! - Only files whose walk row differs from the stored row are written, and
//!   only those that are parsed are read again (through the parse cache).
//!
//! First-commit times come from the last history walk, which the session
//! runs again in the background when `HEAD` moves ([`Updater::store_history`]).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use atlas_core::identity::{
    FileAssignment, Known, KnownContainer, Rename, Seen, SeenContainer, assign_containers,
    assign_files, assign_symbols,
};
use atlas_core::{AtlasError, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Result, Subkind};
use atlas_git::{FirstCommits, GitRepo, NO_COMMIT_TIME};
use atlas_graph::schema::meta_key;
use atlas_graph::{Graph, NodeRow, Store};
use atlas_parse::{FileParse, Queries, ThreadCtx};
use atlas_walk::{
    ChangeBatch, FileEntry, Tree, Unit, WalkOptions, build_tree, discover_units,
    units::disk_reader, units::is_manifest, walk, walk_paths,
};
use rayon::prelude::*;

use crate::cache::{StoreCache, flush, now_secs};
use crate::change::{GraphChange, Moved};
use crate::cold::{PARSE_FLAGS, PROBLEM_METRICS, hex, parse_one, unhex20};
use crate::nodes::{
    apply_parse, base_name, container_row, file_row, known_keys, parent_id, parse_metrics,
    parsed_keys, problem_metrics, should_parse, skipped_problem, symbol_rows, walk_metrics,
};
use crate::{resources, text};

/// A batch naming more paths than this is handled by a full walk diffed
/// against the listing (story #82: a branch switch at scale).
pub const FULL_WALK_PATHS: usize = 5_000;

/// Stack per parse worker, as in the cold index.
const WORKER_STACK: usize = 8 << 20;

/// Files whose `.gitignore`-like rules or attributes change what the walk
/// lists in their folder.
const FOLDER_RULE_FILES: &[&[u8]] = &[b".gitignore", b".ignore", b".gitattributes"];

/// The repository's Atlas settings.
const CONFIG_PATH: &[u8] = b".atlas/atlas.toml";

/// What one update did, for reports and tests. Never stored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UpdateStats {
    /// The listing was replaced by a full walk.
    pub full_walk: bool,
    /// Units, tree and identity were recomputed.
    pub restructured: bool,
    /// Files listed by the walk of this update.
    pub files_walked: u64,
    /// Files read and given a parse result: hits plus misses.
    pub files_parsed: u64,
    pub cache_hits: u64,
    /// Files run through tree-sitter.
    pub cache_misses: u64,
    /// Rows the write transaction changed (SQLite's change count).
    pub rows_changed: u64,
    pub ms: f64,
}

/// The result of one update.
pub(crate) struct Outcome {
    pub change: GraphChange,
    /// The same change for [`Graph::apply`].
    pub graph: atlas_graph::GraphChange,
    pub stats: UpdateStats,
    /// `HEAD` moved: first-commit times must be read again.
    pub head_moved: bool,
    /// What re-resolution wrote, when links are kept (story #306).
    pub links: Option<crate::links_update::LinkOutcome>,
    /// Registrations also have a file projection in sessions without a resolver.
    pub entry_files: Vec<NodeId>,
    pub resource_sources: Vec<NodeId>,
}

/// The incremental state of one repository: the listing as last written,
/// with the rows the store holds for it.
pub(crate) struct Updater {
    root: PathBuf,
    repo_name: String,
    threads: usize,
    parse_cache: bool,
    queries: std::sync::Arc<Queries>,
    pool: rayon::ThreadPool,
    git: Option<GitRepo>,
    head: Option<[u8; 20]>,
    max_parse: u64,
    /// Sorted by path; `paths` and `ids` are parallel.
    files: Vec<FileEntry>,
    paths: Vec<RepoPath>,
    ids: Vec<NodeId>,
    /// The stored row of every listed file, and of every unit and module.
    stored: HashMap<NodeId, NodeRow>,
    containers: HashMap<NodeId, NodeRow>,
    units: Vec<Unit>,
    tree: Tree,
    /// Every id in the store, symbols included (identity's "in use").
    taken: HashSet<NodeId>,
    resources: resources::Resources,
    /// Links and the paths they lead to: a batch touching either side is
    /// handled by a full walk.
    links: Vec<(RepoPath, RepoPath)>,
    /// First-commit times of the last history walk, by path; empty while a
    /// walk for a new `HEAD` runs.
    first_times: HashMap<RepoPath, i64>,
    /// The `HEAD` the last history walk was started for: a ref change that
    /// leaves `HEAD` where it is starts none.
    history_for: Option<[u8; 20]>,
    /// `containers` by kind and path, built when first asked; cleared when
    /// `containers` changes.
    container_ids: std::cell::OnceCell<HashMap<(NodeKind, RepoPath), NodeId>>,
    /// An update failed after it changed this state: read it again from
    /// the store before the next one.
    stale: bool,
    /// The full-text index is filled: keep it current (story #315).
    text: bool,
    /// A background fill of the full-text index runs (story #436): keep
    /// the words of every file written, though the table is not complete.
    text_fill: bool,
    /// Keep edges current (story #306): parse with references and
    /// re-resolve in each update's transaction.
    pub(crate) link_state: Option<crate::links_update::LinkState>,
}

fn store_err(e: impl std::fmt::Display) -> AtlasError {
    AtlasError::Store(e.to_string())
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

/// Whether two rows of one file agree on everything the walk decides. The
/// parse stage owns `PARSE_FLAGS` and may turn a source file into a test.
fn walk_fields_equal(walk: &NodeRow, stored: &NodeRow) -> bool {
    let mask = !PARSE_FLAGS.bits();
    let subkind_ok = walk.subkind == stored.subkind
        || (walk.subkind == Subkind::from(atlas_core::FileKind::Source)
            && stored.subkind == Subkind::from(atlas_core::FileKind::Test));
    walk.id == stored.id
        && walk.parent == stored.parent
        && walk.kind == stored.kind
        && subkind_ok
        && walk.name == stored.name
        && walk.path == stored.path
        && walk.lang == stored.lang
        && walk.content_hash == stored.content_hash
        && walk.flags.bits() & mask == stored.flags.bits() & mask
}

/// The indexes of `paths` (sorted) at or below `t`: `t` itself, then the
/// run of paths that start with `t/`. Paths such as `t.rs` sort between the
/// two and are not included.
fn indexes_under(paths: &[RepoPath], t: &RepoPath) -> Vec<usize> {
    if t.is_root() {
        return (0..paths.len()).collect();
    }
    let mut out = Vec::new();
    let at = paths.partition_point(|p| p < t);
    if paths.get(at) == Some(t) {
        out.push(at);
    }
    let mut slash = t.as_bytes().to_vec();
    slash.push(b'/');
    let below = paths.partition_point(|p| p.as_bytes() < slash.as_slice());
    let len = paths[below..].partition_point(|p| p.starts_with(t));
    out.extend(below..below + len);
    out
}

/// Whether `p` is one of `targets` or lies below one.
fn under_any(targets: &HashSet<&RepoPath>, p: &RepoPath) -> bool {
    let mut cur = Some(p.clone());
    while let Some(c) = cur {
        if targets.contains(&c) {
            return true;
        }
        cur = c.parent();
    }
    false
}

/// The new listing of one update, with what is known about how it came.
struct Step {
    /// Sorted by path; `paths` parallel.
    files: Vec<FileEntry>,
    paths: Vec<RepoPath>,
    /// `Some` when the paths are the old ones: the indexes whose entry
    /// changed. `None` when paths were added or removed.
    dirty_hint: Option<Vec<usize>>,
    /// Indexes whose entry is new or differs from the old entry at the same
    /// path, sorted.
    changed: Vec<usize>,
    /// The ids of the old listing (parallel to `paths` when `dirty_hint`
    /// is `Some`).
    old_ids: Vec<NodeId>,
    renames: Vec<Rename>,
    info: Option<atlas_git::RepoInfo>,
    git_changed: bool,
    full: bool,
    walk_complete: bool,
    /// `HEAD` after this update.
    head: Option<[u8; 20]>,
    stats: UpdateStats,
    started: Instant,
}

/// Rows and metrics of one file, as the cold index would leave them.
struct FileWrite {
    row: NodeRow,
    metrics: Vec<(NodeId, MetricKey, f64)>,
    /// Problem metrics are cleared first (a fixed file loses them).
    clear_problems: bool,
    /// New symbol rows, when the file was parsed.
    symbols: Option<Vec<NodeRow>>,
    /// The file had symbols that must go (not parsed any more, or a read
    /// error on a parse).
    drop_symbols: bool,
    /// The stored symbols (before this write) had a `TEST` one: inline
    /// tests in a Rust source file (issue #479).
    was_inline: bool,
}

fn any_test(rows: &[NodeRow]) -> bool {
    rows.iter().any(|s| s.flags.contains(NodeFlags::TEST))
}

impl Updater {
    /// The state of `store` as the cold index left it. An update with a root
    /// rescan brings it up to the tree on disk.
    pub(crate) fn load(
        root: &Path,
        threads: usize,
        parse_cache: bool,
        store: &Store,
    ) -> Result<Updater> {
        let queries = std::sync::Arc::new(Queries::new().map_err(AtlasError::Parse)?);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .stack_size(WORKER_STACK)
            .build()
            .map_err(|e| AtlasError::Invalid(format!("thread pool: {e}")))?;
        let git = atlas_git::open(root)?;
        let (head, stored, containers, taken) = read_store(store)?;
        let repo_name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "repository".into());
        Ok(Updater {
            root: root.to_path_buf(),
            repo_name,
            threads,
            parse_cache,
            queries,
            pool,
            git,
            head,
            max_parse: WalkOptions::new(root).max_parse_bytes,
            files: Vec::new(),
            paths: Vec::new(),
            ids: Vec::new(),
            stored,
            containers,
            units: Vec::new(),
            tree: Tree::default(),
            taken,
            resources: resources::Resources::load(store)?,
            links: Vec::new(),
            first_times: HashMap::new(),
            history_for: None,
            container_ids: std::cell::OnceCell::new(),
            stale: false,
            text: text::complete(store)?,
            text_fill: false,
            link_state: None,
        })
    }

    fn walk_options(&self) -> WalkOptions {
        let mut o = WalkOptions::new(&self.root);
        o.threads = self.threads;
        o
    }

    /// The largest file parsed, as the repository's config sets it.
    /// The compiled queries, shared with the background text fill so it
    /// compiles none of its own (shutdown never waits for a compile).
    pub(crate) fn queries(&self) -> std::sync::Arc<Queries> {
        std::sync::Arc::clone(&self.queries)
    }

    pub(crate) fn max_parse(&self) -> u64 {
        self.max_parse
    }

    /// A background fill of the full-text index starts (`true`) or ends:
    /// while it runs every update writes the words of the files it writes.
    pub(crate) fn set_text_fill(&mut self, on: bool, store: &Store) -> Result<()> {
        self.text_fill = on;
        self.text = on || text::complete(store)?;
        Ok(())
    }

    /// Apply one watcher batch.
    pub(crate) fn update(
        &mut self,
        store: &mut Store,
        graph: &Graph,
        batch: &ChangeBatch,
    ) -> Result<Outcome> {
        let started = Instant::now();
        let mut stats = UpdateStats::default();
        if self.stale {
            let (head, stored, containers, taken) = read_store(store)?;
            self.head = head;
            self.stored = stored;
            self.containers = containers;
            self.taken = taken;
            self.resources = resources::Resources::load(store)?;
            self.files.clear();
            self.paths.clear();
            self.ids.clear();
            self.units.clear();
            self.tree = Tree::default();
            self.text = self.text_fill || text::complete(store)?;
            self.stale = false;
        }
        // The listing is taken out for the update and put back at the end.
        // On an error it stays empty, so the next update walks everything
        // and diffs against the stored rows, which the failed transaction
        // left as they were.
        let old_files = std::mem::take(&mut self.files);
        let old_paths = std::mem::take(&mut self.paths);
        let old_ids = std::mem::take(&mut self.ids);

        // Git: where HEAD is now, and the renames since the last update.
        let mut info = None;
        let mut renames: Vec<Rename> = Vec::new();
        // `self` changes only once the update is stored, so a failed update
        // is retried with the same renames.
        let mut new_head = self.head;
        if batch.git_changed {
            if self.git.is_none() {
                self.git = atlas_git::open(&self.root)?;
            }
            info = self.git.as_ref().and_then(|g| g.info().ok());
            let head = info.as_ref().and_then(|i| i.head);
            if let (Some(repo), Some(new), Some(old)) = (&self.git, head, self.head)
                && new != old
            {
                // A failure only loses rename detection, as in the cold index.
                renames = atlas_git::renames_since(repo, old, new).unwrap_or_default();
            }
            if head.is_some() {
                new_head = head;
            }
        }

        // What to walk.
        let mut targets: Vec<RepoPath> = batch
            .changed
            .iter()
            .chain(&batch.removed)
            .chain(&batch.rescan)
            .map(|p| match p.file_name() {
                Some(n) if FOLDER_RULE_FILES.contains(&n) => p.parent().unwrap_or_default(),
                _ => p.clone(),
            })
            .collect();
        targets.sort();
        targets.dedup();
        let mut full = old_files.is_empty()
            || targets.len() > FULL_WALK_PATHS
            || targets
                .iter()
                .any(|t| t.is_root() || t.as_bytes() == CONFIG_PATH)
            || self.links_involved(&targets);
        let mut walked = None;
        if !full && !targets.is_empty() {
            let rels: Vec<PathBuf> = targets.iter().map(|t| t.to_os(Path::new(""))).collect();
            let w = walk_paths(&self.walk_options(), &rels);
            if w.files.iter().any(|f| f.is_symlink) {
                full = true;
            } else {
                walked = Some(w);
            }
        }

        // `changed`: indexes of the new listing whose entry is new or differs
        // from the old entry at its path.
        let mut walk_complete = true;
        let (files, paths, dirty_hint, changed): (
            Vec<FileEntry>,
            Vec<RepoPath>,
            Option<Vec<usize>>,
            Vec<usize>,
        ) = if full {
            stats.full_walk = true;
            let w = walk(&self.walk_options());
            self.max_parse = w
                .config
                .index
                .max_parse_bytes
                .unwrap_or(WalkOptions::new(&self.root).max_parse_bytes);
            let listed = w.files.len();
            let (files, paths) = to_listing(w.files);
            walk_complete = w.errors.is_empty() && files.len() == listed;
            stats.files_walked = files.len() as u64;
            let changed: Vec<usize> = (0..files.len())
                .filter(|&i| match old_paths.binary_search(&paths[i]) {
                    Ok(k) => files[i] != old_files[k],
                    Err(_) => true,
                })
                .collect();
            let dirty = (paths == old_paths).then(|| changed.clone());
            (files, paths, dirty, changed)
        } else if let Some(w) = walked {
            self.max_parse = w
                .config
                .index
                .max_parse_bytes
                .unwrap_or(WalkOptions::new(&self.root).max_parse_bytes);
            let listed = w.files.len();
            let (wf, wp) = to_listing(w.files);
            walk_complete = w.errors.is_empty() && wf.len() == listed;
            // Only what lies under a target replaces the listing (the
            // walk also lists `.gitattributes` above the targets).
            let target_set: HashSet<&RepoPath> = targets.iter().collect();
            let fresh: Vec<(FileEntry, RepoPath)> = wf
                .into_iter()
                .zip(wp)
                .filter(|(_, p)| under_any(&target_set, p))
                .collect();
            stats.files_walked = fresh.len() as u64;
            let mut drop = vec![false; old_paths.len()];
            for t in &targets {
                for i in indexes_under(&old_paths, t) {
                    drop[i] = true;
                }
            }
            let dropped: Vec<&RepoPath> = old_paths
                .iter()
                .zip(&drop)
                .filter_map(|(p, d)| d.then_some(p))
                .collect();
            let same = dropped.len() == fresh.len()
                && dropped.iter().zip(&fresh).all(|(a, (_, b))| *a == b);
            if same {
                let mut files = old_files;
                let mut dirty = Vec::new();
                let mut it = fresh.into_iter();
                for (i, d) in drop.iter().enumerate() {
                    if *d
                        && let Some((f, _)) = it.next()
                        && f != files[i]
                    {
                        dirty.push(i);
                        files[i] = f;
                    }
                }
                (files, old_paths, Some(dirty.clone()), dirty)
            } else {
                let new_flags: Vec<bool> = fresh
                    .iter()
                    .map(|(f, p)| match old_paths.binary_search(p) {
                        Ok(k) => *f != old_files[k],
                        Err(_) => true,
                    })
                    .collect();
                let mut merged: Vec<(FileEntry, RepoPath, bool)> = old_files
                    .into_iter()
                    .zip(old_paths)
                    .zip(&drop)
                    .filter(|(_, d)| !**d)
                    .map(|((f, p), _)| (f, p, false))
                    .collect();
                merged.extend(
                    fresh
                        .into_iter()
                        .zip(new_flags)
                        .map(|((f, p), c)| (f, p, c)),
                );
                merged.sort_by(|a, b| a.1.cmp(&b.1));
                let changed = merged
                    .iter()
                    .enumerate()
                    .filter_map(|(i, m)| m.2.then_some(i))
                    .collect();
                let (files, paths) = merged.into_iter().map(|(f, p, _)| (f, p)).unzip();
                (files, paths, None, changed)
            }
        } else {
            (old_files, old_paths, Some(Vec::new()), Vec::new())
        };

        let result = self.reconcile(
            store,
            graph,
            Step {
                files,
                paths,
                dirty_hint,
                changed,
                old_ids,
                renames,
                info,
                git_changed: batch.git_changed,
                full,
                walk_complete,
                head: new_head,
                stats,
                started,
            },
        );
        match result {
            Ok(mut o) => {
                if new_head != self.head {
                    // Times of the old HEAD must not reach new files.
                    self.first_times.clear();
                    self.head = new_head;
                }
                o.head_moved = new_head.is_some() && self.history_for != new_head;
                if o.head_moved {
                    self.history_for = new_head;
                }
                Ok(o)
            }
            Err(e) => {
                self.stale = true;
                if let Some(l) = &mut self.link_state {
                    l.invalidate();
                }
                Err(e)
            }
        }
    }

    /// Bring the store, and this state, to the listing in `step`.
    fn reconcile(&mut self, store: &mut Store, graph: &Graph, step: Step) -> Result<Outcome> {
        let Step {
            files,
            paths,
            dirty_hint,
            changed,
            old_ids,
            renames,
            info,
            git_changed,
            full,
            walk_complete,
            head,
            mut stats,
            started,
        } = step;
        // Existing current-schema indexes can predate the resource pass.
        // On the initial walk, backfill observations without rewriting
        // unchanged file rows, cached parses, registrations or call sites.
        let backfill = full && store.meta(resources::COMPLETE)?.as_deref() != Some("1");
        let mut resources_complete = walk_complete;
        // Units, tree and identity, when the set of paths or a manifest
        // changed.
        let same_paths = dirty_hint.is_some();
        let manifest_touched = match &dirty_hint {
            Some(d) => d.iter().any(|&i| is_manifest(&paths[i])),
            None => true,
        };
        let restructure = !same_paths || manifest_touched;
        let mut tree_changed = false;
        let mut fa: Option<FileAssignment> = None;
        let mut container_rows: Vec<NodeRow> = Vec::new();
        let mut container_added: Vec<NodeId> = Vec::new();
        let mut container_moved: Vec<Moved> = Vec::new();
        let mut container_removed: Vec<NodeId> = Vec::new();
        let mut units = None;
        let mut tree = None;
        if restructure {
            stats.restructured = true;
            let u = discover_units(&files, &self.repo_name, &disk_reader(&self.root));
            let t = build_tree(&files, &u);
            tree_changed = !same_paths || u != self.units || t != self.tree;
            if tree_changed {
                let known: Vec<Known> = self.known_files();
                let a = if same_paths {
                    FileAssignment {
                        ids: old_ids.clone(),
                        ..FileAssignment::default()
                    }
                } else {
                    let seen: Vec<Seen> = paths
                        .iter()
                        .zip(&files)
                        .map(|(p, f)| Seen {
                            path: p.clone(),
                            content_hash: f.hash,
                        })
                        .collect();
                    let taken = &self.taken;
                    assign_files(&known, &seen, &renames, &|id| taken.contains(&id))
                };
                let known_c: Vec<KnownContainer> = self
                    .containers
                    .values()
                    .map(|r| KnownContainer {
                        id: r.id,
                        path: r.path.clone(),
                        kind: r.kind,
                    })
                    .collect();
                let mut seen_c: Vec<SeenContainer> = t
                    .units
                    .iter()
                    .map(|u| SeenContainer {
                        path: u.root.clone(),
                        kind: NodeKind::Unit,
                    })
                    .collect();
                seen_c.extend(t.modules.iter().map(|m| SeenContainer {
                    path: m.path.clone(),
                    kind: NodeKind::Module,
                }));
                let taken = &self.taken;
                let ca =
                    assign_containers(&known_c, &seen_c, &known, &a, &|id| taken.contains(&id));
                let (unit_ids, module_ids) = ca.ids.split_at(t.units.len());
                for (i, u) in t.units.iter().enumerate() {
                    let parent = parent_id(t.unit_parent[i], unit_ids, module_ids);
                    container_rows.push(container_row(
                        unit_ids[i],
                        parent,
                        NodeKind::Unit,
                        &u.root,
                        u.name.clone(),
                    ));
                }
                for (i, m) in t.modules.iter().enumerate() {
                    let parent = parent_id(m.parent, unit_ids, module_ids);
                    container_rows.push(container_row(
                        module_ids[i],
                        parent,
                        NodeKind::Module,
                        &m.path,
                        base_name(&m.path),
                    ));
                }
                container_added = ca.added.iter().map(|&i| ca.ids[i as usize]).collect();
                container_moved = ca
                    .moved
                    .iter()
                    .map(|m| Moved {
                        id: m.id,
                        from: m.from.clone(),
                        to: m.to.clone(),
                    })
                    .collect();
                container_removed = ca.removed.clone();
                fa = Some(a);
            }
            units = Some(u);
            tree = Some(t);
        }
        let ids: Vec<NodeId> = match &fa {
            Some(a) => a.ids.clone(),
            None => old_ids,
        };
        let file_added: Vec<NodeId> = fa
            .as_ref()
            .map(|a| a.added.iter().map(|&i| a.ids[i as usize]).collect())
            .unwrap_or_default();
        // As in the cold index, ids given out now count as taken before any
        // symbol gets one. Kept and moved ids are in the set already.
        self.taken.extend(file_added.iter().copied());
        self.taken.extend(container_added.iter().copied());
        let tree_ref = tree.as_ref().unwrap_or(&self.tree);
        let container_ids_by_tree = |p: atlas_walk::Parent| -> Option<NodeId> {
            // Parent ids come from the rows just made, or the stored tree.
            match p {
                atlas_walk::Parent::None => None,
                atlas_walk::Parent::Unit(i) => {
                    Some(self.container_id(tree_ref, &container_rows, true, i))
                }
                atlas_walk::Parent::Module(i) => {
                    Some(self.container_id(tree_ref, &container_rows, false, i))
                }
            }
        };

        // Which files to look at again: those whose entry changed and, when
        // the tree changed, those with a new id, path or parent. Any other
        // file's walk row is the one already stored.
        let dirty: Vec<usize> = if tree_changed {
            let mut is_changed = vec![false; files.len()];
            for &i in &changed {
                is_changed[i] = true;
            }
            (0..files.len())
                .filter(|&i| {
                    is_changed[i]
                        || self.stored.get(&ids[i]).is_none_or(|s| {
                            s.path != paths[i]
                                || s.parent != container_ids_by_tree(tree_ref.file_parent[i])
                        })
                })
                .collect()
        } else {
            dirty_hint.clone().unwrap_or_default()
        };
        let dirty = if backfill {
            (0..files.len()).collect()
        } else {
            dirty
        };
        let parse_flags: Vec<bool> = dirty
            .iter()
            .map(|&i| should_parse(&files[i], &self.queries))
            .collect();
        let mut writes: Vec<(usize, FileWrite)> = Vec::new();
        let mut new_symbol_ids: Vec<NodeId> = Vec::new();
        let mut gone_symbol_ids: Vec<NodeId> = Vec::new();
        let mut symbols_changed: Vec<NodeId> = Vec::new();
        let mut to_parse: Vec<(usize, NodeRow)> = Vec::new();
        // Words of parsed files, and the files whose old words go.
        let mut words = text::Batch::default();
        // Parses with references, for re-resolution (story #306).
        let mut parses: HashMap<NodeId, FileParse> = HashMap::new();
        let mut entries = crate::entries::Entries::default();
        let mut observations = Vec::new();
        for (k, &i) in dirty.iter().enumerate() {
            let f = &files[i];
            let id = ids[i];
            let parent = container_ids_by_tree(tree_ref.file_parent[i]);
            let row = file_row(id, parent, &paths[i], f, parse_flags[k], &self.queries);
            let stored = self.stored.get(&id);
            if parse_flags[k] {
                let same = stored.is_some_and(|s| {
                    walk_fields_equal(&row, s) && !s.flags.contains(NodeFlags::NOT_PARSED)
                });
                if !same {
                    to_parse.push((i, row));
                } else if backfill {
                    let source = resources::Source::new(tree_ref, &paths, &ids, i);
                    observations.push((i, source.read(&self.root, f, &mut resources_complete)));
                }
                continue;
            }
            let mut metrics = Vec::with_capacity(6);
            walk_metrics(id, f, &mut metrics);
            if stored == Some(&row) {
                // A link or unread file keeps its row when what it shows
                // changes: its sizes may still have.
                let same = graph.ix(id).is_some_and(|x| {
                    metrics
                        .iter()
                        .all(|(_, k, v)| graph.metric(*k, x).map(|g| g as f32) == Some(*v as f32))
                });
                if same {
                    if backfill {
                        let source = resources::Source::new(tree_ref, &paths, &ids, i);
                        observations.push((i, source.read(&self.root, f, &mut resources_complete)));
                    }
                    continue;
                }
            }
            let source = resources::Source::new(tree_ref, &paths, &ids, i);
            observations.push((i, source.read(&self.root, f, &mut resources_complete)));
            let problem = skipped_problem(f, &self.queries, self.max_parse);
            if stored.is_some_and(|s| s.flags.contains(NodeFlags::ENTRY_POINT)) {
                entries.forget(store, id)?;
            }
            problem_metrics(id, problem.as_ref(), &mut metrics);
            let mut was_inline = false;
            if stored.is_some() {
                words.forget.push(id);
                let old = store.symbols_of(id)?;
                was_inline = any_test(&old);
                if !old.is_empty() {
                    symbols_changed.push(id);
                    gone_symbol_ids.extend(old.iter().map(|s| s.id));
                }
            }
            writes.push((
                i,
                FileWrite {
                    row,
                    metrics,
                    clear_problems: true,
                    symbols: None,
                    drop_symbols: stored.is_some(),
                    was_inline,
                },
            ));
        }

        // Parse on the pool, in file order.
        let cache = self.parse_cache.then(|| StoreCache::open(store));
        let parsed: Vec<crate::cold::ParseResult> = {
            let (root, max_parse, queries, cache) =
                (&self.root, self.max_parse, &self.queries, cache.as_ref());
            let files = &files;
            let text_on = self.text;
            let refs = self.link_state.is_some();
            self.pool.install(|| {
                to_parse
                    .par_iter()
                    .map_init(
                        || {
                            let mut ctx = ThreadCtx::new(queries);
                            ctx.text = text_on;
                            ctx.refs = refs;
                            ctx
                        },
                        |ctx, (i, _)| {
                            parse_one(
                                root,
                                max_parse,
                                queries,
                                cache,
                                ctx,
                                &files[*i],
                                (
                                    crate::entries::Location::new(tree_ref, &paths, *i),
                                    resources::Source::new(tree_ref, &paths, &ids, *i),
                                ),
                            )
                        },
                    )
                    .collect()
            })
        };
        for ((i, mut row), result) in to_parse.into_iter().zip(parsed) {
            let id = ids[i];
            let known = self.stored.contains_key(&id);
            if self
                .stored
                .get(&id)
                .is_some_and(|s| s.flags.contains(NodeFlags::ENTRY_POINT))
            {
                entries.forget(store, id)?;
            }
            let mut metrics = Vec::with_capacity(6);
            if known {
                words.forget.push(id);
            }
            match result {
                Err(problem) => {
                    resources_complete = false;
                    observations.push((i, Vec::new()));
                    // As the cold index: the walk row, not parsed, the old
                    // metrics of a known file kept but for the problem.
                    row.flags.insert(NodeFlags::NOT_PARSED);
                    if !known {
                        walk_metrics(id, &files[i], &mut metrics);
                    }
                    problem_metrics(id, Some(&problem), &mut metrics);
                    let mut was_inline = false;
                    if known {
                        let old = store.symbols_of(id)?;
                        was_inline = any_test(&old);
                        gone_symbol_ids.extend(old.iter().map(|s| s.id));
                        symbols_changed.push(id);
                    }
                    writes.push((
                        i,
                        FileWrite {
                            row,
                            metrics,
                            clear_problems: true,
                            symbols: None,
                            drop_symbols: known,
                            was_inline,
                        },
                    ));
                }
                Ok((fp, hash, len, cached, routes, sites)) => {
                    observations.push((i, sites));
                    stats.files_parsed += 1;
                    if cached {
                        stats.cache_hits += 1;
                    } else {
                        stats.cache_misses += 1;
                    }
                    problem_metrics(id, fp.problem.as_ref(), &mut metrics);
                    apply_parse(&mut row, &fp, hash);
                    let mut old = if known {
                        store.symbols_of(id)?
                    } else {
                        Vec::new()
                    };
                    let old_ids: Vec<NodeId> = old.iter().map(|s| s.id).collect();
                    let sa = {
                        let known_k = known_keys(&mut old);
                        let parsed_k = parsed_keys(&fp);
                        let taken = &self.taken;
                        assign_symbols(id, &paths[i], &known_k, &parsed_k, &|x| taken.contains(&x))
                    };
                    self.taken.extend(sa.ids.iter().copied());
                    words.add(id, &fp, &sa.ids);
                    let mut rows = Vec::with_capacity(fp.symbols.len());
                    symbol_rows(&row, &fp, &sa.ids, &mut rows);
                    entries.bind(&mut row, &mut rows, routes, &mut self.taken);
                    parse_metrics(id, &fp, &sa.ids, len, &mut metrics);
                    let mut a = old.clone();
                    let mut b = rows.clone();
                    a.sort_by_key(|r| r.id);
                    b.sort_by_key(|r| r.id);
                    let unchanged = known && a == b;
                    let was_inline = any_test(&a);
                    if !unchanged {
                        symbols_changed.push(id);
                        let keep: HashSet<NodeId> = sa.ids.iter().copied().collect();
                        gone_symbol_ids.extend(old_ids.into_iter().filter(|x| !keep.contains(x)));
                        new_symbol_ids.extend(sa.ids.iter().copied());
                    }
                    writes.push((
                        i,
                        FileWrite {
                            row,
                            metrics,
                            clear_problems: true,
                            symbols: (!unchanged).then_some(rows),
                            drop_symbols: known && !unchanged,
                            was_inline,
                        },
                    ));
                    if self.link_state.is_some() {
                        parses.insert(id, fp);
                    }
                }
            }
        }

        // First-commit times of files with a new id or a new path.
        let removed_files: Vec<NodeId> = fa.as_ref().map(|a| a.removed.clone()).unwrap_or_default();
        let file_moved: Vec<Moved> = fa
            .as_ref()
            .map(|a| {
                a.moved
                    .iter()
                    .map(|m| Moved {
                        id: m.id,
                        from: m.from.clone(),
                        to: m.to.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut extra_metrics: Vec<(NodeId, MetricKey, f64)> = Vec::new();
        if let Some(a) = fa.as_ref().filter(|_| head == self.head) {
            let at: HashMap<NodeId, usize> = a
                .added
                .iter()
                .map(|&i| (a.ids[i as usize], i as usize))
                .collect();
            let mut todo: Vec<(NodeId, &RepoPath)> =
                at.iter().map(|(id, &i)| (*id, &paths[i])).collect();
            todo.extend(file_moved.iter().map(|m| (m.id, &m.to)));
            todo.sort();
            for (id, p) in todo {
                if let Some(&t) = self.first_times.get(p)
                    && t != NO_COMMIT_TIME
                {
                    extra_metrics.push((id, MetricKey::FirstCommitTime, t as f64));
                }
            }
        }

        // Containers that changed.
        let mut container_upserts: Vec<NodeRow> = Vec::new();
        if tree_changed {
            for r in &container_rows {
                if self.containers.get(&r.id) != Some(r) {
                    container_upserts.push(r.clone());
                }
            }
        }

        // Meta.
        let mut meta: Vec<(&str, String)> = Vec::new();
        if full || git_changed {
            let (config, _) = atlas_walk::load_config(&self.root);
            let info = info.or_else(|| self.git.as_ref().and_then(|g| g.info().ok()));
            let repo_id = atlas_git::repo_id(config.id.as_deref(), info.as_ref(), &self.root);
            if store.meta(meta_key::REPO_ID)?.as_deref() != Some(repo_id.as_str()) {
                meta.push((meta_key::REPO_ID, repo_id));
            }
        }
        if let Some(h) = head {
            let h = hex(&h);
            if store.meta(meta_key::LAST_INDEXED_COMMIT)?.as_deref() != Some(h.as_str()) {
                meta.push((meta_key::LAST_INDEXED_COMMIT, h));
            }
        }

        if !resources_complete {
            meta.push((resources::COMPLETE, String::new()));
        } else if backfill {
            meta.push((resources::COMPLETE, "1".into()));
        }

        let mut resource_batch = resources::Batch::default();
        for (i, sites) in observations {
            let unit = tree_ref.file_unit[i]
                .map(|u| self.container_id(tree_ref, &container_rows, true, u));
            self.resources
                .replace(&mut resource_batch, ids[i], unit, sites, &mut self.taken);
        }
        // Symbols of removed files leave the taken set too.
        for id in &removed_files {
            self.resources
                .replace(&mut resource_batch, *id, None, Vec::new(), &mut self.taken);
            if self
                .stored
                .get(id)
                .is_some_and(|s| s.flags.contains(NodeFlags::ENTRY_POINT))
            {
                entries.forget(store, *id)?;
            }
            for s in store.symbols_of(*id)? {
                gone_symbol_ids.push(s.id);
            }
        }

        let mut aliases: Vec<(RepoPath, NodeId)> = file_moved
            .iter()
            .chain(&container_moved)
            .map(|m| (m.from.clone(), m.id))
            .collect();
        aliases.sort();
        let (new_entries, hit_keys) = cache.as_ref().map(StoreCache::drain).unwrap_or_default();
        let now = now_secs();
        let file_rows: Vec<NodeRow> = writes.iter().map(|(_, w)| w.row.clone()).collect();
        words.forget.extend(removed_files.iter().copied());
        // A file that became a test file, or stopped being one, changes the
        // Tests edges and counts of the measure stage (story #458) even
        // when no link row changes: the measures must read as stale. So
        // does a Rust file that gained or lost inline tests (issue #479).
        entries.finish();
        self.resources.finish(&mut resource_batch);
        // A registration alone can change unused results and the catalogue
        // without changing any resolver reference.
        let measure_change = if self.link_state.is_some() {
            let mut flip = !entries.files.is_empty();
            for (_, w) in &writes {
                let now_test = w.row.flags.contains(NodeFlags::TEST);
                let old = store.node(w.row.id)?;
                if old
                    .as_ref()
                    .is_some_and(|o| o.flags.contains(NodeFlags::TEST) != now_test)
                {
                    flip = true;
                    break;
                }
                // Inline tests count only in a non-test Rust file; the old
                // symbols were read when the write was planned.
                if now_test
                    || w.row.lang != atlas_core::Lang::Rust
                    || (w.symbols.is_none() && !w.drop_symbols)
                {
                    continue;
                }
                let now_inline = w.symbols.as_deref().is_some_and(any_test);
                if now_inline != w.was_inline {
                    flip = true;
                    break;
                }
            }
            flip.then(|| crate::measure::links_version(store))
                .transpose()?
        } else {
            None
        };
        let mut link_plan = match self.link_state.as_mut() {
            Some(l) => Some(
                l.plan(
                    store,
                    crate::links_update::Touched {
                        written: writes
                            .iter()
                            .map(|(_, w)| crate::links_update::WrittenFile {
                                row: &w.row,
                                symbols: w.symbols.as_deref(),
                                drop_symbols: w.drop_symbols,
                                parse: parses.get(&w.row.id),
                            })
                            .collect(),
                        removed: &removed_files,
                        containers_changed: !container_upserts.is_empty()
                            || !container_removed.is_empty(),
                    },
                )?,
            ),
            None => None,
        };
        let before = store.raw_connection().total_changes();
        // Node rows first, then the rows that name them by number (text,
        // links), then deletes: a removed node's number is needed to find
        // its rows, and a kept symbol keeps its number (story #385).
        store.write(|tx| {
            entries.clear(tx)?;
            flush(tx, &new_entries, &hit_keys, now)?;
            if self.text {
                text::forget(tx, &words)?;
            }
            tx.upsert_nodes(&container_upserts)?;
            tx.upsert_nodes(&file_rows)?;
            for (_, w) in &writes {
                if let Some(s) = &w.symbols {
                    tx.upsert_nodes(s)?;
                }
            }
            for (_, w) in &writes {
                if w.drop_symbols {
                    let keep: Vec<NodeId> = w
                        .symbols
                        .as_deref()
                        .unwrap_or_default()
                        .iter()
                        .map(|r| r.id)
                        .collect();
                    tx.retain_symbols_of(w.row.id, &keep)?;
                }
            }
            entries.insert(tx)?;
            resource_batch.write(tx)?;
            if self.text {
                text::insert(tx, &words)?;
            }
            if let Some(p) = &mut link_plan {
                p.write(tx)?;
            }
            if let Some(v) = measure_change {
                tx.set_meta(crate::measure::LINKS_VERSION, &(v + 1).to_string())?;
            }
            tx.delete_nodes(&removed_files)?;
            tx.delete_nodes(&container_removed)?;
            tx.add_aliases(&aliases)?;
            let clear: Vec<NodeId> = writes
                .iter()
                .filter(|(_, w)| w.clear_problems)
                .map(|(_, w)| w.row.id)
                .collect();
            tx.delete_metrics(&clear, PROBLEM_METRICS)?;
            for (_, w) in &writes {
                tx.set_metrics(&w.metrics)?;
            }
            tx.set_metrics(&extra_metrics)?;
            for (k, v) in &meta {
                tx.set_meta(k, v)?;
            }
            Ok(())
        })?;
        stats.rows_changed = store
            .raw_connection()
            .total_changes()
            .saturating_sub(before);

        // The change for the in-memory graph and for listeners.
        let mut change = GraphChange::default();
        let mut gc = atlas_graph::GraphChange::default();
        for id in entries.removed.iter().chain(&resource_batch.removed) {
            self.taken.remove(id);
        }
        gc.removed.extend(resource_batch.removed);
        gc.upserted.extend(resource_batch.nodes);
        gc.removed.extend(entries.removed);
        gc.upserted.extend(entries.nodes);
        gc.removed.extend(removed_files.iter().copied());
        gc.removed.extend(container_removed.iter().copied());
        gc.upserted.extend(container_upserts.iter().cloned());
        let added_set: HashSet<NodeId> =
            file_added.iter().chain(&container_added).copied().collect();
        for (_, w) in &writes {
            let id = w.row.id;
            if self.stored.get(&id) != Some(&w.row) && !added_set.contains(&id) {
                change.updated.push(id);
            }
            gc.upserted.push(w.row.clone());
            if let Some(s) = &w.symbols {
                gc.symbols.push((id, s.clone()));
            } else if w.drop_symbols {
                gc.symbols.push((id, Vec::new()));
            }
            if w.clear_problems {
                for k in PROBLEM_METRICS {
                    if !w.metrics.iter().any(|(_, mk, _)| mk == k) {
                        gc.metrics.push((id, *k, None));
                    }
                }
            }
            for (n, k, v) in &w.metrics {
                // A function's complexity lives in the store only: the
                // in-memory graph holds structure nodes, and `apply`
                // refuses a metric for any other node.
                if *k == MetricKey::Complexity {
                    continue;
                }
                gc.metrics.push((*n, *k, Some(*v)));
                if *k == MetricKey::Loc && !added_set.contains(n) {
                    let old = graph
                        .ix(*n)
                        .and_then(|x| graph.metric(MetricKey::Loc, x))
                        .unwrap_or(f64::NAN);
                    if old.is_finite() && old != *v {
                        change.size_changed.push((*n, old as u32, *v as u32));
                    }
                }
            }
        }
        for (n, k, v) in &extra_metrics {
            gc.metrics.push((*n, *k, Some(*v)));
        }
        for r in &container_upserts {
            if !added_set.contains(&r.id) {
                change.updated.push(r.id);
            }
        }
        change.added = added_set.iter().copied().collect();
        change.removed = removed_files
            .iter()
            .chain(&container_removed)
            .copied()
            .collect();
        change.moved = file_moved.into_iter().chain(container_moved).collect();
        change.symbols_changed = symbols_changed;
        change.normalise();

        // The new state.
        for id in removed_files.iter().chain(&container_removed) {
            self.taken.remove(id);
            self.stored.remove(id);
            self.containers.remove(id);
        }
        let kept: HashSet<NodeId> = new_symbol_ids.into_iter().collect();
        for id in &gone_symbol_ids {
            if !kept.contains(id) {
                self.taken.remove(id);
            }
        }
        if !container_upserts.is_empty() || !container_removed.is_empty() {
            self.container_ids = std::cell::OnceCell::new();
        }
        for r in container_upserts {
            self.taken.insert(r.id);
            self.containers.insert(r.id, r);
        }
        for (_, w) in writes {
            self.stored.insert(w.row.id, w.row);
        }
        self.files = files;
        self.paths = paths;
        self.ids = ids;
        if let Some(u) = units {
            self.units = u;
        }
        if let Some(t) = tree {
            self.tree = t;
        }
        if full {
            self.links = self.find_links();
        }
        stats.ms = ms(started);
        let links = link_plan.map(|p| {
            let mut outcome = p.outcome(self.link_state.as_ref().map_or(0, |l| l.pending_work()));
            if !entries.files.is_empty() {
                outcome.written.append(&mut entries.files);
                outcome.written.sort_unstable();
                outcome.written.dedup();
                outcome.stats.files_written = outcome.written.len() as u64;
            }
            outcome
        });
        Ok(Outcome {
            change,
            graph: gc,
            stats,
            head_moved: false,
            links,
            entry_files: entries.files,
            resource_sources: resource_batch.sources.into_iter().collect(),
        })
    }

    /// The id of unit or module `i` of `tree`.
    fn container_id(&self, tree: &Tree, made: &[NodeRow], unit: bool, i: usize) -> NodeId {
        let (path, kind) = if unit {
            (&tree.units[i].root, NodeKind::Unit)
        } else {
            (&tree.modules[i].path, NodeKind::Module)
        };
        let k = if unit { i } else { tree.units.len() + i };
        if let Some(r) = made.get(k) {
            return r.id;
        }
        let map = self.container_ids.get_or_init(|| {
            self.containers
                .values()
                .map(|r| ((r.kind, r.path.clone()), r.id))
                .collect()
        });
        map.get(&(kind, path.clone())).copied().unwrap_or(NodeId(0))
    }

    fn known_files(&self) -> Vec<Known> {
        let mut v: Vec<Known> = self
            .stored
            .values()
            .map(|r| Known {
                id: r.id,
                path: r.path.clone(),
                content_hash: r.content_hash,
            })
            .collect();
        v.sort_by(|a, b| (&a.path, a.id).cmp(&(&b.path, b.id)));
        v
    }

    /// Whether a target touches a link or what a link leads to.
    fn links_involved(&self, targets: &[RepoPath]) -> bool {
        let related = |a: &RepoPath, b: &RepoPath| a.starts_with(b) || b.starts_with(a);
        targets.iter().any(|t| {
            self.links
                .iter()
                .any(|(l, to)| related(t, l) || related(t, to))
                || std::fs::symlink_metadata(t.to_os(&self.root))
                    .is_ok_and(|m| m.file_type().is_symlink())
        })
    }

    /// Every listed link with what it leads to, and every listed folder that
    /// is a link on disk (its contents are listed in its place).
    fn find_links(&self) -> Vec<(RepoPath, RepoPath)> {
        let mut out = Vec::new();
        for (f, p) in self.files.iter().zip(&self.paths) {
            if f.is_symlink {
                let to = f.link_target.clone().unwrap_or_else(|| p.clone());
                out.push((p.clone(), to));
            }
        }
        let canon_root = std::fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        let mut dirs: Vec<&RepoPath> = self.tree.modules.iter().map(|m| &m.path).collect();
        dirs.extend(self.tree.units.iter().map(|u| &u.root));
        for d in dirs {
            if d.is_root() {
                continue;
            }
            let abs = d.to_os(&self.root);
            if std::fs::symlink_metadata(&abs).is_ok_and(|m| m.file_type().is_symlink()) {
                let to = std::fs::canonicalize(&abs)
                    .ok()
                    .and_then(|c| c.strip_prefix(&canon_root).ok().map(Path::to_path_buf))
                    .and_then(|r| RepoPath::from_rel_os(&r).ok())
                    .unwrap_or_else(|| d.clone());
                out.push((d.clone(), to));
            }
        }
        out
    }

    /// Store the first-commit times of a finished history walk, as the cold
    /// index does: every listed path the walk dated gets its time. Returns
    /// the metric changes for the in-memory graph; `None` when the walk was
    /// for an older `HEAD`.
    pub(crate) fn store_history(
        &mut self,
        store: &mut Store,
        graph: &Graph,
        fc: &FirstCommits,
    ) -> Result<Option<atlas_graph::GraphChange>> {
        if Some(fc.head) != self.head {
            return Ok(None);
        }
        self.first_times = fc.times.iter().cloned().collect();
        let mut rows = Vec::new();
        for (p, id) in self.paths.iter().zip(&self.ids) {
            let Some(&t) = self.first_times.get(p) else {
                continue;
            };
            if t == NO_COMMIT_TIME {
                continue;
            }
            let have = graph
                .ix(*id)
                .and_then(|x| graph.metric(MetricKey::FirstCommitTime, x));
            if have != Some(t as f64) {
                rows.push((*id, MetricKey::FirstCommitTime, t as f64));
            }
        }
        store.write(|tx| tx.set_metrics(&rows)).map_err(store_err)?;
        Ok(Some(atlas_graph::GraphChange {
            metrics: rows.into_iter().map(|(n, k, v)| (n, k, Some(v))).collect(),
            ..atlas_graph::GraphChange::default()
        }))
    }
}

/// Walk entries as a listing sorted by repository path. Entries whose path
/// is not a valid repository path are left out, as in the cold index.
fn to_listing(files: Vec<FileEntry>) -> (Vec<FileEntry>, Vec<RepoPath>) {
    let mut v: Vec<(FileEntry, RepoPath)> = files
        .into_iter()
        .filter_map(|f| RepoPath::from_rel_os(&f.rel_path).ok().map(|p| (f, p)))
        .collect();
    v.sort_by(|a, b| a.1.cmp(&b.1));
    v.into_iter().unzip()
}

/// Stored rows as the update keeps them.
type StoreState = (
    Option<[u8; 20]>,
    HashMap<NodeId, NodeRow>,
    HashMap<NodeId, NodeRow>,
    HashSet<NodeId>,
);

/// The last indexed commit, file rows, container rows and every id of
/// `store`.
fn read_store(store: &Store) -> Result<StoreState> {
    let head = store
        .meta(meta_key::LAST_INDEXED_COMMIT)?
        .and_then(|h| unhex20(&h));
    let mut stored = HashMap::new();
    let mut containers = HashMap::new();
    let mut taken = HashSet::new();
    store.for_each_node(&[], |n| {
        taken.insert(n.id);
        match n.kind {
            NodeKind::File => {
                stored.insert(n.id, n);
            }
            NodeKind::Unit | NodeKind::Module => {
                containers.insert(n.id, n);
            }
            _ => {}
        }
    })?;
    Ok((head, stored, containers, taken))
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_graph::Load;

    fn rp(s: &str) -> RepoPath {
        RepoPath::try_from(s).unwrap()
    }

    #[test]
    fn indexes_under_skips_siblings_that_sort_between() {
        let mut paths: Vec<RepoPath> = ["a/b", "a/b.rs", "a/b!x", "a/b/c", "a/b/d/e", "a/bc", "z"]
            .iter()
            .map(|s| rp(s))
            .collect();
        paths.sort();
        let names = |v: Vec<usize>| -> Vec<String> {
            v.into_iter()
                .map(|i| String::from_utf8_lossy(paths[i].as_bytes()).into_owned())
                .collect()
        };
        assert_eq!(
            names(indexes_under(&paths, &rp("a/b"))),
            ["a/b", "a/b/c", "a/b/d/e"]
        );
        assert_eq!(names(indexes_under(&paths, &rp("a/b.rs"))), ["a/b.rs"]);
        assert_eq!(names(indexes_under(&paths, &rp("a/b/d"))), ["a/b/d/e"]);
        assert!(indexes_under(&paths, &rp("q")).is_empty());
        assert_eq!(indexes_under(&paths, &RepoPath::root()).len(), paths.len());
        let t = rp("a/b");
        let set: HashSet<&RepoPath> = [&t].into_iter().collect();
        assert!(under_any(&set, &rp("a/b/c")));
        assert!(!under_any(&set, &rp("a/b.rs")));
    }

    fn synthetic(i: usize) -> (FileEntry, RepoPath) {
        let rel = format!("d{}/s{}/f{i}.txt", i % 1000, i % 7);
        let f = FileEntry {
            rel_path: PathBuf::from(&rel),
            size: 10,
            lang: atlas_core::Lang::Other,
            hash: Some(*blake3::hash(rel.as_bytes()).as_bytes()),
            parse: true,
            is_symlink: false,
            kind: atlas_core::FileKind::Doc,
            flags: NodeFlags::EMPTY,
            scan: None,
            link_target: None,
            logical_size: 10,
        };
        (f, rp(&rel))
    }

    fn step(
        files: Vec<FileEntry>,
        paths: Vec<RepoPath>,
        dirty: Option<Vec<usize>>,
        old_ids: Vec<NodeId>,
    ) -> Step {
        let changed = dirty.clone().unwrap_or_else(|| (0..files.len()).collect());
        Step {
            files,
            paths,
            dirty_hint: dirty,
            changed,
            old_ids,
            renames: Vec::new(),
            info: None,
            git_changed: false,
            full: false,
            walk_complete: true,
            head: None,
            stats: UpdateStats::default(),
            started: Instant::now(),
        }
    }

    #[test]
    fn history_for_an_older_head_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::in_memory().unwrap();
        let mut u = Updater::load(dir.path(), 1, false, &store).unwrap();
        u.head = Some([2; 20]);
        let fc = FirstCommits {
            times: vec![(rp("a.rs"), 5)],
            head: [1; 20],
            commits_walked: 1,
            complete: true,
        };
        let g = Graph::default();
        assert!(u.store_history(&mut store, &g, &fc).unwrap().is_none());
        assert!(u.first_times.is_empty());
        let fc = FirstCommits {
            head: [2; 20],
            ..fc
        };
        assert!(u.store_history(&mut store, &g, &fc).unwrap().is_some());
        assert_eq!(u.first_times.get(&rp("a.rs")), Some(&5));
    }

    /// What adding one file costs in a large listing: units, tree and
    /// identity are recomputed over everything (story #82 sign-off). The
    /// store is in memory and the listing synthetic (files are not on disk
    /// and not parsed), so this is the in-memory work plus one small write;
    /// the walk of the new file is not included.
    ///
    /// `cargo test --release -p atlas-index --lib restructure_cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn restructure_cost() {
        for n in [100_000usize, 1_000_000] {
            let dir = tempfile::tempdir().unwrap();
            let mut store = Store::in_memory().unwrap();
            let mut u = Updater::load(dir.path(), 4, false, &store).unwrap();
            let mut v: Vec<(FileEntry, RepoPath)> = (0..n).map(synthetic).collect();
            v.sort_by(|a, b| a.1.cmp(&b.1));
            let (files, paths): (Vec<_>, Vec<_>) = v.into_iter().unzip();
            let t = Instant::now();
            let g = Graph::default();
            let o = u
                .reconcile(&mut store, &g, step(files, paths, None, Vec::new()))
                .unwrap();
            let seed_ms = ms(t);
            assert!(o.change.added.len() >= n);
            let g = Graph::load(&store, Load::Structure).unwrap();

            // Add one file.
            let (nf, np) = synthetic(n);
            let mut files = std::mem::take(&mut u.files);
            let mut paths = std::mem::take(&mut u.paths);
            let ids = std::mem::take(&mut u.ids);
            let at = paths.partition_point(|p| p < &np);
            files.insert(at, nf);
            paths.insert(at, np);
            let t = Instant::now();
            let o = u
                .reconcile(&mut store, &g, step(files, paths, None, ids))
                .unwrap();
            let add_ms = ms(t);
            assert_eq!(o.change.added.len(), 1);

            // Change one file's content (no restructure).
            let g = Graph::load(&store, Load::Structure).unwrap();
            let mut files = std::mem::take(&mut u.files);
            let paths = std::mem::take(&mut u.paths);
            let ids = std::mem::take(&mut u.ids);
            files[7].hash = Some([7; 32]);
            let t = Instant::now();
            let o = u
                .reconcile(&mut store, &g, step(files, paths, Some(vec![7]), ids))
                .unwrap();
            let edit_ms = ms(t);
            assert_eq!(o.change.updated.len(), 1);
            eprintln!(
                "{n} files: seed {seed_ms:.0} ms, add one file {add_ms:.0} ms (restructure), \
                 change one file {edit_ms:.1} ms"
            );
        }
    }
}
