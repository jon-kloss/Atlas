//! File-local registrations are bound as soon as symbol identities exist.
//! The declaration lives on the Entry itself. Its Likely Receives edge
//! belongs to the adapter, outside the resolver's call sites and revisions.
//! Replacing it must never replace the file's ordered calls.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use atlas_adapt::Route;
use atlas_core::{
    Confidence, EdgeKind, EntryKind, NodeFlags, NodeId, NodeKind, Result, Subkind, SymbolKind,
};
use atlas_graph::{EdgeRow, NodeRow, Store, WriteTx};
use atlas_walk::{
    FileEntry, ManifestKind, Tree, Unit, build_tree, discover_units, units::disk_reader,
};

use crate::nextjs;

/// Observe the same manifest bytes used for unit discovery. Keep the
/// pack's decisions separate from which units exist and own each file.
pub(crate) fn discover(
    root: &Path,
    name: &str,
    files: &[FileEntry],
    paths: &[atlas_core::RepoPath],
) -> (Vec<Unit>, Tree, nextjs::Routes) {
    let manifests: HashMap<_, _> = paths
        .iter()
        .zip(files)
        .filter(|(p, f)| p.file_name() == Some(b"package.json") && nextjs::eligible(f.flags))
        .filter_map(|(p, f)| Some((p, f.hash?)))
        .collect();
    let read = disk_reader(root);
    let packages = RefCell::new(HashSet::new());
    let units = discover_units(files, name, &|path| {
        let bytes = read(path)?;
        if let Some(hash) = manifests.get(path)
            && nextjs::verified_package(&bytes, hash)
            && let Some(folder) = path.parent()
        {
            packages.borrow_mut().insert(folder);
        }
        Some(bytes)
    });
    let tree = build_tree(files, &units);
    let routes = nextjs::routes(&tree, files, paths, &packages.into_inner());
    (units, tree, routes)
}

pub(crate) fn unit_path<'a>(path: &'a atlas_core::RepoPath, unit: Option<&Unit>) -> &'a [u8] {
    let skip = unit.map_or(0, |u| {
        u.root.as_bytes().len() + usize::from(!u.root.is_root())
    });
    &path.as_bytes()[skip..]
}

pub(crate) type Registrations = Vec<(Route, EntryKind)>;

pub(crate) struct Location<'a> {
    next: Option<&'a atlas_adapt::nextjs::FileRoute>,
    path: &'a atlas_core::RepoPath,
    unit: Option<&'a atlas_walk::Unit>,
}

impl<'a> Location<'a> {
    pub fn new(
        tree: &'a Tree,
        paths: &'a [atlas_core::RepoPath],
        i: usize,
        next: Option<&'a atlas_adapt::nextjs::FileRoute>,
    ) -> Self {
        Self {
            next,
            path: &paths[i],
            unit: tree.file_unit[i].map(|u| &tree.units[u]),
        }
    }

    pub fn routes(
        &self,
        lang: atlas_core::Lang,
        bytes: &[u8],
        fp: &atlas_parse::FileParse,
    ) -> Registrations {
        let manifest_kind = self.unit.map(|u| match u.manifest {
            ManifestKind::PackageJson => "package.json",
            ManifestKind::CargoToml => "Cargo.toml",
            ManifestKind::GoMod => "go.mod",
            ManifestKind::CsProj => "csproj",
            ManifestKind::PomXml => "pom.xml",
            ManifestKind::BuildGradle => "build.gradle",
            ManifestKind::PyProject => "pyproject.toml",
            ManifestKind::SetupPy => "setup.py",
            ManifestKind::CMake => "CMakeLists.txt",
            ManifestKind::GodotProject => "project.godot",
            ManifestKind::UnityProject => "ProjectSettings",
            ManifestKind::UnrealProject => "uproject",
            ManifestKind::Submodule => "submodule",
        });
        let catalogue = atlas_adapt::builtins();
        let input = atlas_adapt::RouteSource {
            lang,
            bytes,
            unit_path: unit_path(self.path, self.unit),
            unit_name: self.unit.map(|u| u.name.as_str()),
            manifest_kind,
            imports: &fp.refs.imports,
        };
        let mut registrations = self
            .next
            .map(|route| route.bind(catalogue, &input))
            .unwrap_or_default();
        registrations.extend(
            atlas_adapt::routes(catalogue, input)
                .into_iter()
                .map(|route| (route, EntryKind::HttpRoute)),
        );
        registrations
    }
}

#[derive(Default)]
pub(crate) struct Entries {
    pub files: Vec<NodeId>,
    pub nodes: Vec<NodeRow>,
    pub removed: Vec<NodeId>,
    edges: Vec<EdgeRow>,
    old_edges: Vec<(NodeId, NodeId, EdgeKind)>,
    previous: HashMap<(NodeId, String, NodeId), Vec<NodeId>>,
}

impl Entries {
    /// Include the handler in the key. Two registrations on one line
    /// can have the same method and path but different handlers.
    pub fn forget(&mut self, store: &Store, file: NodeId) -> Result<()> {
        let mut old = store.entries_of(file)?;
        old.sort_by_key(|n| std::cmp::Reverse((n.start_line, n.end_line, n.id)));
        for n in &old {
            for e in store.edges_to(n.id)? {
                if e.kind == EdgeKind::Receives {
                    self.old_edges.push((e.src, e.dst, e.kind));
                    self.previous
                        .entry((file, n.name.clone(), e.src))
                        .or_default()
                        .push(n.id);
                }
            }
            self.removed.push(n.id);
        }
        if !old.is_empty() {
            self.files.push(file);
        }
        Ok(())
    }

    pub fn bind(
        &mut self,
        file: &mut NodeRow,
        symbols: &mut [NodeRow],
        routes: Registrations,
        taken: &mut HashSet<NodeId>,
    ) {
        if routes.is_empty() {
            return;
        }
        let before = self.nodes.len();
        let mut ordinals = HashMap::new();
        for (route, kind) in routes {
            let mut candidates = symbols.iter_mut().filter(|s| {
                s.name == route.handler
                    && s.parent == Some(file.id)
                    && s.subkind == Subkind::from(SymbolKind::Function)
            });
            let Some(handler) = candidates.next() else {
                continue;
            };
            if candidates.next().is_some() || handler.start_line != route.handler_line {
                continue;
            }
            let name = format!("{} {}", route.method, route.path);
            let key = (file.id, name.clone(), handler.id);
            let ordinal = ordinals.entry(key.clone()).or_insert(0u32);
            let id = self
                .previous
                .get_mut(&key)
                .and_then(Vec::pop)
                .unwrap_or_else(|| {
                    let key = format!("http_route:{ordinal}:{}:{name}", handler.name);
                    let mut id = NodeId::derive(&file.path, &key, NodeKind::Entry);
                    let mut salt = 0;
                    while !taken.insert(id) {
                        salt += 1;
                        id = NodeId::derive_salted(&file.path, &key, NodeKind::Entry, salt);
                    }
                    id
                });
            *ordinal += 1;
            file.flags.insert(NodeFlags::ENTRY_POINT);
            handler.flags.insert(NodeFlags::ENTRY_POINT);
            self.nodes.push(NodeRow {
                id,
                parent: Some(file.id),
                kind: NodeKind::Entry,
                subkind: kind.into(),
                name,
                path: file.path.clone(),
                file: Some(file.id),
                start_line: route.start_line,
                end_line: route.end_line,
                lang: file.lang,
                flags: NodeFlags::ENTRY_POINT,
                content_hash: None,
            });
            self.edges.push(EdgeRow {
                src: handler.id,
                dst: id,
                kind: EdgeKind::Receives,
                confidence: Confidence::Likely,
                count: 1,
            });
        }
        if self.nodes.len() > before {
            self.files.push(file.id);
        }
    }

    pub fn finish(&mut self) {
        let keep: HashSet<_> = self.nodes.iter().map(|n| n.id).collect();
        self.removed.retain(|id| !keep.contains(id));
        self.files.sort_unstable();
        self.files.dedup();
    }

    /// Before dropping any symbol or file, while both ends still exist.
    pub fn clear(&self, tx: &mut WriteTx<'_>) -> Result<()> {
        tx.delete_edges(&self.old_edges)?;
        tx.delete_nodes(&self.removed)
    }

    pub fn insert(&self, tx: &mut WriteTx<'_>) -> Result<()> {
        if !self.nodes.is_empty() {
            tx.upsert_nodes(&self.nodes)?;
            tx.upsert_edges(&self.edges)?;
        }
        Ok(())
    }
}
