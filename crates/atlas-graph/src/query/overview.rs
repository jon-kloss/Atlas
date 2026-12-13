//! The graph facts behind the briefing and the first tour (story #366):
//! containment (nearest unit, district, files under each node), languages,
//! reach with landmarks and file cycles, one-way unit boundaries, and the
//! orders the briefing ranks by. Pure array work over the in-memory graph,
//! so it builds for the browser too; the text, the manifests and the README
//! are `atlas-index`'s part.
//!
//! Every list is sorted by a stated key, so the same graph gives the same
//! output whatever order hash maps iterate in.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use atlas_core::{FileKind, Lang, NodeFlags, NodeKind};

use super::EdgeFilter;
use super::cycles::{Cycle, file_cycles};
use super::reach::{ReachPlan, ReachScratch, landmarks, reach_blocks, reach_finish};
use crate::memory::{Graph, Ix, NONE};

/// The display name of a language; TSX counts as TypeScript.
pub fn lang_label(l: Lang) -> &'static str {
    match l {
        Lang::C => "C",
        Lang::Cpp => "C++",
        Lang::Rust => "Rust",
        Lang::Python => "Python",
        Lang::TypeScript | Lang::Tsx => "TypeScript",
        Lang::JavaScript => "JavaScript",
        Lang::Go => "Go",
        Lang::CSharp => "C#",
        Lang::Java => "Java",
        Lang::Other => "other",
    }
}

/// Code files (source and test kinds, a known language) per language label.
pub type LangCounts = BTreeMap<&'static str, u64>;

/// What [`overview`] computes.
#[derive(Clone, Debug, Default)]
pub struct Overview {
    /// Live files, in id order.
    pub files: Vec<Ix>,
    /// Nearest unit at or above each structure node, or [`NONE`].
    pub unit_of: Vec<Ix>,
    /// The root of each structure node's parent chain, or [`NONE`] for a
    /// node that is not live.
    pub district: Vec<Ix>,
    /// The part of the repository each structure node is in, for counting
    /// "how many parts" and grouping: its nearest unit; when that is a unit
    /// at the repository root (empty path), or there is none, the first
    /// container below the root on its chain, else its district.
    pub area: Vec<Ix>,
    /// Live files at or under each structure node.
    pub file_count: Vec<u32>,
    /// Live units, by path ascending.
    pub units: Vec<Ix>,
    /// Code files per language, for the whole graph.
    pub langs: LangCounts,
    /// The same per unit, counting each file for its nearest unit only.
    pub unit_langs: HashMap<Ix, LangCounts>,
    /// Whether any dependency edge is loaded.
    pub edges: bool,
    /// Reach per structure index (empty without edges).
    pub reach: Vec<u32>,
    /// Landmarks with a reach above 0, highest first.
    pub landmarks: Vec<Ix>,
    /// File cycles, largest first.
    pub cycles: Vec<Cycle>,
    /// One-way unit pairs, ranked: see [`Overview::boundaries`].
    pub boundaries: Vec<(Ix, Ix, u32)>,
}

/// Compute the overview with `filter` for reach, cycles and the strong side
/// of boundaries; at most `max_boundaries` boundaries are kept.
pub fn overview(g: &Graph, filter: &EdgeFilter, max_boundaries: usize) -> Overview {
    let n = g.structure_len();
    let files: Vec<Ix> = g.nodes().filter(|&i| g.kind(i) == NodeKind::File).collect();
    let mut unit_of = vec![NONE; n];
    let mut district = vec![NONE; n];
    let mut chain = Vec::new();
    for i in g.nodes() {
        // Walk up to a node already done, then fill the chain back.
        let mut c = i;
        while district[c as usize] == NONE {
            chain.push(c);
            match g.parent(c) {
                Some(p) => c = p,
                None => break,
            }
        }
        let (mut u, d) = if district[c as usize] == NONE {
            (NONE, c)
        } else {
            (unit_of[c as usize], district[c as usize])
        };
        while let Some(x) = chain.pop() {
            if g.kind(x) == NodeKind::Unit {
                u = x;
            }
            unit_of[x as usize] = u;
            district[x as usize] = d;
        }
    }
    let mut area = vec![NONE; n];
    for i in g.nodes() {
        let u = unit_of[i as usize];
        area[i as usize] = if u != NONE && !g.path(u).is_empty() {
            u
        } else {
            // The child of the root on i's chain, if it is a container.
            let mut c = i;
            let mut below = NONE;
            while let Some(p) = g.parent(c) {
                below = c;
                c = p;
            }
            if below != NONE && !matches!(g.kind(below), NodeKind::File) {
                below
            } else {
                district[i as usize]
            }
        };
    }
    let mut file_count = vec![0u32; n];
    for &f in &files {
        let mut c = Some(f);
        while let Some(x) = c {
            file_count[x as usize] += 1;
            c = g.parent(x);
        }
    }
    let mut units: Vec<Ix> = g.nodes().filter(|&i| g.kind(i) == NodeKind::Unit).collect();
    units.sort_unstable_by(|a, b| g.path(*a).cmp(g.path(*b)));
    let mut langs = LangCounts::new();
    let mut unit_langs: HashMap<Ix, LangCounts> = HashMap::new();
    for &f in &files {
        let kind = g.subkind(f).file_kind(NodeKind::File);
        let lang = g.lang(f);
        if matches!(kind, Some(FileKind::Source | FileKind::Test)) && lang != Lang::Other {
            *langs.entry(lang_label(lang)).or_default() += 1;
            let u = unit_of[f as usize];
            if u != NONE {
                *unit_langs
                    .entry(u)
                    .or_default()
                    .entry(lang_label(lang))
                    .or_default() += 1;
            }
        }
    }
    let edges = (0..g.out.len()).any(|e| g.out.kind[e].is_dependency());
    // Reach and the file cycles share one condensation.
    let (reach, cycles) = if edges {
        let plan = ReachPlan::new(g, filter);
        let mut acc = plan.accumulator();
        reach_blocks(
            &plan,
            0..plan.component_count(),
            &mut ReachScratch::new(),
            &mut acc,
        );
        (
            reach_finish(g, &plan, &acc),
            file_cycles(g, plan.components()),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let landmarks = if edges {
        landmarks(g, &reach)
            .into_iter()
            .filter(|&f| reach[f as usize] > 0)
            .collect()
    } else {
        Vec::new()
    };
    let mut ov = Overview {
        files,
        unit_of,
        district,
        area,
        file_count,
        units,
        langs,
        unit_langs,
        edges,
        reach,
        landmarks,
        cycles,
        boundaries: Vec::new(),
    };
    ov.boundaries = one_way_boundaries(g, &ov, filter, max_boundaries);
    ov
}

/// The language with the most code files in `counts`, its files and all
/// code files; ties go to the label first in order.
pub fn top_language(counts: &LangCounts) -> Option<(&'static str, u64, u64)> {
    let total = counts.values().sum();
    counts
        .iter()
        .fold(
            None,
            |best: Option<(&'static str, u64)>, (&l, &n)| match best {
                Some((_, m)) if m >= n => best,
                _ => Some((l, n)),
            },
        )
        .map(|(l, n)| (l, n, total))
}

/// One-way unit pairs `(x, y, files)`: `files` files at or under unit `y`
/// have a dependency edge `filter` accepts to a file at or under unit `x`,
/// and no file at or under `x` has a dependency edge of any confidence to a
/// file at or under `y`, so "nothing in `x` depends on `y`" holds for every
/// stored dependency edge, nested units included. Pairs where one unit holds
/// the other are left out. Most files first, then by the paths of `x` and
/// `y`; at most `max` pairs.
pub fn one_way_boundaries(
    g: &Graph,
    ov: &Overview,
    filter: &EdgeFilter,
    max: usize,
) -> Vec<(Ix, Ix, u32)> {
    if !ov.edges || ov.units.len() < 2 {
        return Vec::new();
    }
    // The units holding a node, nearest first.
    let units_of = |n: Ix, out: &mut Vec<Ix>| {
        out.clear();
        let mut u = ov.unit_of[n as usize];
        while u != NONE {
            out.push(u);
            u = g.parent(u).map_or(NONE, |p| ov.unit_of[p as usize]);
        }
    };
    let mut any: HashSet<(Ix, Ix)> = HashSet::new();
    let mut strong: HashMap<(Ix, Ix), u32> = HashMap::new();
    let (mut from, mut to) = (Vec::new(), Vec::new());
    let mut counted: Vec<(Ix, Ix)> = Vec::new();
    for &f in &ov.files {
        units_of(f, &mut from);
        if from.is_empty() {
            continue;
        }
        counted.clear();
        for e in g.out.row(f) {
            let kind = g.out.kind[e];
            let t = g.out.target[e];
            if !kind.is_dependency() || !g.is_live(t) {
                continue;
            }
            units_of(t, &mut to);
            let accepted = filter.accepts(kind, g.out.confidence[e]);
            for &a in &from {
                for &b in &to {
                    // Same unit, or one holds the other.
                    if from.contains(&b) || to.contains(&a) {
                        continue;
                    }
                    any.insert((a, b));
                    if accepted && !counted.contains(&(a, b)) {
                        counted.push((a, b));
                        *strong.entry((a, b)).or_default() += 1;
                    }
                }
            }
        }
    }
    // (y, x) in `strong`: y depends on x.
    let mut found: Vec<(Ix, Ix, u32)> = strong
        .into_iter()
        .filter(|((y, x), _)| !any.contains(&(*x, *y)))
        .map(|((y, x), files)| (x, y, files))
        .collect();
    found.sort_unstable_by(|a, b| {
        b.2.cmp(&a.2)
            .then(g.path(a.0).cmp(g.path(b.0)))
            .then(g.path(a.1).cmp(g.path(b.1)))
    });
    found.truncate(max);
    found
}

/// Top-level containers holding files (districts), most files first, then
/// by path.
pub fn districts(g: &Graph, ov: &Overview) -> Vec<Ix> {
    let mut d: Vec<Ix> = g
        .roots()
        .filter(|&r| g.kind(r) != NodeKind::File && ov.file_count[r as usize] > 0)
        .collect();
    d.sort_unstable_by(|a, b| by_files_then_path(g, ov, *a, *b));
    d
}

/// The outermost units inside unit or container `d` (not `d` itself), most
/// files first, then by path.
pub fn inner_units(g: &Graph, ov: &Overview, d: Ix) -> Vec<Ix> {
    let mut v: Vec<Ix> = ov
        .units
        .iter()
        .copied()
        .filter(|&u| {
            u != d
                && ov.district[u as usize] == d
                && g.parent(u).is_none_or(|p| {
                    let up = ov.unit_of[p as usize];
                    up == NONE || up == d
                })
        })
        .collect();
    v.sort_unstable_by(|a, b| by_files_then_path(g, ov, *a, *b));
    v
}

fn by_files_then_path(g: &Graph, ov: &Overview, a: Ix, b: Ix) -> Ordering {
    ov.file_count[b as usize]
        .cmp(&ov.file_count[a as usize])
        .then(g.path(a).cmp(g.path(b)))
}

/// The deepest node that holds every one of `members`, if any.
pub fn common_container(g: &Graph, members: &[Ix]) -> Option<Ix> {
    let chain = |n: Ix| {
        let mut v = Vec::new();
        let mut c = g.parent(n);
        while let Some(x) = c {
            v.push(x);
            c = g.parent(x);
        }
        v.reverse();
        v
    };
    let mut common = chain(*members.first()?);
    for &m in &members[1..] {
        let other = chain(m);
        let k = common
            .iter()
            .zip(&other)
            .take_while(|(a, b)| a == b)
            .count();
        common.truncate(k);
    }
    common.last().copied()
}

/// Whether a path is in a test, example, benchmark or fuzz folder, or is
/// such a file: a segment (its name before the first dot) that is
/// `tests`, `examples`, `benches`, `fuzz` and the like, starts with `test`,
/// or ends with `_test`, `-test`, `_tests` or `-tests`. `latest` and
/// `contest` are not.
pub fn is_aux_path(path: &[u8]) -> bool {
    path.split(|&b| b == b'/').any(|seg| {
        let s = seg.to_ascii_lowercase();
        let stem = s.split(|&b| b == b'.').next().unwrap_or(&s);
        matches!(
            stem,
            b"example"
                | b"examples"
                | b"bench"
                | b"benches"
                | b"benchmark"
                | b"benchmarks"
                | b"fuzz"
                | b"fuzz_targets"
                | b"demo"
                | b"demos"
        ) || stem.starts_with(b"test")
            || [&b"_test"[..], b"-test", b"_tests", b"-tests"]
                .iter()
                .any(|end| stem.ends_with(end))
    })
}

/// A program or library root found for a unit, for [`entry_order`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryKey {
    pub unit: Ix,
    pub file: Ix,
    pub program: bool,
}

/// Whether an entry is a test, example, benchmark or fuzz target.
pub fn is_aux_entry(g: &Graph, e: &EntryKey) -> bool {
    is_aux_path(g.path(e.file)) || g.flags(e.file).contains(NodeFlags::TEST)
}

/// The front-door order: other targets before test, example, benchmark and
/// fuzz ones; programs before libraries; shallower units first; then units
/// with more files; then by file path.
pub fn entry_order(g: &Graph, ov: &Overview, a: &EntryKey, b: &EntryKey) -> Ordering {
    let depth = |u: Ix| {
        let p = g.path(u);
        if p.is_empty() {
            0
        } else {
            1 + p.iter().filter(|&&b| b == b'/').count()
        }
    };
    is_aux_entry(g, a)
        .cmp(&is_aux_entry(g, b))
        .then((!a.program).cmp(&!b.program))
        .then(depth(a.unit).cmp(&depth(b.unit)))
        .then(ov.file_count[b.unit as usize].cmp(&ov.file_count[a.unit as usize]))
        .then(g.path(a.file).cmp(g.path(b.file)))
}

#[cfg(test)]
mod tests {
    use atlas_core::{Confidence, EdgeKind, NodeKind};

    use super::*;
    use crate::query::hand::build;

    #[test]
    fn aux_paths() {
        assert!(is_aux_path(b"tests-integration/src/bin/x.rs"));
        assert!(is_aux_path(b"crates/x/benches/a.rs"));
        assert!(is_aux_path(b"fuzz/fuzz_targets/a.rs"));
        assert!(is_aux_path(b"src/smoke_test.rs"));
        assert!(!is_aux_path(b"crates/core/main.rs"));
        assert!(!is_aux_path(b"contest/src/main.rs"));
        assert!(!is_aux_path(b"latest/main.rs"));
    }

    /// Units 0, 1, 2 with files 3, 4, 5; 3 -> 4 Likely, 5 -> 4 Possible,
    /// 4 -> 5 Resolved. Unit 1 depends on nothing in 0, and 0 depends on 1:
    /// one boundary (x = 1, y = 0). 1 and 2 depend on each other at some
    /// confidence: no boundary there.
    #[test]
    fn boundaries_need_no_edge_back_at_any_confidence() {
        let (g, ix) = build(
            &[
                (NodeKind::Unit, None),
                (NodeKind::Unit, None),
                (NodeKind::Unit, None),
                (NodeKind::File, Some(0)),
                (NodeKind::File, Some(1)),
                (NodeKind::File, Some(2)),
            ],
            &[
                (3, 4, EdgeKind::Imports, Confidence::Likely),
                (5, 4, EdgeKind::Calls, Confidence::Possible),
                (4, 5, EdgeKind::Calls, Confidence::Resolved),
            ],
        );
        let ov = overview(&g, &EdgeFilter::dependencies(), 5);
        assert_eq!(ov.boundaries, [(ix[1], ix[0], 1)]);
        assert_eq!(ov.unit_of[ix[3] as usize], ix[0]);
        assert_eq!(ov.district[ix[5] as usize], ix[2]);
        assert_eq!(ov.file_count[ix[1] as usize], 1);
        assert_eq!(common_container(&g, &[ix[3], ix[4]]), None);
        assert_eq!(common_container(&g, &[ix[3]]), Some(ix[0]));
    }

    /// Unit 0 holds unit 1; unit 2 is apart. File 3 (in 0) uses file 5 (in
    /// 2); file 4 (in 1, so also in 0) is used by file 5. No boundary
    /// between 0 and 2 (both ways), none between 0 and 1 (nested); 1 and 2:
    /// 2 depends on 1, 1 on nothing of 2.
    #[test]
    fn nested_units_count_for_their_holders() {
        let (g, ix) = build(
            &[
                (NodeKind::Unit, None),
                (NodeKind::Unit, Some(0)),
                (NodeKind::Unit, None),
                (NodeKind::File, Some(0)),
                (NodeKind::File, Some(1)),
                (NodeKind::File, Some(2)),
            ],
            &[
                (3, 5, EdgeKind::Imports, Confidence::Resolved),
                (5, 4, EdgeKind::Imports, Confidence::Resolved),
            ],
        );
        let ov = overview(&g, &EdgeFilter::dependencies(), 5);
        assert_eq!(ov.boundaries, [(ix[1], ix[2], 1)]);
    }

    #[test]
    fn top_language_breaks_ties_by_label() {
        let mut c = LangCounts::new();
        c.insert("Rust", 3);
        c.insert("Python", 3);
        c.insert("Go", 1);
        assert_eq!(top_language(&c), Some(("Python", 3, 7)));
        assert_eq!(top_language(&LangCounts::new()), None);
    }
}
