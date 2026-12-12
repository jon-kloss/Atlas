//! Stage 2, Place (SDD 18.2, 4.3): the layout of a repository from its
//! graph. The lock wins when it places the whole tree: the shared lock in
//! `.atlas/`, else the personal lock in the cache folder. Otherwise the city
//! is surveyed from first-commit order (path order without git) and the
//! personal lock and its baseline are written to the cache folder. Nothing
//! is ever written into the repository.

use std::path::Path;

use atlas_core::{FileKind, MetricKey, NodeId, NodeKind};
use atlas_graph::Graph;
use atlas_layout::districts::{Grouping, UnitRef};
use atlas_layout::lock_io::{self, Source};
use atlas_layout::model::{FileIn, Measure};
use atlas_layout::{Layout, parse_lock, plan_tree_named, reconcile, survey, to_lock};

/// A placed city and where its layout came from.
#[derive(Clone, Debug)]
pub struct Placed {
    pub layout: Layout,
    /// District and region names (#87), for labels.
    pub names: Vec<(NodeId, String)>,
    pub from: LayoutFrom,
    /// Locks that were found but not used, one line each, for the log.
    pub problems: Vec<String>,
}

/// Where a layout came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutFrom {
    SharedLock,
    PersonalLock,
    Survey,
}

/// The container tree input of `graph`: units, and files with their sizes
/// and first-commit times.
fn plan_input(graph: &Graph) -> (Vec<FileIn>, Vec<UnitRef>) {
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

/// The layout of `graph`. With `survey_allowed` false, only a lock that
/// places the whole tree is used and `None` comes back otherwise (the first
/// survey waits for first-commit times, decision 0028).
#[must_use]
pub fn place(
    graph: &Graph,
    repo_name: &str,
    root: &Path,
    cache_dir: &Path,
    survey_allowed: bool,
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
                });
            }
            Ok(r) => problems.push(format!(
                "layout lock does not place {} new nodes: surveyed again",
                r.missing.len()
            )),
            Err(e) => problems.push(format!("layout lock refused: {e:?}")),
        }
    }
    if !survey_allowed {
        return None;
    }
    Some(Placed {
        layout: survey(&plan.tree),
        names: plan.names,
        from: LayoutFrom::Survey,
        problems,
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
