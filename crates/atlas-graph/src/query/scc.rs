//! Strongly connected components of the file dependency graph (SDD 6.5,
//! open question Q11).
//!
//! The whole-graph measures (reach, cycles) work on a dense copy of the file
//! graph: live files numbered `0..n` in ascending index order, and for each
//! one the distinct other files it depends on under an [`EdgeFilter`]. Edges
//! that start or end at a node that is not a live file are left out, and so
//! are self edges.
//!
//! The component search is Tarjan's algorithm, iterative (no recursion, so a
//! chain of 1,000,000 files is fine). It starts from nodes in ascending
//! index order and follows each node's dependencies in ascending index
//! order, so the numbering depends only on the graph.

use atlas_core::NodeKind;

use super::EdgeFilter;
use crate::memory::{Graph, Ix, NONE};

/// A graph over dense node numbers `0..len()`, with one row of distinct
/// successors per node, each row ascending. Successor `d` of `s` means `s`
/// depends on `d`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Dense {
    /// The graph index of each dense node, ascending.
    pub nodes: Vec<Ix>,
    pub off: Vec<u32>,
    pub adj: Vec<u32>,
}

impl Dense {
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    #[inline]
    pub fn row(&self, n: u32) -> &[u32] {
        &self.adj[self.off[n as usize] as usize..self.off[n as usize + 1] as usize]
    }

    /// Build from `nodes` (ascending graph indexes) and a function that
    /// pushes the dense successors of a node (any order, repeats allowed).
    pub fn build(nodes: Vec<Ix>, mut succ: impl FnMut(usize, &mut Vec<u32>)) -> Dense {
        let mut off = Vec::with_capacity(nodes.len() + 1);
        let mut adj = Vec::new();
        let mut row = Vec::new();
        off.push(0);
        for n in 0..nodes.len() {
            row.clear();
            succ(n, &mut row);
            row.sort_unstable();
            row.dedup();
            adj.extend(row.iter().copied().filter(|&d| d as usize != n));
            off.push(adj.len() as u32);
        }
        adj.shrink_to_fit();
        Dense { nodes, off, adj }
    }

    /// The live files of `g` and their dependencies under `filter`. `local`
    /// is filled with the dense number of each structure index (`NONE` for
    /// anything that is not a live file).
    pub fn files(g: &Graph, filter: &EdgeFilter, local: &mut Vec<u32>) -> Dense {
        local.clear();
        local.resize(g.structure_len(), NONE);
        let mut nodes = Vec::new();
        for n in 0..g.structure_len() as Ix {
            if g.is_live(n) && g.kind(n) == NodeKind::File {
                local[n as usize] = nodes.len() as u32;
                nodes.push(n);
            }
        }
        let rows = nodes.clone();
        let local = &*local;
        Dense::build(nodes, |i, row| {
            let f = rows[i];
            for e in g.out.row(f) {
                if !filter.accepts(g.out.kind[e], g.out.confidence[e]) {
                    continue;
                }
                let m = g.out.target[e];
                if let Some(&d) = local.get(m as usize)
                    && d != NONE
                {
                    row.push(d);
                }
            }
        })
    }
}

/// Strongly connected components over [`Dense`] node numbers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DenseScc {
    /// Component of each dense node.
    pub comp: Vec<u32>,
    /// Members of component `c` are `members[offsets[c]..offsets[c + 1]]`,
    /// ascending.
    pub offsets: Vec<u32>,
    pub members: Vec<u32>,
}

impl DenseScc {
    pub fn count(&self) -> usize {
        self.offsets.len() - 1
    }

    #[inline]
    pub fn members(&self, c: u32) -> &[u32] {
        &self.members[self.offsets[c as usize] as usize..self.offsets[c as usize + 1] as usize]
    }
}

/// Tarjan's algorithm without recursion. Components come out in reverse
/// topological order: when `s` depends on `d` in another component,
/// `comp[d] < comp[s]`.
pub(crate) fn tarjan(d: &Dense) -> DenseScc {
    let n = d.len();
    const UNSEEN: u32 = u32::MAX;
    let mut index = vec![UNSEEN; n];
    let mut low = vec![0u32; n];
    let mut comp = vec![UNSEEN; n];
    let mut stack: Vec<u32> = Vec::new();
    // (node, next edge position in its row)
    let mut calls: Vec<(u32, u32)> = Vec::new();
    let mut offsets = vec![0u32];
    let mut members = Vec::with_capacity(n);
    let mut next = 0u32;
    for root in 0..n as u32 {
        if index[root as usize] != UNSEEN {
            continue;
        }
        index[root as usize] = next;
        low[root as usize] = next;
        next += 1;
        stack.push(root);
        calls.push((root, d.off[root as usize]));
        while let Some(&mut (v, ref mut pos)) = calls.last_mut() {
            let end = d.off[v as usize + 1];
            if *pos < end {
                let w = d.adj[*pos as usize];
                *pos += 1;
                if index[w as usize] == UNSEEN {
                    index[w as usize] = next;
                    low[w as usize] = next;
                    next += 1;
                    stack.push(w);
                    calls.push((w, d.off[w as usize]));
                } else if comp[w as usize] == UNSEEN {
                    // On the stack: part of the current search path's
                    // components.
                    low[v as usize] = low[v as usize].min(index[w as usize]);
                }
                continue;
            }
            calls.pop();
            if let Some(&(u, _)) = calls.last() {
                low[u as usize] = low[u as usize].min(low[v as usize]);
            }
            if low[v as usize] == index[v as usize] {
                let c = (offsets.len() - 1) as u32;
                let start = members.len();
                loop {
                    let w = stack.pop().expect("v is on the stack");
                    comp[w as usize] = c;
                    members.push(w);
                    if w == v {
                        break;
                    }
                }
                members[start..].sort_unstable();
                offsets.push(members.len() as u32);
            }
        }
    }
    DenseScc {
        comp,
        offsets,
        members,
    }
}

/// The strongly connected components of the live files of a graph under an
/// edge filter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Components {
    pub(crate) dense: Dense,
    pub(crate) scc: DenseScc,
    /// Dense number of each structure index, `NONE` if not a live file.
    pub(crate) local: Vec<u32>,
}

impl Components {
    /// The number of components (one per file outside any cycle).
    pub fn len(&self) -> usize {
        self.scc.count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The component of a structure index, or `None` if it is not a live
    /// file. Components are numbered in reverse topological order: when
    /// file `a` depends on file `b` in another component,
    /// `component(b) < component(a)`.
    pub fn component(&self, n: Ix) -> Option<u32> {
        match self.local.get(n as usize) {
            Some(&l) if l != NONE => Some(self.scc.comp[l as usize]),
            _ => None,
        }
    }

    /// The files of component `c`, by ascending index.
    pub fn members(&self, c: u32) -> impl ExactSizeIterator<Item = Ix> + '_ {
        self.scc
            .members(c)
            .iter()
            .map(|&l| self.dense.nodes[l as usize])
    }

    /// How many files component `c` holds.
    pub fn size(&self, c: u32) -> usize {
        self.scc.members(c).len()
    }

    /// The live files, by ascending index.
    pub fn files(&self) -> &[Ix] {
        &self.dense.nodes
    }

    /// Distinct dependency edges between two different files.
    pub fn edge_count(&self) -> usize {
        self.dense.adj.len()
    }

    /// Heap bytes held.
    pub fn heap_bytes(&self) -> usize {
        4 * (self.dense.nodes.capacity()
            + self.dense.off.capacity()
            + self.dense.adj.capacity()
            + self.scc.comp.capacity()
            + self.scc.offsets.capacity()
            + self.scc.members.capacity()
            + self.local.capacity())
    }
}

/// The strongly connected components of the live files of `g`, following
/// edges `filter` accepts (for the SDD measures, [`EdgeFilter::dependencies`]).
pub fn components(g: &Graph, filter: &EdgeFilter) -> Components {
    let mut local = Vec::new();
    let dense = Dense::files(g, filter, &mut local);
    let scc = tarjan(&dense);
    Components { dense, scc, local }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dense(n: usize, edges: &[(u32, u32)]) -> Dense {
        Dense::build((0..n as Ix).collect(), |i, row| {
            row.extend(edges.iter().filter(|e| e.0 as usize == i).map(|e| e.1))
        })
    }

    fn groups(s: &DenseScc) -> Vec<Vec<u32>> {
        (0..s.count() as u32)
            .map(|c| s.members(c).to_vec())
            .collect()
    }

    #[test]
    fn components_in_reverse_topological_order() {
        // 0 -> 1 -> 2 -> 0 (cycle), 2 -> 3, 3 -> 4 -> 3 (cycle), 5 alone,
        // 6 -> 6 (self edge, dropped).
        let d = dense(7, &[(0, 1), (1, 2), (2, 0), (2, 3), (3, 4), (4, 3), (6, 6)]);
        let s = tarjan(&d);
        assert_eq!(
            groups(&s),
            vec![vec![3, 4], vec![0, 1, 2], vec![5], vec![6]]
        );
        for v in 0..7u32 {
            for &w in d.row(v) {
                assert!(s.comp[w as usize] <= s.comp[v as usize]);
            }
        }
    }

    #[test]
    fn a_long_chain_does_not_recurse() {
        let n = 200_000u32;
        let edges: Vec<(u32, u32)> = (0..n - 1).map(|i| (i, i + 1)).chain([(n - 1, 0)]).collect();
        let d = Dense::build((0..n).collect(), |i, row| {
            row.push(edges[i].1);
        });
        let s = tarjan(&d);
        assert_eq!(s.count(), 1);
        assert_eq!(s.members(0).len(), n as usize);
        let chain = Dense::build((0..n).collect(), |i, row| {
            if i + 1 < n as usize {
                row.push(i as u32 + 1);
            }
        });
        let s = tarjan(&chain);
        assert_eq!(s.count(), n as usize);
        assert_eq!(s.comp[n as usize - 1], 0);
    }
}
