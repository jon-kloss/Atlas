//! Graph queries over the in-memory [`Graph`](crate::Graph) and symbol
//! evidence in the store (SDD 6.5, 7.3, 18.4).
//!
//! No clock or threads in here: it runs in the browser too.
//! Timing lives in `atlas-bench`.
//!
//! Whole-graph measures (components, reach and landmarks, fan-in and
//! fan-out, hubs, cycles) work on a dense copy of the file graph made per
//! call ([`scc`]); they return plain vectors indexed by structure index.
//!
//! [`flow`] reads symbol Calls from the store. Array walks use edges
//! between structure nodes and ignore a start index that is a symbol,
//! removed or out of range (open question Q17).

pub mod blast;
pub mod cycles;
pub mod fan;
pub mod flow;
pub mod overview;
pub mod path;
pub mod reach;
pub mod scc;
pub mod unused;

use atlas_core::{Confidence, EdgeKind, NodeFlags, NodeKind};

use crate::memory::{Graph, Ix, SYMBOL_BIT};

/// Which edges a query follows.
#[derive(Clone, Copy, Debug)]
pub struct EdgeFilter {
    /// Edges below this confidence are skipped (`Possible` < `Likely` <
    /// `Resolved` < `Exact`).
    pub min_confidence: Confidence,
    /// Edges of kinds this returns false for are skipped.
    pub kinds: fn(EdgeKind) -> bool,
}

impl EdgeFilter {
    /// The four dependency kinds (SDD 6.1) at `Likely` or better: Possible
    /// edges are off by default (SDD 6.2).
    pub fn dependencies() -> EdgeFilter {
        EdgeFilter {
            min_confidence: Confidence::Likely,
            kinds: EdgeKind::is_dependency,
        }
    }

    /// The same, with Possible edges as well (the toggle of SDD 6.2).
    pub fn including_possible(mut self) -> EdgeFilter {
        self.min_confidence = Confidence::Possible;
        self
    }

    #[inline]
    /// Whether an edge of this kind and confidence is followed.
    pub fn accepts(&self, kind: EdgeKind, confidence: Confidence) -> bool {
        confidence >= self.min_confidence && (self.kinds)(kind)
    }
}

/// Reusable working memory, so repeated queries allocate nothing once it has
/// grown to the graph's size. One `Scratch` serves one query at a time; it
/// may be used with different graphs.
#[derive(Debug, Default)]
pub struct Scratch {
    /// `seen[n] == epoch` means node `n` was reached in this query.
    pub(crate) seen: Vec<u32>,
    /// `good[n] == epoch`: `n` lies on a shortest path (path queries).
    pub(crate) good: Vec<u32>,
    /// Layer a node was reached at, valid where `seen` is current.
    pub(crate) dist: Vec<u32>,
    epoch: u32,
    pub(crate) frontier: Vec<Ix>,
    pub(crate) next: Vec<Ix>,
    pub(crate) starts: Vec<Ix>,
    pub(crate) stack: Vec<Ix>,
}

impl Scratch {
    pub fn new() -> Scratch {
        Scratch::default()
    }

    /// Start a query over `g`: size the arrays and open a new epoch.
    pub(crate) fn begin(&mut self, g: &Graph) {
        let n = g.structure_len();
        if self.seen.len() < n {
            self.seen.resize(n, 0);
            self.good.resize(n, 0);
            self.dist.resize(n, 0);
        }
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.seen.fill(0);
            self.good.fill(0);
            self.epoch = 1;
        }
        self.frontier.clear();
        self.next.clear();
        self.starts.clear();
        self.stack.clear();
    }

    /// Mark `n` reached; false if it already was.
    #[inline]
    pub(crate) fn visit(&mut self, n: Ix) -> bool {
        let s = &mut self.seen[n as usize];
        if *s == self.epoch {
            false
        } else {
            *s = self.epoch;
            true
        }
    }

    #[inline]
    pub(crate) fn is_seen(&self, n: Ix) -> bool {
        self.seen[n as usize] == self.epoch
    }

    #[inline]
    pub(crate) fn mark_good(&mut self, n: Ix) -> bool {
        let s = &mut self.good[n as usize];
        if *s == self.epoch {
            false
        } else {
            *s = self.epoch;
            true
        }
    }

    #[inline]
    pub(crate) fn is_good(&self, n: Ix) -> bool {
        self.good[n as usize] == self.epoch
    }
}

/// A live structure node `g` can walk from.
pub(crate) fn walkable(g: &Graph, n: Ix) -> bool {
    n & SYMBOL_BIT == 0 && g.is_live(n)
}

/// Whether `n` is a test file: its `TEST` flag is set (the indexer sets it
/// for every file of kind test).
#[inline]
pub(crate) fn is_test(g: &Graph, n: Ix) -> bool {
    g.flags(n).contains(NodeFlags::TEST)
}

/// The live files at or under `ix` (the node itself when it is a file), in
/// ascending index order. A symbol, removed or out-of-range `ix` gives none.
pub fn files_under(g: &Graph, ix: Ix) -> Vec<Ix> {
    let mut out = Vec::new();
    let mut stack = Vec::new();
    collect_files(g, ix, &mut stack, &mut out);
    out.sort_unstable();
    out
}

pub(crate) fn collect_files(g: &Graph, ix: Ix, stack: &mut Vec<Ix>, out: &mut Vec<Ix>) {
    if !walkable(g, ix) {
        return;
    }
    stack.push(ix);
    while let Some(n) = stack.pop() {
        if g.kind(n) == NodeKind::File {
            out.push(n);
        }
        stack.extend(g.children(n).iter().copied().filter(|&c| g.is_live(c)));
    }
}

/// The district of a node: its top-level container, the root of its parent
/// chain (the node itself for a root). Units are the roots of a repository,
/// or regions when there are more than 24 units.
pub fn district_of(g: &Graph, mut n: Ix) -> Ix {
    while let Some(p) = g.parent(n) {
        n = p;
    }
    n
}

/// Hand-built graphs for the tests of this module.
#[cfg(test)]
pub(crate) mod hand {
    use atlas_core::{Confidence, EdgeKind, Lang, NodeFlags, NodeId, NodeKind, RepoPath, Subkind};

    use crate::memory::csr::{Csr, EdgeIx};
    use crate::memory::{Graph, Ix, NONE};
    use crate::write::NodeRow;

    /// A graph from `(kind, parent)` per logical node and `(src, dst, kind,
    /// confidence)` per edge, all by logical number. Returns the graph and
    /// the index of each logical node (indexes follow id order, so they are
    /// not the logical numbers).
    pub fn build(
        nodes: &[(NodeKind, Option<usize>)],
        edges: &[(usize, usize, EdgeKind, Confidence)],
    ) -> (Graph, Vec<Ix>) {
        let n = nodes.len();
        let ids: Vec<NodeId> = (0..n as u64)
            .map(|i| NodeId(i.wrapping_add(7).wrapping_mul(0x9e37_79b9_7f4a_7c15)))
            .collect();
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_unstable_by_key(|&l| ids[l].as_i64());
        let mut ix = vec![0; n];
        for (i, &l) in order.iter().enumerate() {
            ix[l] = i as Ix;
        }
        let mut g = Graph::default();
        for &l in &order {
            let (kind, parent) = nodes[l];
            let row = NodeRow {
                id: ids[l],
                parent: parent.map(|p| ids[p]),
                kind,
                subkind: Subkind(0),
                name: format!("n{l}"),
                path: RepoPath::try_from(format!("n{l}").as_str()).unwrap(),
                file: None,
                start_line: 0,
                end_line: 0,
                lang: Lang::Other,
                flags: NodeFlags::EMPTY,
                content_hash: None,
            };
            g.s.push(&row, parent.map_or(NONE, |p| ix[p]), NONE);
        }
        g.by_id =
            g.s.ids
                .iter()
                .enumerate()
                .map(|(i, id)| (*id, i as Ix))
                .collect();
        g.dead = vec![0; n.div_ceil(64)];
        g.rebuild_children();
        let e: Vec<EdgeIx> = edges
            .iter()
            .map(|&(s, d, kind, confidence)| EdgeIx {
                src: ix[s],
                dst: ix[d],
                kind,
                confidence,
                count: 1,
            })
            .collect();
        let ids = &g.s.ids;
        g.out = Csr::build(n, &e, true, |i| ids[i as usize]);
        g.inc = Csr::build(n, &e, false, |i| ids[i as usize]);
        (g, ix)
    }
}
