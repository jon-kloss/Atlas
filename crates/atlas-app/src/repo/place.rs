//! Stage 2, Place (SDD 18.2, 4.3): the layout of a repository from its
//! graph. A lock wins: the shared lock in `.atlas/`, else the personal lock
//! in the cache folder. When it no longer covers the tree (files added or
//! removed while Atlas was closed), every plot it has keeps its place: the
//! nodes it lists that are gone are dropped, and the new ones are placed by
//! the rules for change (`LiveLayout::apply`, SDD 4.3). Only with no usable
//! lock at all is the city surveyed from first-commit order (path order
//! without git). A layout that was surveyed or extended is saved as the
//! personal lock in the cache folder. Nothing is ever written into the
//! repository.

use std::collections::BTreeSet;
use std::path::Path;

use atlas_core::{FileKind, MetricKey, NodeId, NodeKind};
use atlas_graph::Graph;
use atlas_layout::districts::{Grouping, UnitRef};
use atlas_layout::lock_io::{self, Source};
use atlas_layout::model::ContainerIn;
use atlas_layout::model::{FileIn, Measure};
use atlas_layout::{
    Change, Layout, LiveLayout, parse_lock, plan_tree_named, reconcile, survey, to_lock,
};

/// A placed city and where its layout came from.
#[derive(Clone, Debug)]
pub struct Placed {
    pub layout: Layout,
    /// District and region names (#87), for labels.
    pub names: Vec<(NodeId, String)>,
    pub from: LayoutFrom,
    /// Locks that were found but not used, one line each, for the log.
    pub problems: Vec<String>,
    /// The container tree the layout places, for the rules for change of
    /// live updates (#141).
    pub tree: ContainerIn,
}

/// Where a layout came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutFrom {
    SharedLock,
    PersonalLock,
    /// A lock that missed nodes, with them placed by the rules for change.
    ExtendedLock,
    Survey,
}

impl LayoutFrom {
    /// The layout differs from every lock on disk: save it.
    #[must_use]
    pub fn needs_save(self) -> bool {
        matches!(self, LayoutFrom::ExtendedLock | LayoutFrom::Survey)
    }
}

/// `tree` without the nodes in `missing` (a missing container goes with
/// everything in it): the tree as the lock knows it.
fn known_tree(tree: &ContainerIn, missing: &BTreeSet<NodeId>) -> ContainerIn {
    ContainerIn {
        children: tree
            .children
            .iter()
            .filter(|c| !missing.contains(&c.id))
            .map(|c| known_tree(c, missing))
            .collect(),
        files: tree
            .files
            .iter()
            .filter(|f| !missing.contains(&f.id))
            .cloned()
            .collect(),
        ..tree.clone()
    }
}

/// The changes that add the nodes in `missing` to the known tree: a new
/// file in a known container, or a new container with all it holds.
fn additions(tree: &ContainerIn, missing: &BTreeSet<NodeId>, out: &mut Vec<Change>) {
    for f in &tree.files {
        if missing.contains(&f.id) {
            out.push(Change::Add(f.clone(), tree.id));
        }
    }
    for c in &tree.children {
        if missing.contains(&c.id) {
            out.push(Change::AddContainer(c.clone(), tree.id));
        } else {
            additions(c, missing, out);
        }
    }
}

/// The lock's layout (gone nodes already dropped by `reconcile`) with the
/// `missing` nodes placed by the rules for change.
fn extend(layout: Layout, tree: &ContainerIn, missing: &[NodeId]) -> Result<Layout, String> {
    let missing: BTreeSet<NodeId> = missing.iter().copied().collect();
    if missing.contains(&tree.id) {
        return Err("the lock does not know the city's root".into());
    }
    let mut live =
        LiveLayout::from_layout(layout, &known_tree(tree, &missing)).map_err(|e| e.to_string())?;
    let mut changes = Vec::new();
    additions(tree, &missing, &mut changes);
    live.apply(&changes).map_err(|e| format!("{e:?}"))?;
    Ok(live.layout())
}

/// The container tree input of `graph`: units, and files with their sizes
/// and first-commit times.
pub(crate) fn plan_input(graph: &Graph) -> (Vec<FileIn>, Vec<UnitRef>) {
    let mut units = Vec::new();
    let mut files = Vec::new();
    for ix in graph.nodes() {
        match graph.kind(ix) {
            NodeKind::Unit => units.push(UnitRef {
                id: graph.id(ix),
                root: graph.path(ix).to_vec(),
                role: None,
                name: graph.name(ix).to_owned(),
            }),
            NodeKind::File => {
                let asset = graph.subkind(ix).file_kind(NodeKind::File) == Some(FileKind::Asset);
                let measure = if asset {
                    Measure::AssetBytes(graph.metric(MetricKey::Bytes, ix).unwrap_or(1.0) as u64)
                } else {
                    Measure::Lines(graph.metric(MetricKey::Loc, ix).unwrap_or(0.0) as u32)
                };
                files.push(FileIn {
                    id: graph.id(ix),
                    measure,
                    first_commit: graph.metric(MetricKey::FirstCommitTime, ix).unwrap_or(0.0)
                        as i64,
                    path: graph.path(ix).to_vec(),
                });
            }
            _ => {}
        }
    }
    (files, units)
}

/// The layout of `graph`. With `order_ready` false (stage 1, before
/// first-commit times are stored), only a lock that places the whole tree is
/// used and `None` comes back otherwise: the first survey waits for
/// first-commit times (decision 0028), and so does placing new nodes.
#[must_use]
pub fn place(
    graph: &Graph,
    repo_name: &str,
    root: &Path,
    cache_dir: &Path,
    order_ready: bool,
) -> Option<Placed> {
    let (files, units) = plan_input(graph);
    let plan = plan_tree_named(&files, &units, &Grouping::default(), repo_name);
    let loaded = lock_io::load(root, cache_dir);
    let mut problems: Vec<String> = loaded
        .problems
        .iter()
        .map(|p| format!("{:?} layout lock not used: {:?}", p.source, p.fault))
        .collect();
    if let Some(lock) = &loaded.lock {
        match reconcile(lock, &plan.tree) {
            Ok(r) if r.missing.is_empty() => {
                return Some(Placed {
                    layout: r.layout,
                    names: plan.names,
                    from: if loaded.source == Source::Shared {
                        LayoutFrom::SharedLock
                    } else {
                        LayoutFrom::PersonalLock
                    },
                    problems,
                    tree: plan.tree,
                });
            }
            Ok(_) if !order_ready => return None,
            Ok(r) => match extend(r.layout, &plan.tree, &r.missing) {
                Ok(layout) => {
                    return Some(Placed {
                        layout,
                        names: plan.names,
                        from: LayoutFrom::ExtendedLock,
                        problems,
                        tree: plan.tree,
                    });
                }
                Err(e) => problems.push(format!(
                    "layout lock could not place {} new nodes ({e}): surveyed again",
                    r.missing.len()
                )),
            },
            Err(e) => problems.push(format!("layout lock refused: {e:?}")),
        }
    }
    if !order_ready {
        return None;
    }
    Some(Placed {
        layout: survey(&plan.tree),
        names: plan.names,
        from: LayoutFrom::Survey,
        problems,
        tree: plan.tree,
    })
}

/// The repository's cache folder: `cache_root/<hash of the canonical
/// root>` (SDD 18.4). `root` is already canonical.
pub fn cache_dir(cache_root: &Path, root: &Path) -> atlas_core::Result<std::path::PathBuf> {
    Ok(atlas_graph::location::repo_dir(cache_root, root))
}

/// Writes the personal lock and its baseline for a surveyed layout into
/// `cache_dir` (never the repository).
pub fn save(cache_dir: &Path, layout: &Layout) -> Result<(), String> {
    let lock = parse_lock(&to_lock(layout)).map_err(|e| format!("{e:?}"))?;
    lock_io::save_personal(cache_dir, &lock).map_err(|e| e.to_string())?;
    lock_io::save_baseline(cache_dir, &lock).map_err(|e| e.to_string())?;
    Ok(())
}

/// The plan tree of `graph`, as [`place`] builds it.
#[must_use]
pub fn plan_tree(graph: &Graph, repo_name: &str) -> ContainerIn {
    district_plan(graph, repo_name).tree
}

pub(super) fn district_plan(graph: &Graph, repo_name: &str) -> atlas_layout::DistrictPlan {
    let (files, units) = plan_input(graph);
    plan_tree_named(&files, &units, &Grouping::default(), repo_name)
}

/// Writes the personal lock alone, after live changes moved plots (#141).
/// The baseline stays the one of the last survey.
pub fn save_lock(cache_dir: &Path, layout: &Layout) -> Result<(), String> {
    let lock = parse_lock(&to_lock(layout)).map_err(|e| format!("{e:?}"))?;
    lock_io::save_personal(cache_dir, &lock)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::{Lang, NodeFlags, RepoPath, Subkind};
    use atlas_graph::{Load, NodeRow, Store};

    fn graph(paths: &[&str]) -> Graph {
        let mut store = Store::in_memory().unwrap();
        let mut rows = Vec::new();
        let mut metrics = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            let p = RepoPath::try_from(*path).unwrap();
            let id = NodeId::derive(&p, path, NodeKind::File);
            rows.push(NodeRow {
                id,
                parent: None,
                kind: NodeKind::File,
                subkind: Subkind::from(FileKind::Source),
                name: (*path).to_owned(),
                path: p,
                file: None,
                start_line: 0,
                end_line: 0,
                lang: Lang::Rust,
                flags: NodeFlags::EMPTY,
                content_hash: None,
            });
            metrics.push((id, MetricKey::Loc, 20.0 + i as f64));
            metrics.push((id, MetricKey::FirstCommitTime, 100.0 + i as f64));
        }
        store
            .write(|w| {
                w.upsert_nodes(&rows)?;
                w.set_metrics(&metrics)
            })
            .unwrap();
        Graph::load(&store, Load::Structure).unwrap()
    }

    fn paths(prefix: &str, n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{prefix}/f{i}.rs")).collect()
    }

    #[test]
    fn a_lock_that_misses_nodes_keeps_every_plot_and_places_the_rest() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&root).unwrap();
        let mut first = paths("a", 30);
        first.extend(paths("b", 20));
        let refs: Vec<&str> = first.iter().map(String::as_str).collect();
        let g1 = graph(&refs);
        let p1 = place(&g1, "repo", &root, &cache, true).unwrap();
        assert_eq!(p1.from, LayoutFrom::Survey);
        save(&cache, &p1.layout).unwrap();

        // The same tree again: the lock as it is, even before order is ready.
        let again = place(&g1, "repo", &root, &cache, false).unwrap();
        assert_eq!(again.from, LayoutFrom::PersonalLock);
        assert_eq!(again.layout.plots, p1.layout.plots);

        // Two files gone, three new ones, and a new folder of four.
        let mut second: Vec<String> = first[2..].to_vec();
        second.extend(["a/new0.rs", "a/new1.rs", "b/new2.rs"].map(String::from));
        second.extend(paths("c", 4));
        let refs: Vec<&str> = second.iter().map(String::as_str).collect();
        let g2 = graph(&refs);
        assert!(
            place(&g2, "repo", &root, &cache, false).is_none(),
            "new nodes wait for first-commit times"
        );
        let p2 = place(&g2, "repo", &root, &cache, true).unwrap();
        assert_eq!(p2.from, LayoutFrom::ExtendedLock, "{:?}", p2.problems);
        assert!(p2.from.needs_save());
        let at = |l: &Layout| -> std::collections::BTreeMap<NodeId, (u32, u32)> {
            l.plots.iter().map(|p| (p.node, (p.col, p.row))).collect()
        };
        let (before, after) = (at(&p1.layout), at(&p2.layout));
        let gone: Vec<NodeId> = (0..2)
            .map(|i| g1.id(g1.ix(node(&first[i])).unwrap()))
            .collect();
        for (id, cell) in &before {
            if gone.contains(id) {
                assert!(!after.contains_key(id));
            } else {
                assert_eq!(after.get(id), Some(cell), "a kept file stays put");
            }
        }
        assert_eq!(after.len(), second.len(), "every file has a plot");
        // Saved, it is the lock as it is next time.
        save(&cache, &p2.layout).unwrap();
        let p3 = place(&g2, "repo", &root, &cache, false).unwrap();
        assert_eq!(p3.from, LayoutFrom::PersonalLock);
        assert_eq!(at(&p3.layout), after);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    }

    fn node(path: &str) -> NodeId {
        let p = RepoPath::try_from(path).unwrap();
        NodeId::derive(&p, path, NodeKind::File)
    }
}
