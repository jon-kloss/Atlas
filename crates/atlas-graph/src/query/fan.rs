//! Fan-in, fan-out and hubs (SDD 6.3, 9; open question Q12).
//!
//! Counts are of distinct other files, not of edges: a file that imports
//! and calls another counts it once, and a self edge counts nothing. Only
//! live files and edges the filter accepts take part.

use super::scc::Dense;
use super::{EdgeFilter, is_test};
use crate::memory::{Graph, Ix};

/// The distinct files each file depends on, indexed by structure index (0
/// for anything that is not a live file).
pub fn fan_out(g: &Graph, filter: &EdgeFilter) -> Vec<u32> {
    let d = Dense::files(g, filter, &mut Vec::new());
    let mut out = vec![0; g.structure_len()];
    for (i, &f) in d.nodes.iter().enumerate() {
        out[f as usize] = d.row(i as u32).len() as u32;
    }
    out
}

/// The distinct files that depend on each file, test files included,
/// indexed by structure index (0 for anything that is not a live file).
pub fn fan_in(g: &Graph, filter: &EdgeFilter) -> Vec<u32> {
    fan_in_of(g, &Dense::files(g, filter, &mut Vec::new()), |_| true)
}

fn fan_in_of(g: &Graph, d: &Dense, counted: impl Fn(Ix) -> bool) -> Vec<u32> {
    let mut out = vec![0; g.structure_len()];
    for (i, &f) in d.nodes.iter().enumerate() {
        if counted(f) {
            for &t in d.row(i as u32) {
                out[d.nodes[t as usize] as usize] += 1;
            }
        }
    }
    out
}

/// The smallest number of direct non-test dependants a hub has.
pub const HUB_FLOOR: u32 = 20;

/// Whether `dependants` direct non-test dependants make a hub among
/// `non_test_files` non-test files: more than 5% of them, and at least
/// [`HUB_FLOOR`] (SDD 6.3).
pub fn is_hub(dependants: u32, non_test_files: u32) -> bool {
    dependants >= HUB_FLOOR && u64::from(dependants) * 20 > u64::from(non_test_files)
}

/// The hub files, by ascending index: files whose distinct direct non-test
/// dependants are more than 5% of the live non-test files and at least 20
/// (open question Q12: direct dependants).
pub fn hubs(g: &Graph, filter: &EdgeFilter) -> Vec<Ix> {
    let d = Dense::files(g, filter, &mut Vec::new());
    let non_test = d.nodes.iter().filter(|&&f| !is_test(g, f)).count() as u32;
    let fan = fan_in_of(g, &d, |f| !is_test(g, f));
    d.nodes
        .iter()
        .copied()
        .filter(|&f| is_hub(fan[f as usize], non_test))
        .collect()
}

#[cfg(test)]
mod tests {
    use atlas_core::{Confidence::*, EdgeKind::*, NodeFlags, NodeKind::*};

    use super::*;
    use crate::query::hand::build;

    #[test]
    fn fan_counts_distinct_files() {
        // Module 0; files 1..=4. 1 imports and calls 2 (one neighbour), 1
        // uses 3, 4 inherits 2, 2 -> 2 self edge, 3 -> 2 only Possible,
        // 4 -> 1 Tests (not a dependency).
        let nodes = [
            (Module, None),
            (File, Some(0)),
            (File, Some(0)),
            (File, Some(0)),
            (File, Some(0)),
        ];
        let edges = [
            (1, 2, Imports, Resolved),
            (1, 2, Calls, Likely),
            (1, 3, UsesType, Exact),
            (4, 2, Inherits, Resolved),
            (2, 2, Imports, Resolved),
            (3, 2, Calls, Possible),
            (4, 1, Tests, Exact),
        ];
        let (g, ix) = build(&nodes, &edges);
        let f = EdgeFilter::dependencies();
        let (fi, fo) = (fan_in(&g, &f), fan_out(&g, &f));
        let at = |v: &[u32], l: usize| v[ix[l] as usize];
        assert_eq!(
            [1, 2, 3, 4].map(|l| (at(&fi, l), at(&fo, l))),
            [(0, 2), (2, 0), (1, 0), (0, 1)]
        );
        assert_eq!((at(&fi, 0), at(&fo, 0)), (0, 0));
        let fi = fan_in(&g, &f.including_possible());
        assert_eq!(at(&fi, 2), 3);
    }

    /// `dependants` non-test files that each depend on file 1, plus
    /// `others` non-test files with no edges and 5 test files that also
    /// depend on file 1 (they never count).
    fn star(dependants: usize, others: usize) -> (Graph, Vec<Ix>) {
        let mut nodes = vec![(Module, None), (File, Some(0))];
        let mut edges = Vec::new();
        for i in 0..dependants + others + 5 {
            nodes.push((File, Some(0)));
            if i < dependants || i >= dependants + others {
                edges.push((nodes.len() - 1, 1, Imports, Resolved));
            }
        }
        let (mut g, ix) = build(&nodes, &edges);
        for i in dependants + others..dependants + others + 5 {
            g.s.flags[ix[i + 2] as usize] = NodeFlags::TEST;
        }
        (g, ix)
    }

    fn hub_at(dependants: usize, others: usize) -> bool {
        let (g, ix) = star(dependants, others);
        let h = hubs(&g, &EdgeFilter::dependencies());
        assert!(h.iter().all(|&n| n == ix[1]));
        h == vec![ix[1]]
    }

    #[test]
    fn hubs_need_twenty_dependants() {
        // Few files: 5% is never the limit, the floor is.
        assert!(!hub_at(19, 0));
        assert!(hub_at(20, 0));
        assert!(hub_at(21, 0));
    }

    #[test]
    fn hubs_need_more_than_five_percent() {
        // Non-test files: the hub itself, the dependants and the others.
        // 30 of 600 is exactly 5%: not a hub. 30 of 599 is more.
        assert!(!hub_at(30, 600 - 31));
        assert!(hub_at(30, 599 - 31));
        assert!(hub_at(31, 600 - 32));
        assert!(!is_hub(30, 600));
        assert!(is_hub(30, 599));
        assert!(!is_hub(19, 20));
    }
}
