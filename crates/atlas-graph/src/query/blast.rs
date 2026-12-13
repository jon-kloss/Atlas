//! Blast radius: everything that depends on a selection, to a depth
//! (SDD 6.5).
//!
//! Follows edges backwards: `a` is in the blast radius of `b` when `a`
//! depends on `b`, directly (depth 1) or through a chain of dependants.

use super::{EdgeFilter, Scratch, collect_files, district_of, walkable};
use crate::memory::{Graph, Ix};

/// The deepest layer a result records (depths are `u8`). A larger `depth`
/// argument is treated as this.
pub const MAX_DEPTH: u32 = u8::MAX as u32;

/// The result of [`blast_radius`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blast {
    /// Each dependant and the layer it was first reached at (1 is a direct
    /// dependant): by layer, then by ascending index. The start nodes
    /// themselves are not in it.
    pub nodes: Vec<(Ix, u8)>,
    /// How many of `nodes` lie in each district, by ascending district
    /// index (see [`district_of`]). The counts sum to `nodes.len()`.
    pub per_district: Vec<(Ix, u32)>,
}

/// What depends on `start`, to `depth` layers (the default in the interface
/// is 2). A start that is a container stands for the files under it; those
/// files are never in the result. Depth 0 returns nothing.
///
/// Edges of several kinds between the same two files count that file once.
/// Starts that are symbols, removed or out of range are ignored.
pub fn blast_radius(
    g: &Graph,
    start: &[Ix],
    depth: u32,
    filter: &EdgeFilter,
    scratch: &mut Scratch,
) -> Blast {
    scratch.begin(g);
    let mut files = std::mem::take(&mut scratch.starts);
    let mut stack = std::mem::take(&mut scratch.stack);
    for &s in start {
        collect_files(g, s, &mut stack, &mut files);
    }
    let mut frontier = std::mem::take(&mut scratch.frontier);
    frontier.clear();
    for &f in &files {
        if scratch.visit(f) {
            frontier.push(f);
        }
    }
    // A container that is itself the start is not a result either.
    for &s in start {
        if walkable(g, s) {
            scratch.visit(s);
        }
    }
    files.clear();
    scratch.starts = files;
    scratch.stack = stack;

    let mut out = Blast::default();
    let mut next = std::mem::take(&mut scratch.next);
    for layer in 1..=depth.min(MAX_DEPTH) {
        if frontier.is_empty() {
            break;
        }
        next.clear();
        for &n in &frontier {
            for i in g.inc.row(n) {
                if !filter.accepts(g.inc.kind[i], g.inc.confidence[i]) {
                    continue;
                }
                let m = g.inc.target[i];
                if g.is_live(m) && scratch.visit(m) {
                    next.push(m);
                }
            }
        }
        next.sort_unstable();
        out.nodes.extend(next.iter().map(|&m| (m, layer as u8)));
        std::mem::swap(&mut frontier, &mut next);
    }
    frontier.clear();
    next.clear();
    scratch.frontier = frontier;
    scratch.next = next;

    let mut districts: Vec<Ix> = out.nodes.iter().map(|&(n, _)| district_of(g, n)).collect();
    districts.sort_unstable();
    for d in districts {
        match out.per_district.last_mut() {
            Some((last, c)) if *last == d => *c += 1,
            _ => out.per_district.push((d, 1)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use atlas_core::{Confidence::*, EdgeKind::*, NodeKind::*};

    use super::*;
    use crate::query::hand::build;

    // Units 0 and 1; modules 2 (in 0), 3 (in 1); files 4..=9.
    // 4,5 in module 2; 6,7,8 in module 3; 9 in module 2.
    // Dependency chain: 9 -> 8 -> 7 -> 6 -> 5 -> 4 (each depends on the next).
    fn sample() -> (Graph, Vec<Ix>) {
        let nodes = [
            (Unit, None),
            (Unit, None),
            (Module, Some(0)),
            (Module, Some(1)),
            (File, Some(2)),
            (File, Some(2)),
            (File, Some(3)),
            (File, Some(3)),
            (File, Some(3)),
            (File, Some(2)),
        ];
        let edges = [
            (9, 8, Imports, Resolved),
            (8, 7, Calls, Exact),
            (7, 6, UsesType, Likely),
            (6, 5, Inherits, Resolved),
            (5, 4, Imports, Resolved),
            // A second kind between the same pair: one neighbour only.
            (5, 4, Calls, Resolved),
            // Not a dependency kind.
            (4, 9, Tests, Resolved),
            (4, 8, Reads, Exact),
        ];
        build(&nodes, &edges)
    }

    fn run(g: &Graph, ix: &[Ix], start: &[usize], depth: u32, f: &EdgeFilter) -> Blast {
        let s: Vec<Ix> = start.iter().map(|&l| ix[l]).collect();
        blast_radius(g, &s, depth, f, &mut Scratch::new())
    }

    fn want(ix: &[Ix], pairs: &[(usize, u8)]) -> Vec<(Ix, u8)> {
        let mut v: Vec<(Ix, u8)> = pairs.iter().map(|&(l, d)| (ix[l], d)).collect();
        v.sort_by_key(|&(n, d)| (d, n));
        v
    }

    #[test]
    fn follows_dependants_not_dependencies() {
        let (g, ix) = sample();
        let f = EdgeFilter::dependencies();
        // Depth 0: nothing.
        assert!(run(&g, &ix, &[4], 0, &f).nodes.is_empty());
        // Depth 1 of file 4: direct dependants only (5), not the Tests edge.
        assert_eq!(run(&g, &ix, &[4], 1, &f).nodes, want(&ix, &[(5, 1)]));
        assert_eq!(
            run(&g, &ix, &[4], 2, &f).nodes,
            want(&ix, &[(5, 1), (6, 2)])
        );
        assert_eq!(
            run(&g, &ix, &[4], 3, &f).nodes,
            want(&ix, &[(5, 1), (6, 2), (7, 3)])
        );
        // Huge depth reaches the end of the chain and stops.
        assert_eq!(run(&g, &ix, &[4], u32::MAX, &f).nodes.len(), 5);
        // The other end has no dependants.
        assert!(run(&g, &ix, &[9], 5, &f).nodes.is_empty());
    }

    #[test]
    fn possible_edges_toggle() {
        let nodes = [(Unit, None), (File, Some(0)), (File, Some(0))];
        let (g, ix) = build(&nodes, &[(1, 2, Calls, Possible)]);
        let off = EdgeFilter::dependencies();
        assert!(run(&g, &ix, &[2], 2, &off).nodes.is_empty());
        let on = off.including_possible();
        assert_eq!(run(&g, &ix, &[2], 2, &on).nodes, want(&ix, &[(1, 1)]));
    }

    #[test]
    fn module_selection_is_the_union_of_its_files() {
        let (g, ix) = sample();
        let f = EdgeFilter::dependencies();
        // Module 3 holds files 6, 7, 8; the only dependant outside is 9 (of 8).
        // 5 is a dependency of 6, not a dependant.
        let r = run(&g, &ix, &[3], 1, &f);
        assert_eq!(
            r.nodes,
            want(&ix, &[(9, 1)])
                .into_iter()
                .chain(want(&ix, &[]))
                .collect::<Vec<_>>()
        );
        for l in [6, 7, 8] {
            assert!(!r.nodes.iter().any(|&(n, _)| n == ix[l]));
        }
        // The module's own node is not in the result either.
        assert!(!r.nodes.iter().any(|&(n, _)| n == ix[3]));
        // Union equals the union of the files.
        let by_files = {
            let mut all: Vec<Ix> = Vec::new();
            for l in [6, 7, 8] {
                all.extend(run(&g, &ix, &[l], 1, &f).nodes.iter().map(|&(n, _)| n));
            }
            all.sort_unstable();
            all.dedup();
            all.retain(|n| ![ix[6], ix[7], ix[8]].contains(n));
            all
        };
        let mut got: Vec<Ix> = r.nodes.iter().map(|&(n, _)| n).collect();
        got.sort_unstable();
        assert_eq!(got, by_files);
    }

    #[test]
    fn districts_sum_to_the_result() {
        let (g, ix) = sample();
        let f = EdgeFilter::dependencies();
        let r = run(&g, &ix, &[4], 5, &f);
        let total: u32 = r.per_district.iter().map(|&(_, c)| c).sum();
        assert_eq!(total as usize, r.nodes.len());
        // 5 and 9 are in unit 0; 6, 7, 8 in unit 1.
        let mut expect = vec![(ix[0], 1), (ix[1], 3)];
        // 5 is under module 2 (unit 0); 9 is a dependant of 8 at depth 5.
        expect[0].1 = 2;
        expect.sort();
        assert_eq!(r.per_district, expect);
    }

    #[test]
    fn scratch_reuse_gives_the_same_answer() {
        let (g, ix) = sample();
        let f = EdgeFilter::dependencies();
        let mut s = Scratch::new();
        let a = blast_radius(&g, &[ix[4]], 3, &f, &mut s);
        let _ = blast_radius(&g, &[ix[7]], 2, &f, &mut s);
        let b = blast_radius(&g, &[ix[4]], 3, &f, &mut s);
        assert_eq!(a, b);
    }

    #[test]
    fn depth_is_clamped_to_255_layers() {
        let n = 300;
        let mut nodes = vec![(Unit, None)];
        nodes.extend((1..n).map(|_| (File, Some(0))));
        let edges: Vec<_> = (2..n).map(|i| (i, i - 1, Imports, Resolved)).collect();
        let (g, ix) = build(&nodes, &edges);
        let r = run(&g, &ix, &[1], 1000, &EdgeFilter::dependencies());
        assert_eq!(r.nodes.len(), MAX_DEPTH as usize);
        assert_eq!(r.nodes.last().unwrap().1, 255);
    }

    #[test]
    fn bad_starts_are_ignored() {
        let (g, ix) = sample();
        let f = EdgeFilter::dependencies();
        let mut s = Scratch::new();
        let r = blast_radius(
            &g,
            &[ix[4], 9999, crate::memory::SYMBOL_BIT | 3],
            1,
            &f,
            &mut s,
        );
        assert_eq!(r.nodes, want(&ix, &[(5, 1)]));
    }
}
