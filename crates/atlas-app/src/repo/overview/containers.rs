//! Overviews of modules, districts, regions and the whole repository
//! (#139). Totals per container are computed once from the graph and cached
//! beside it ([`Aggregates`]), so a click never walks every file of a large
//! repository for a count; only the ranked list walks the files under one
//! container.

use std::collections::HashMap;

use atlas_api::overview::{
    CHILD_MODULES_MAX, FileKind, KindCount, LanguageShare, ModuleOverview, Overview, RANKED_MAX,
    RegionOverview, RepoOverview, UnitOverview,
};
use atlas_api::{ApiError, LensId, NodeRef};
use atlas_core::{Lang, MetricKey, NodeKind};
use atlas_graph::Graph;
use atlas_graph::memory::{Ix, SYMBOL_BIT};

use super::{language_name, node_ref, not_found};

/// What a container holds.
#[derive(Clone, Debug, Default)]
pub struct Totals {
    pub files: u32,
    pub lines: u64,
    /// Modules below it, at any depth.
    pub modules: u32,
    /// Per language, kept for units and regions only.
    langs: Vec<(Lang, u32, u64)>,
}

impl Totals {
    fn add_lang(&mut self, lang: Lang, lines: u64) {
        match self.langs.iter_mut().find(|l| l.0 == lang) {
            Some(l) => {
                l.1 += 1;
                l.2 += lines;
            }
            None => self.langs.push((lang, 1, lines)),
        }
    }

    fn shares(&self) -> Vec<LanguageShare> {
        // Every language with no display name is one row, "Other".
        let mut out: Vec<(u64, u32, String)> = Vec::new();
        for &(l, files, lines) in &self.langs {
            let name = language_name(l).unwrap_or("Other");
            match out.iter_mut().find(|r| r.2 == name) {
                Some(r) => {
                    r.0 += lines;
                    r.1 += files;
                }
                None => out.push((lines, files, name.to_owned())),
            }
        }
        // Most lines first, then most files, then name: a stable order.
        out.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
        out.into_iter()
            .map(|(lines, files, name)| LanguageShare {
                name,
                files,
                lines: lines.to_string(),
            })
            .collect()
    }
}

/// Totals for every container and for the repository, from one pass over
/// the files.
#[derive(Debug, Default)]
pub struct Aggregates {
    by_container: HashMap<Ix, Totals>,
    repo: Totals,
    units: u32,
    /// Files per kind, in the order of `FileKind::ALL`.
    kinds: [u32; atlas_core::FileKind::ALL.len()],
}

fn is_container(kind: NodeKind) -> bool {
    matches!(kind, NodeKind::Region | NodeKind::Unit | NodeKind::Module)
}

/// Lines of code of a file; assets have none.
fn file_lines(g: &Graph, ix: Ix) -> u64 {
    g.metric(MetricKey::Loc, ix)
        .filter(|v| v.is_finite() && *v > 0.0)
        .map_or(0, |v| v as u64)
}

fn file_kind_of(g: &Graph, ix: Ix) -> atlas_core::FileKind {
    g.subkind(ix)
        .file_kind(NodeKind::File)
        .unwrap_or(atlas_core::FileKind::Source)
}

impl Aggregates {
    #[must_use]
    pub fn build(g: &Graph) -> Aggregates {
        let mut a = Aggregates::default();
        for ix in g.nodes() {
            match g.kind(ix) {
                NodeKind::File => {
                    let lines = file_lines(g, ix);
                    let lang = g.lang(ix);
                    let kind = file_kind_of(g, ix);
                    if let Some(i) = atlas_core::FileKind::ALL.iter().position(|k| *k == kind) {
                        a.kinds[i] += 1;
                    }
                    a.repo.files += 1;
                    a.repo.lines += lines;
                    // Up the parents, bounded against a corrupt cycle.
                    let mut cur = g.parent(ix);
                    for _ in 0..256 {
                        let Some(c) = cur else { break };
                        let ck = g.kind(c);
                        if is_container(ck) {
                            let t = a.by_container.entry(c).or_default();
                            t.files += 1;
                            t.lines += lines;
                            if ck != NodeKind::Module {
                                t.add_lang(lang, lines);
                            }
                        }
                        cur = g.parent(c);
                    }
                    a.repo.add_lang(lang, lines);
                }
                NodeKind::Unit => a.units += 1,
                NodeKind::Module => {
                    let mut cur = g.parent(ix);
                    for _ in 0..256 {
                        let Some(c) = cur else { break };
                        if is_container(g.kind(c)) {
                            a.by_container.entry(c).or_default().modules += 1;
                        }
                        cur = g.parent(c);
                    }
                }
                _ => {}
            }
        }
        a
    }

    fn totals(&self, ix: Ix) -> Totals {
        self.by_container.get(&ix).cloned().unwrap_or_default()
    }
}

fn children_of_kind(g: &Graph, ix: Ix, kind: NodeKind) -> (Vec<NodeRef>, u32) {
    let mut kids: Vec<Ix> = g
        .children(ix)
        .iter()
        .copied()
        .filter(|&c| g.kind(c) == kind)
        .collect();
    let total = u32::try_from(kids.len()).unwrap_or(u32::MAX);
    kids.sort_by(|&a, &b| g.path(a).cmp(g.path(b)).then(g.id(a).0.cmp(&g.id(b).0)));
    kids.truncate(CHILD_MODULES_MAX);
    (kids.into_iter().map(|c| node_ref(g, c)).collect(), total)
}

/// The overview of a module, district or region `id`; `notFound` for any
/// other node.
pub fn container_overview(
    g: &Graph,
    agg: &Aggregates,
    id: atlas_core::NodeId,
) -> Result<Overview, ApiError> {
    let ix = g
        .ix(id)
        .filter(|ix| ix & SYMBOL_BIT == 0)
        .ok_or_else(not_found)?;
    let t = agg.totals(ix);
    let node = node_ref(g, ix);
    match g.kind(ix) {
        NodeKind::Module => {
            let (child_modules, child_modules_total) = children_of_kind(g, ix, NodeKind::Module);
            Ok(Overview::Module(ModuleOverview {
                node,
                files: t.files,
                lines: t.lines.to_string(),
                child_modules,
                child_modules_total,
            }))
        }
        NodeKind::Unit => Ok(Overview::Unit(UnitOverview {
            node,
            files: t.files,
            lines: t.lines.to_string(),
            modules: t.modules,
            languages: t.shares(),
        })),
        NodeKind::Region => {
            let (units, units_total) = children_of_kind(g, ix, NodeKind::Unit);
            Ok(Overview::Region(RegionOverview {
                node,
                units,
                units_total,
                files: t.files,
                lines: t.lines.to_string(),
                languages: t.shares(),
            }))
        }
        _ => Err(not_found()),
    }
}

/// The facts about the whole repository (SDD 11.1 "Shape").
#[must_use]
pub fn repo_overview(agg: &Aggregates, name: String) -> Overview {
    let kinds = atlas_core::FileKind::ALL
        .iter()
        .zip(agg.kinds)
        .filter(|(_, n)| *n > 0)
        .map(|(&k, files)| KindCount {
            kind: FileKind::from(k),
            files,
        })
        .collect();
    Overview::Repo(RepoOverview {
        name,
        files: agg.repo.files,
        lines: agg.repo.lines.to_string(),
        units: agg.units,
        languages: agg.repo.shares(),
        kinds,
    })
}

/// One row of a ranked list.
#[derive(Clone, Debug, PartialEq)]
pub struct Ranked {
    pub id: atlas_core::NodeId,
    pub path: String,
    pub value: f32,
}

/// Rows kept for the whole-repository list (the interface shows 20).
pub const TOP_LIST_MAX: usize = 20;

/// The files below the container `id` (every file when `None`), most valuable first for `lens`,
/// ties by path; at most [`RANKED_MAX`] rows, and the number of files there
/// are. The value is the lens's height value from the lens table (#444): a
/// measure the graph does not hold yet counts 0, and so does an asset under
/// the Size lens, which has no lines.
pub fn ranked_files(
    g: &Graph,
    id: Option<atlas_core::NodeId>,
    lens: LensId,
) -> Result<(Vec<Ranked>, u32), ApiError> {
    ranked_files_with(g, id, lens, None)
}

/// [`ranked_files`] with the Git values of the open repository (#558).
pub fn ranked_files_with(
    g: &Graph,
    id: Option<atlas_core::NodeId>,
    lens: LensId,
    git: Option<&atlas_scene::lens::GitValues>,
) -> Result<(Vec<Ranked>, u32), ApiError> {
    ranked_for_view(g, id, lens, git, false)
}

/// A map requests a bounded set of files without changing the top lists.
pub fn ranked_for_view(
    g: &Graph,
    id: Option<atlas_core::NodeId>,
    lens: LensId,
    git: Option<&atlas_scene::lens::GitValues>,
    block_map: bool,
) -> Result<(Vec<Ranked>, u32), ApiError> {
    let value = |c: Ix| {
        atlas_scene::from_graph::file_value_with(
            g,
            c,
            crate::repo::scene_lens(lens),
            atlas_scene::from_graph::LensExtras { git, custom: None },
        )
    };
    let mut files: Vec<(f32, Ix)> = Vec::new();
    if let Some(id) = id {
        let root = g
            .ix(id)
            .filter(|ix| ix & SYMBOL_BIT == 0 && is_container(g.kind(*ix)))
            .ok_or_else(not_found)?;
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            for &c in g.children(n) {
                match g.kind(c) {
                    NodeKind::File => files.push((value(c), c)),
                    k if is_container(k) => stack.push(c),
                    _ => {}
                }
            }
        }
    } else {
        // No container: every file of the repository.
        for ix in g.nodes() {
            if g.kind(ix) == NodeKind::File {
                files.push((value(ix), ix));
            }
        }
    }
    let total = u32::try_from(files.len()).unwrap_or(u32::MAX);
    let order = |a: &(f32, Ix), b: &(f32, Ix)| {
        b.0.total_cmp(&a.0)
            .then_with(|| g.path(a.1).cmp(g.path(b.1)))
            .then_with(|| g.id(a.1).0.cmp(&g.id(b.1).0))
    };
    // The whole-repository list is a top list: keep only its rows, so a save
    // on a huge index does not sort and send thousands of discarded rows.
    let cap = if block_map {
        atlas_api::overview::BLOCK_MAP_MAX
    } else if id.is_none() {
        TOP_LIST_MAX
    } else {
        RANKED_MAX
    };
    if files.len() > cap {
        files.select_nth_unstable_by(cap, order);
        files.truncate(cap);
    }
    files.sort_by(order);
    let rows = files
        .into_iter()
        .map(|(value, ix)| Ranked {
            id: g.id(ix),
            path: String::from_utf8_lossy(g.path(ix)).into_owned(),
            value,
        })
        .collect();
    Ok((rows, total))
}
