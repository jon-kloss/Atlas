//! Dependency cycles between files and between modules (SDD 6.5, 9; open
//! question Q11).
//!
//! "Every cycle" is read as one cycle group per strongly connected
//! component with more than one member: listing every elementary cycle can
//! take exponential time. The size of a cycle is its member count. Each
//! group keeps one shortest closed walk for drawing.

use atlas_core::NodeKind;

use super::EdgeFilter;
use super::scc::{Components, Dense, DenseScc, tarjan};
use crate::memory::{Graph, Ix, NONE};

/// One cycle group: files, or modules, that all depend on each other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cycle {
    /// Every member, by ascending index.
    pub members: Vec<Ix>,
    /// A shortest closed walk through the member with the smallest index:
    /// it starts there, each node depends on the next, and the last
    /// depends on the first again. Every node in it is a member.
    pub loop_path: Vec<Ix>,
}

impl Cycle {
    /// The member count.
    pub fn size(&self) -> usize {
        self.members.len()
    }
}

/// The file cycles of `comps`: its components with more than one file,
/// largest first, then by the smallest path among the members, bytes
/// ascending.
pub fn file_cycles(g: &Graph, comps: &Components) -> Vec<Cycle> {
    cycles_of(g, &comps.dense, &comps.scc)
}

/// The module cycles: files are replaced by their parent module, edges
/// inside one module are dropped, and the same search runs on what is
/// left. Files whose parent is not a module (a file at the root of a unit)
/// take no part. Members and loops are module indexes.
pub fn module_cycles(g: &Graph, filter: &EdgeFilter) -> Vec<Cycle> {
    let mut local = Vec::new();
    let files = Dense::files(g, filter, &mut local);
    let modules = module_graph(g, &files, &mut local);
    let scc = tarjan(&modules);
    cycles_of(g, &modules, &scc)
}

/// The size of the file cycle each file belongs to, by structure index: 0
/// for files in no cycle and for anything that is not a live file.
pub fn cycle_size(g: &Graph, comps: &Components) -> Vec<u32> {
    let mut out = vec![0; g.structure_len()];
    for c in 0..comps.len() as u32 {
        let size = comps.size(c);
        if size > 1 {
            for f in comps.members(c) {
                out[f as usize] = size as u32;
            }
        }
    }
    out
}

/// Modules and the module-to-module edges of a file graph. `local` is
/// reused as working memory.
fn module_graph(g: &Graph, files: &Dense, local: &mut Vec<u32>) -> Dense {
    local.clear();
    local.resize(g.structure_len(), NONE);
    let mut nodes = Vec::new();
    for n in 0..g.structure_len() as Ix {
        if g.is_live(n) && g.kind(n) == NodeKind::Module {
            local[n as usize] = nodes.len() as u32;
            nodes.push(n);
        }
    }
    let module_of: Vec<u32> = files
        .nodes
        .iter()
        .map(|&f| g.parent(f).map_or(NONE, |p| local[p as usize]))
        .collect();
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    for (i, &m) in module_of.iter().enumerate() {
        if m == NONE {
            continue;
        }
        for &t in files.row(i as u32) {
            let mt = module_of[t as usize];
            if mt != NONE && mt != m {
                pairs.push((m, mt));
            }
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    let mut at = 0;
    Dense::build(nodes, |m, row| {
        while at < pairs.len() && pairs[at].0 as usize == m {
            row.push(pairs[at].1);
            at += 1;
        }
    })
}

fn cycles_of(g: &Graph, d: &Dense, scc: &DenseScc) -> Vec<Cycle> {
    let mut prev = vec![NONE; d.len()];
    let mut queue = Vec::new();
    let mut out: Vec<(Vec<u8>, Cycle)> = Vec::new();
    for c in 0..scc.count() as u32 {
        let members = scc.members(c);
        if members.len() < 2 {
            continue;
        }
        let walk = shortest_loop(d, scc, members[0], &mut prev, &mut queue);
        let cycle = Cycle {
            members: members.iter().map(|&m| d.nodes[m as usize]).collect(),
            loop_path: walk.iter().map(|&m| d.nodes[m as usize]).collect(),
        };
        let key = cycle
            .members
            .iter()
            .map(|&n| g.path(n))
            .min()
            .unwrap_or_default()
            .to_vec();
        out.push((key, cycle));
    }
    out.sort_by(|(ka, a), (kb, b)| {
        b.size()
            .cmp(&a.size())
            .then_with(|| ka.cmp(kb))
            .then_with(|| a.members.cmp(&b.members))
    });
    out.into_iter().map(|(_, c)| c).collect()
}

/// A shortest closed walk from `s` back to `s` inside its component, by
/// breadth-first search; successors are taken in ascending order, so the
/// walk is fixed. `prev` must be all `NONE` and is left so.
fn shortest_loop(
    d: &Dense,
    scc: &DenseScc,
    s: u32,
    prev: &mut [u32],
    queue: &mut Vec<u32>,
) -> Vec<u32> {
    let comp = scc.comp[s as usize];
    queue.clear();
    queue.push(s);
    prev[s as usize] = s;
    let mut head = 0;
    let mut last = NONE;
    'search: while head < queue.len() {
        let v = queue[head];
        head += 1;
        for &t in d.row(v) {
            if t == s {
                last = v;
                break 'search;
            }
            if scc.comp[t as usize] == comp && prev[t as usize] == NONE {
                prev[t as usize] = v;
                queue.push(t);
            }
        }
    }
    let mut walk = Vec::new();
    // A component of two or more always leads back to `s`.
    if last != NONE {
        let mut v = last;
        while v != s {
            walk.push(v);
            v = prev[v as usize];
        }
    }
    walk.push(s);
    walk.reverse();
    for &v in queue.iter() {
        prev[v as usize] = NONE;
    }
    walk
}

#[cfg(test)]
mod tests {
    use atlas_core::{Confidence::*, EdgeKind::*, NodeKind::*};

    use super::*;
    use crate::query::hand::build;
    use crate::query::scc::components;

    #[test]
    fn a_cycle_of_three_with_a_tail() {
        // Module 0; files 1..=6. 1 -> 2 -> 3 -> 1, a chord 1 -> 3, tail
        // 4 -> 1 and 3 -> 5; 6 -> 6 self edge; 5 -> 4 only Possible.
        let nodes = [
            (Module, None),
            (File, Some(0)),
            (File, Some(0)),
            (File, Some(0)),
            (File, Some(0)),
            (File, Some(0)),
            (File, Some(0)),
        ];
        let edges = [
            (1, 2, Imports, Resolved),
            (2, 3, Calls, Likely),
            (3, 1, UsesType, Exact),
            (1, 3, Imports, Resolved),
            (4, 1, Imports, Resolved),
            (3, 5, Inherits, Resolved),
            (6, 6, Imports, Resolved),
            (5, 4, Imports, Possible),
        ];
        let (g, ix) = build(&nodes, &edges);
        let comps = components(&g, &EdgeFilter::dependencies());
        let cycles = file_cycles(&g, &comps);
        assert_eq!(cycles.len(), 1);
        let mut members = vec![ix[1], ix[2], ix[3]];
        members.sort_unstable();
        assert_eq!(cycles[0].members, members);
        let first = members[0];
        let lp = &cycles[0].loop_path;
        assert_eq!(lp[0], first);
        // Each step is an edge, and the walk closes.
        let dep = |a: Ix, b: Ix| {
            edges
                .iter()
                .any(|&(s, t, _, c)| ix[s] == a && ix[t] == b && c != Possible)
        };
        for w in lp.windows(2) {
            assert!(dep(w[0], w[1]));
        }
        assert!(dep(*lp.last().unwrap(), lp[0]));
        // The shortest closed walk through the first member: 1 -> 3 -> 1
        // when it is file 1 or 3 (two steps), else 2 -> 3 -> 1 -> 2.
        let want = if first == ix[2] { 3 } else { 2 };
        assert_eq!(lp.len(), want);

        let sizes = cycle_size(&g, &comps);
        for l in 1..=6 {
            assert_eq!(sizes[ix[l] as usize], if l <= 3 { 3 } else { 0 });
        }
        // With Possible edges, 5 -> 4 -> 1 joins the cycle.
        let comps = components(&g, &EdgeFilter::dependencies().including_possible());
        let cycles = file_cycles(&g, &comps);
        assert_eq!(cycles.len(), 1);
        assert_eq!(cycles[0].size(), 5);
    }

    #[test]
    fn ranked_by_size_then_path() {
        // Modules 0; files 1..=7: cycles {1,2}, {3,4,5}, {6,7}.
        let mut nodes = vec![(Module, None)];
        nodes.extend([(File, Some(0)); 7]);
        let e = |a, b| (a, b, Imports, Resolved);
        let edges = [
            e(1, 2),
            e(2, 1),
            e(3, 4),
            e(4, 5),
            e(5, 3),
            e(7, 6),
            e(6, 7),
        ];
        let (g, ix) = build(&nodes, &edges);
        let cycles = file_cycles(&g, &components(&g, &EdgeFilter::dependencies()));
        let sets: Vec<Vec<Ix>> = cycles.iter().map(|c| c.members.clone()).collect();
        let sorted = |v: &[usize]| {
            let mut v: Vec<Ix> = v.iter().map(|&l| ix[l]).collect();
            v.sort_unstable();
            v
        };
        // Paths are "n1".."n7": {1,2} has "n1", {6,7} has "n6".
        assert_eq!(
            sets,
            vec![sorted(&[3, 4, 5]), sorted(&[1, 2]), sorted(&[6, 7])]
        );
    }

    #[test]
    fn modules_form_a_cycle_when_files_do_not() {
        // Unit 0; modules 1, 2 (in 0); files 3, 4 in 1; 5, 6 in 2.
        // 3 -> 5, 6 -> 4: no file cycle, but module 1 -> 2 -> 1.
        // 4 -> 3 stays inside module 1. Module 7 (in 0) with file 8 -> 3:
        // not in the cycle. File 9 sits directly in the unit: ignored.
        let nodes = [
            (Unit, None),
            (Module, Some(0)),
            (Module, Some(0)),
            (File, Some(1)),
            (File, Some(1)),
            (File, Some(2)),
            (File, Some(2)),
            (Module, Some(0)),
            (File, Some(7)),
            (File, Some(0)),
        ];
        let e = |a, b| (a, b, Imports, Resolved);
        let edges = [e(3, 5), e(6, 4), e(4, 3), e(8, 3), e(3, 9)];
        let (g, ix) = build(&nodes, &edges);
        let f = EdgeFilter::dependencies();
        assert!(file_cycles(&g, &components(&g, &f)).is_empty());
        let m = module_cycles(&g, &f);
        assert_eq!(m.len(), 1);
        let mut want = vec![ix[1], ix[2]];
        want.sort_unstable();
        assert_eq!(m[0].members, want);
        assert_eq!(m[0].loop_path, want);
    }
}
