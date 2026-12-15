//! Path between: the shortest dependency paths that link two nodes
//! (SDD 6.5).

use atlas_core::Confidence;

use super::{EdgeFilter, Scratch, walkable};
use crate::memory::{Graph, Ix};

/// The default for `max_paths` (open question Q15).
pub const DEFAULT_MAX_PATHS: usize = 20;

/// The most paths a caller may ask for.
pub const MAX_PATHS: usize = 200;

/// The confidence of the step from `a` to `b`: the strongest edge between
/// them that `f` accepts (edges of several kinds make one step). A step of a
/// found path always has one; `Possible` is the fallback otherwise.
pub fn step_confidence(g: &Graph, f: &EdgeFilter, a: Ix, b: Ix) -> Confidence {
    g.out
        .row(a)
        .filter(|&i| g.out.target[i] == b && f.accepts(g.out.kind[i], g.out.confidence[i]))
        .map(|i| g.out.confidence[i])
        .max()
        .unwrap_or(Confidence::Possible)
}

/// The shortest directed paths from `a` to `b` along dependency edges, so
/// that `a` depends on each node after it and the last depends on `b`: each
/// path starts with `a` and ends with `b`.
///
/// All shortest paths have the same length. At most `max_paths` are
/// returned, in a fixed order: lexicographic by node index from the start of
/// the path. Edges of several kinds between two nodes make one step.
///
/// Empty when there is no path, when `a == b`, when `max_paths` is 0, and
/// when either node is a symbol, removed or out of range. The query is
/// directed: ask `paths_between(g, b, a, ..)` for the other direction.
pub fn paths_between(
    g: &Graph,
    a: Ix,
    b: Ix,
    filter: &EdgeFilter,
    max_paths: usize,
    scratch: &mut Scratch,
) -> Vec<Vec<Ix>> {
    if a == b || max_paths == 0 || !walkable(g, a) || !walkable(g, b) {
        return Vec::new();
    }
    scratch.begin(g);
    let mut frontier = std::mem::take(&mut scratch.frontier);
    let mut next = std::mem::take(&mut scratch.next);
    scratch.visit(a);
    scratch.dist[a as usize] = 0;
    frontier.push(a);
    let mut layer = 0u32;
    // Layers from `a` until the one holding `b` is complete.
    while !frontier.is_empty() && !scratch.is_seen(b) {
        layer += 1;
        next.clear();
        for &n in &frontier {
            for i in g.out.row(n) {
                if !filter.accepts(g.out.kind[i], g.out.confidence[i]) {
                    continue;
                }
                let m = g.out.target[i];
                if g.is_live(m) && scratch.visit(m) {
                    scratch.dist[m as usize] = layer;
                    next.push(m);
                }
            }
        }
        std::mem::swap(&mut frontier, &mut next);
    }
    let reached = scratch.is_seen(b);
    // Mark the nodes on some shortest path, walking back from `b`.
    if reached {
        frontier.clear();
        scratch.mark_good(b);
        frontier.push(b);
        for d in (1..=layer).rev() {
            next.clear();
            for &n in &frontier {
                for i in g.inc.row(n) {
                    if !filter.accepts(g.inc.kind[i], g.inc.confidence[i]) {
                        continue;
                    }
                    let m = g.inc.target[i];
                    if scratch.is_seen(m)
                        && scratch.dist[m as usize] == d - 1
                        && scratch.mark_good(m)
                    {
                        next.push(m);
                    }
                }
            }
            std::mem::swap(&mut frontier, &mut next);
        }
    }
    frontier.clear();
    next.clear();
    scratch.frontier = frontier;
    scratch.next = next;
    if !reached {
        return Vec::new();
    }
    // Walk forward from `a` over good nodes only, lowest index first, so
    // every branch ends at `b` and the cap cuts the enumeration short.
    let mut paths = Vec::new();
    let mut path = vec![a];
    let mut choices: Vec<Vec<Ix>> = vec![successors(g, a, filter, scratch)];
    while let Some(top) = choices.last_mut() {
        let Some(n) = top.pop() else {
            choices.pop();
            path.pop();
            continue;
        };
        path.push(n);
        if n == b {
            paths.push(path.clone());
            path.pop();
            if paths.len() == max_paths {
                break;
            }
        } else {
            choices.push(successors(g, n, filter, scratch));
        }
    }
    paths
}

/// Good successors of `n` one layer further out, descending by index so
/// that `pop` yields the lowest.
fn successors(g: &Graph, n: Ix, filter: &EdgeFilter, scratch: &Scratch) -> Vec<Ix> {
    let d = scratch.dist[n as usize] + 1;
    let mut v: Vec<Ix> = g
        .out
        .row(n)
        .filter(|&i| filter.accepts(g.out.kind[i], g.out.confidence[i]))
        .map(|i| g.out.target[i])
        .filter(|&m| g.is_live(m) && scratch.is_good(m) && scratch.dist[m as usize] == d)
        .collect();
    v.sort_unstable_by(|x, y| y.cmp(x));
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use atlas_core::{Confidence::*, EdgeKind::*, NodeKind::*};

    use super::*;
    use crate::query::hand::build;

    fn files(n: usize) -> Vec<(atlas_core::NodeKind, Option<usize>)> {
        let mut v = vec![(Unit, None)];
        v.extend((1..n).map(|_| (File, Some(0))));
        v
    }

    fn named(paths: &[Vec<Ix>], ix: &[Ix]) -> Vec<Vec<usize>> {
        paths
            .iter()
            .map(|p| {
                p.iter()
                    .map(|n| ix.iter().position(|x| x == n).unwrap())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn chain_pins_direction() {
        // 1 -> 2 -> 3: 1 depends on 2, 2 on 3.
        let (g, ix) = build(
            &files(4),
            &[(1, 2, Imports, Resolved), (2, 3, Calls, Resolved)],
        );
        let f = EdgeFilter::dependencies();
        let mut s = Scratch::new();
        let fwd = paths_between(&g, ix[1], ix[3], &f, 20, &mut s);
        assert_eq!(named(&fwd, &ix), vec![vec![1, 2, 3]]);
        assert!(paths_between(&g, ix[3], ix[1], &f, 20, &mut s).is_empty());
        // a == b, cap 0 and bad nodes.
        assert!(paths_between(&g, ix[1], ix[1], &f, 20, &mut s).is_empty());
        assert!(paths_between(&g, ix[1], ix[3], &f, 0, &mut s).is_empty());
        assert!(paths_between(&g, ix[1], 999, &f, 20, &mut s).is_empty());
    }

    #[test]
    fn all_shortest_paths_in_index_order_with_a_cap() {
        // Diamonds: 1 -> {2,3,4} -> 5, plus a longer way 1 -> 6 -> 7 -> 5,
        // and a repeated edge kind 2 -> 5.
        let e = [
            (1, 2, Imports, Resolved),
            (1, 3, Imports, Resolved),
            (1, 4, Imports, Resolved),
            (2, 5, Imports, Resolved),
            (2, 5, Calls, Resolved),
            (3, 5, Imports, Resolved),
            (4, 5, Imports, Resolved),
            (1, 6, Imports, Resolved),
            (6, 7, Imports, Resolved),
            (7, 5, Imports, Resolved),
        ];
        let (g, ix) = build(&files(8), &e);
        let f = EdgeFilter::dependencies();
        let mut s = Scratch::new();
        let all = paths_between(&g, ix[1], ix[5], &f, 20, &mut s);
        let mut by_index: Vec<Vec<Ix>> = all.clone();
        by_index.sort();
        assert_eq!(all, by_index, "fixed order: lexicographic by index");
        let mut mids: Vec<usize> = named(&all, &ix).iter().map(|p| p[1]).collect();
        mids.sort_unstable();
        assert_eq!(mids, vec![2, 3, 4]);
        assert!(all.iter().all(|p| p.len() == 3));
        // The cap keeps the first ones in the same order.
        let two = paths_between(&g, ix[1], ix[5], &f, 2, &mut s);
        assert_eq!(two, all[..2]);
        // Repeat gives the same.
        assert_eq!(paths_between(&g, ix[1], ix[5], &f, 20, &mut s), all);
    }

    #[test]
    fn filter_applies() {
        let (g, ix) = build(
            &files(4),
            &[
                (1, 2, Imports, Possible),
                (2, 3, Reads, Exact),
                (1, 3, Calls, Resolved),
            ],
        );
        let f = EdgeFilter::dependencies();
        let mut s = Scratch::new();
        let p = paths_between(&g, ix[1], ix[3], &f, 20, &mut s);
        assert_eq!(named(&p, &ix), vec![vec![1, 3]]);
        // With a Possible edge the route through 2 is no shorter, and Reads is
        // not a dependency kind.
        let p = paths_between(&g, ix[1], ix[2], &f.including_possible(), 20, &mut s);
        assert_eq!(named(&p, &ix), vec![vec![1, 2]]);
        assert!(paths_between(&g, ix[1], ix[2], &f, 20, &mut s).is_empty());
    }
}
