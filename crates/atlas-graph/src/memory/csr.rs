//! Compressed sparse rows.

use atlas_core::{Confidence, EdgeKind, NodeId};

use super::nodes::Ix;

/// One edge as read from the store, endpoints already indexes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeIx {
    pub src: Ix,
    pub dst: Ix,
    pub kind: EdgeKind,
    pub confidence: Confidence,
    pub count: u32,
}

/// Edges of node `n` are `target[offsets[n]..offsets[n+1]]` and the parallel
/// columns, ordered by (target id, kind).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Csr {
    pub offsets: Vec<u32>,
    pub target: Vec<Ix>,
    pub kind: Vec<EdgeKind>,
    pub confidence: Vec<Confidence>,
    pub count: Vec<u32>,
}

impl Csr {
    /// The edges of `n` as a range into the columns.
    pub fn row(&self, n: Ix) -> std::ops::Range<usize> {
        match (
            self.offsets.get(n as usize),
            self.offsets.get(n as usize + 1),
        ) {
            (Some(&a), Some(&b)) => a as usize..b as usize,
            _ => 0..0,
        }
    }

    pub fn len(&self) -> usize {
        self.target.len()
    }

    pub fn is_empty(&self) -> bool {
        self.target.is_empty()
    }

    /// Rows for `nodes` nodes, no edges.
    pub fn empty(nodes: usize) -> Csr {
        Csr {
            offsets: vec![0; nodes + 1],
            ..Csr::default()
        }
    }

    /// Build the forward (`by_src`) or backward CSR over `nodes` rows.
    /// `id_of` gives the id used to order a row's targets.
    pub fn build(
        nodes: usize,
        edges: &[EdgeIx],
        by_src: bool,
        id_of: impl Fn(Ix) -> NodeId,
    ) -> Csr {
        let row_of = |e: &EdgeIx| if by_src { e.src } else { e.dst };
        let other = |e: &EdgeIx| if by_src { e.dst } else { e.src };
        let mut offsets = vec![0u32; nodes + 1];
        for e in edges {
            offsets[row_of(e) as usize + 1] += 1;
        }
        for i in 0..nodes {
            offsets[i + 1] += offsets[i];
        }
        let m = edges.len();
        let mut cursor = offsets.clone();
        let mut order = vec![0u32; m];
        for (i, e) in edges.iter().enumerate() {
            let c = &mut cursor[row_of(e) as usize];
            order[*c as usize] = i as u32;
            *c += 1;
        }
        for r in 0..nodes {
            let (a, b) = (offsets[r] as usize, offsets[r + 1] as usize);
            if b - a > 1 {
                order[a..b].sort_unstable_by_key(|&i| {
                    let e = &edges[i as usize];
                    (id_of(other(e)).as_i64(), e.kind)
                });
            }
        }
        let mut csr = Csr {
            offsets,
            target: Vec::with_capacity(m),
            kind: Vec::with_capacity(m),
            confidence: Vec::with_capacity(m),
            count: Vec::with_capacity(m),
        };
        for &i in &order {
            let e = &edges[i as usize];
            csr.target.push(other(e));
            csr.kind.push(e.kind);
            csr.confidence.push(e.confidence);
            csr.count.push(e.count);
        }
        csr
    }

    /// Drop every edge that touches a node for which `dead` is true, and
    /// make sure there are `nodes` rows.
    pub fn retain_live(&mut self, nodes: usize, dead: impl Fn(Ix) -> bool) {
        let mut out = Csr {
            offsets: Vec::with_capacity(nodes + 1),
            ..Csr::default()
        };
        out.offsets.push(0);
        for n in 0..nodes {
            if !dead(n as Ix) {
                for i in self.row(n as Ix) {
                    if !dead(self.target[i]) {
                        out.target.push(self.target[i]);
                        out.kind.push(self.kind[i]);
                        out.confidence.push(self.confidence[i]);
                        out.count.push(self.count[i]);
                    }
                }
            }
            out.offsets.push(out.target.len() as u32);
        }
        *self = out;
    }

    pub fn heap_bytes(&self) -> usize {
        self.offsets.len() * 4
            + self.target.len() * 4
            + self.kind.len()
            + self.confidence.len()
            + self.count.len() * 4
    }
}
