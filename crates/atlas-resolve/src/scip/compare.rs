//! Comparing Atlas edges with SCIP ground truth (open question Q8 default):
//! only edges with both ends inside the repository and mapped on both sides
//! are scored; the rest is counted as not comparable.

use std::collections::{BTreeMap, HashMap};

use atlas_core::{Confidence, EdgeKind, NodeId};

use super::map::{AtlasRepo, LangGroup, ScipMap};
use super::truth::GroupTruth;

/// One stored Atlas edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasEdge {
    pub src: NodeId,
    pub dst: NodeId,
    pub kind: EdgeKind,
    pub confidence: Confidence,
    /// 1-based line of its first site, if it has one.
    pub line: Option<u32>,
}

/// Confidence floors a score is given at: Resolved or better (the target
/// row, SDD 18.3), Likely or better, any.
pub const LEVELS: [(Confidence, &str); 3] = [
    (Confidence::Resolved, "resolved"),
    (Confidence::Likely, "likely"),
    (Confidence::Possible, "any"),
];

/// Counts of one kind in one language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Score {
    pub truth: u64,
    /// Truth occurrences or edges that cannot be scored (no Atlas node).
    pub truth_not_comparable: u64,
    /// Comparable Atlas edges at each of [`LEVELS`].
    pub atlas: [u64; 3],
    /// Of those, the ones in the truth.
    pub tp: [u64; 3],
    /// Atlas edges left out: an end in a file the index does not cover, a
    /// target that is not a function or method, or a target no SCIP symbol
    /// maps to.
    pub atlas_not_comparable: u64,
}

impl Score {
    /// `tp / atlas` at a level; `None` when Atlas has no edges there.
    pub fn precision(&self, level: usize) -> Option<f64> {
        (self.atlas[level] > 0).then(|| self.tp[level] as f64 / self.atlas[level] as f64)
    }

    /// `tp / truth` at a level; `None` when there is no truth.
    pub fn recall(&self, level: usize) -> Option<f64> {
        (self.truth > 0).then(|| self.tp[level] as f64 / self.truth as f64)
    }
}

/// One false positive or false negative at the Resolved level.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Miss {
    pub path: String,
    pub line: u32,
    pub src: String,
    pub dst: String,
    /// True for an Atlas edge not in the truth, false for a truth edge
    /// Atlas lacks at Resolved or better.
    pub false_positive: bool,
    /// The Atlas confidence: of the false positive, or of the edge that is
    /// there below Resolved for a false negative.
    pub confidence: Option<Confidence>,
}

/// Scores and misses per language and kind (`Imports`, `Calls`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comparison {
    pub scores: BTreeMap<(LangGroup, EdgeKind), Score>,
    /// Sorted by path, line, source, target.
    pub misses: BTreeMap<(LangGroup, EdgeKind), Vec<Miss>>,
}

/// The best confidence and its site line per (source, target).
type BestEdges = BTreeMap<(NodeId, NodeId), (Confidence, u32)>;

/// Where a node is: file index and symbol index (none for a file node).
type Place = (u32, Option<u32>);

fn places(repo: &AtlasRepo) -> HashMap<NodeId, Place> {
    let mut m = HashMap::new();
    for (fi, f) in repo.files.iter().enumerate() {
        m.insert(f.id, (fi as u32, None));
        for (si, s) in f.symbols.iter().enumerate() {
            m.insert(s.id, (fi as u32, Some(si as u32)));
        }
    }
    m
}

fn display(repo: &AtlasRepo, p: Option<&Place>) -> String {
    match p {
        Some(&(f, None)) => repo.files[f as usize].path.clone(),
        Some(&(f, Some(s))) => {
            let file = &repo.files[f as usize];
            format!("{}::{}", file.path, file.symbols[s as usize].name)
        }
        None => "?".to_string(),
    }
}

/// Compares `edges` (any kinds; only `Imports` and `Calls` are scored) with
/// `truth`.
pub fn compare(
    repo: &AtlasRepo,
    map: &ScipMap,
    truth: &BTreeMap<LangGroup, GroupTruth>,
    edges: &[AtlasEdge],
) -> Comparison {
    let at = places(repo);
    let covered = |p: &Place| map.file_doc[p.0 as usize].is_some();
    // The best confidence per comparable (group, kind, src, dst).
    let mut atlas: BTreeMap<(LangGroup, EdgeKind), BestEdges> = BTreeMap::new();
    let mut out = Comparison::default();
    for (&g, t) in truth {
        out.scores.insert(
            (g, EdgeKind::Calls),
            Score {
                truth: t.calls.len() as u64,
                truth_not_comparable: t.calls_not_comparable,
                ..Score::default()
            },
        );
        if t.imports_available {
            out.scores.insert(
                (g, EdgeKind::Imports),
                Score {
                    truth: t.imports.len() as u64,
                    ..Score::default()
                },
            );
        }
    }
    for e in edges {
        if !matches!(e.kind, EdgeKind::Imports | EdgeKind::Calls) {
            continue;
        }
        let Some(sp) = at.get(&e.src) else { continue };
        let Some(g) = repo.files[sp.0 as usize].group() else {
            continue;
        };
        let Some(score) = out.scores.get_mut(&(g, e.kind)) else {
            continue;
        };
        let dp = at.get(&e.dst);
        let comparable = covered(sp)
            && dp.is_some_and(|dp| {
                covered(dp)
                    && match (e.kind, dp.1) {
                        (EdgeKind::Imports, None) => true,
                        (EdgeKind::Calls, Some(s)) => {
                            repo.files[dp.0 as usize].symbols[s as usize].is_callable()
                                && map.mapped_nodes.contains(&e.dst)
                        }
                        _ => false,
                    }
            });
        if !comparable {
            score.atlas_not_comparable += 1;
            continue;
        }
        let slot = atlas
            .entry((g, e.kind))
            .or_default()
            .entry((e.src, e.dst))
            .or_insert((e.confidence, e.line.unwrap_or(0)));
        if e.confidence > slot.0 {
            *slot = (e.confidence, e.line.unwrap_or(slot.1));
        }
    }
    let empty = BTreeMap::new();
    for (&(g, kind), score) in out.scores.iter_mut() {
        let t = &truth[&g];
        let truth_set = if kind == EdgeKind::Calls {
            &t.calls
        } else {
            &t.imports
        };
        let mine = atlas.get(&(g, kind)).unwrap_or(&empty);
        let mut misses = Vec::new();
        for (key, &(conf, line)) in mine {
            let hit = truth_set.contains_key(key);
            for (i, (floor, _)) in LEVELS.iter().enumerate() {
                if conf >= *floor {
                    score.atlas[i] += 1;
                    score.tp[i] += u64::from(hit);
                }
            }
            if !hit && conf >= Confidence::Resolved {
                let sp = at.get(&key.0);
                misses.push(Miss {
                    path: sp
                        .map(|p| repo.files[p.0 as usize].path.clone())
                        .unwrap_or_default(),
                    line,
                    src: display(repo, sp),
                    dst: display(repo, at.get(&key.1)),
                    false_positive: true,
                    confidence: Some(conf),
                });
            }
        }
        for (key, site) in truth_set {
            let have = mine.get(key).map(|c| c.0);
            if have.is_some_and(|c| c >= Confidence::Resolved) {
                continue;
            }
            misses.push(Miss {
                path: repo.files[site.file as usize].path.clone(),
                line: site.line,
                src: display(repo, at.get(&key.0)),
                dst: display(repo, at.get(&key.1)),
                false_positive: false,
                confidence: have,
            });
        }
        misses.sort();
        out.misses.insert((g, kind), misses);
    }
    out
}
