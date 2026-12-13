//! The in-memory graph (SDD 18.4): nodes as parallel arrays, containment as
//! child ranges, edges as compressed sparse rows in both directions, metrics
//! as dense columns, symbols loaded per container on demand.
//!
//! No clock, thread or file access in here: it runs in the browser too.
//!
//! **Order.** Structure nodes (every kind but symbol) are numbered
//! `0..structure_len()` in the store's id order, which is the *signed*
//! order of the `i64` the id is stored as (see the crate docs). Child lists,
//! CSR rows (by target id) and lookups use the same order. A structure index
//! is stable for the life of the `Graph`; [`Graph::apply`] reuses the lowest
//! free slot, so a removed index may come back as a different node.
//!
//! **Symbols.** Symbol nodes have their own columns, grouped per file in the
//! order they were loaded. A symbol index has [`SYMBOL_BIT`] set and is only
//! valid until the next symbol load, unload or replacement. Children lists
//! cover structure nodes; [`Graph::symbols_of`] lists a file's symbols.
//!
//! **Edges.** The CSR covers structure nodes, at file grain: a stored edge
//! with a symbol end counts for the file that owns the symbol, and edges
//! between the same two nodes and of one kind are merged (count summed,
//! highest confidence). Edges inside one file are left out. An edge with an
//! end in no known file is counted in [`Graph::dropped_edges`] and left
//! out. Symbol-grain questions go to the store (`Store::edges_from`,
//! `Store::edges_to`). [`Graph::apply_edges`] patches the rows of a few
//! sources in place.
//!
//! **Metrics.** Dense columns over structure indexes, `NaN` for absent. `f32`
//! except `Bytes` and `FirstCommitTime` (Unix seconds do not fit an `f32`),
//! which are `f64`. Metrics of symbol nodes are not loaded.

mod apply;
pub mod csr;
mod edges;
mod load;
pub mod nodes;

use atlas_core::{Lang, MetricKey, NodeFlags, NodeId, NodeKind, Subkind};

pub use apply::GraphChange;
pub use csr::Csr;
pub use edges::{EdgeDelta, FileEdge};
pub use nodes::{Cols, Ix, NONE, SYMBOL_BIT};

/// How much to load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// Everything except symbols.
    Structure,
    /// Structure, then the symbols of every file.
    Everything,
}

/// A metric column over structure indexes.
#[derive(Clone, Debug)]
pub enum MetricColumn {
    F32(Vec<f32>),
    F64(Vec<f64>),
}

impl PartialEq for MetricColumn {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::F32(a), Self::F32(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
            }
            (Self::F64(a), Self::F64(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
            }
            _ => false,
        }
    }
}

impl MetricColumn {
    pub(crate) fn new(key: MetricKey, len: usize) -> MetricColumn {
        if matches!(
            key,
            MetricKey::FirstCommitTime | MetricKey::LastCommitTime | MetricKey::Bytes
        ) {
            MetricColumn::F64(vec![f64::NAN; len])
        } else {
            MetricColumn::F32(vec![f32::NAN; len])
        }
    }

    pub fn get(&self, i: usize) -> Option<f64> {
        let v = match self {
            Self::F32(c) => f64::from(*c.get(i)?),
            Self::F64(c) => *c.get(i)?,
        };
        (!v.is_nan()).then_some(v)
    }

    pub(crate) fn set(&mut self, i: usize, v: Option<f64>) {
        let v = v.filter(|v| !v.is_nan()).unwrap_or(f64::NAN);
        match self {
            Self::F32(c) => c[i] = v as f32,
            Self::F64(c) => c[i] = v,
        }
    }

    pub(crate) fn resize(&mut self, len: usize) {
        match self {
            Self::F32(c) => c.resize(len, f32::NAN),
            Self::F64(c) => c.resize(len, f64::NAN),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::F32(c) => c.len(),
            Self::F64(c) => c.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn heap_bytes(&self) -> usize {
        match self {
            Self::F32(c) => c.len() * 4,
            Self::F64(c) => c.len() * 8,
        }
    }
}

/// The symbols of one file, in `Graph::sym`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Group {
    pub file: Ix,
    /// The container whose load brought this file in.
    pub unit: Ix,
    pub start: u32,
    pub len: u32,
}

/// The graph. See the module docs for order and index rules.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub(crate) s: Cols,
    /// One bit per structure slot: removed.
    pub(crate) dead: Vec<u64>,
    /// Removed slots, ascending.
    pub(crate) free: Vec<Ix>,
    pub(crate) child_start: Vec<u32>,
    pub(crate) children: Vec<Ix>,
    /// Live structure nodes by id, sorted by the signed id.
    pub(crate) by_id: Vec<(NodeId, Ix)>,
    pub(crate) sym: Cols,
    /// Sorted by file index.
    pub(crate) groups: Vec<Group>,
    pub(crate) sym_by_id: Vec<(NodeId, u32)>,
    pub out: Csr,
    pub inc: Csr,
    pub(crate) dropped_edges: u64,
    pub(crate) metrics: Vec<(MetricKey, MetricColumn)>,
}

fn key(id: NodeId) -> i64 {
    id.as_i64()
}

impl Graph {
    /// Structure slots, removed ones included.
    pub fn structure_len(&self) -> usize {
        self.s.len()
    }

    /// Live structure nodes.
    pub fn live_count(&self) -> usize {
        self.by_id.len()
    }

    pub fn symbol_count(&self) -> usize {
        self.sym.len()
    }

    /// The structure columns, for bulk reads. Removed slots are still there;
    /// check [`Graph::is_live`].
    pub fn structure(&self) -> &Cols {
        &self.s
    }

    pub fn is_live(&self, n: Ix) -> bool {
        if n & SYMBOL_BIT != 0 {
            return ((n & !SYMBOL_BIT) as usize) < self.sym.len();
        }
        (n as usize) < self.s.len()
            && self
                .dead
                .get(n as usize / 64)
                .is_none_or(|w| w >> (n % 64) & 1 == 0)
    }

    pub(crate) fn set_dead(&mut self, n: Ix, dead: bool) {
        let w = n as usize / 64;
        if self.dead.len() <= w {
            self.dead.resize(w + 1, 0);
        }
        if dead {
            self.dead[w] |= 1 << (n % 64);
        } else {
            self.dead[w] &= !(1 << (n % 64));
        }
    }

    pub fn dropped_edges(&self) -> u64 {
        self.dropped_edges
    }

    fn at(&self, n: Ix) -> (&Cols, usize) {
        if n & SYMBOL_BIT != 0 {
            (&self.sym, (n & !SYMBOL_BIT) as usize)
        } else {
            (&self.s, n as usize)
        }
    }

    /// The index of a structure node.
    pub(crate) fn structure_ix(&self, id: NodeId) -> Option<Ix> {
        self.by_id
            .binary_search_by_key(&key(id), |(i, _)| key(*i))
            .ok()
            .map(|p| self.by_id[p].1)
    }

    /// The index of a node, structure or loaded symbol.
    pub fn ix(&self, id: NodeId) -> Option<Ix> {
        self.structure_ix(id).or_else(|| {
            self.sym_by_id
                .binary_search_by_key(&key(id), |(i, _)| key(*i))
                .ok()
                .map(|p| self.sym_by_id[p].1 | SYMBOL_BIT)
        })
    }

    pub fn id(&self, n: Ix) -> NodeId {
        let (c, i) = self.at(n);
        c.ids[i]
    }

    /// The parent, or `None` for a root.
    pub fn parent(&self, n: Ix) -> Option<Ix> {
        let (c, i) = self.at(n);
        Some(c.parent[i]).filter(|p| *p != NONE)
    }

    pub fn kind(&self, n: Ix) -> NodeKind {
        let (c, i) = self.at(n);
        c.kind[i]
    }

    pub fn subkind(&self, n: Ix) -> Subkind {
        let (c, i) = self.at(n);
        c.subkind[i]
    }

    pub fn lang(&self, n: Ix) -> Lang {
        let (c, i) = self.at(n);
        c.lang[i]
    }

    pub fn flags(&self, n: Ix) -> NodeFlags {
        let (c, i) = self.at(n);
        c.flags[i]
    }

    /// The owning file of a symbol (and whatever the store holds for other
    /// nodes).
    pub fn file(&self, n: Ix) -> Option<Ix> {
        let (c, i) = self.at(n);
        Some(c.file[i]).filter(|p| *p != NONE)
    }

    pub fn start_line(&self, n: Ix) -> u32 {
        let (c, i) = self.at(n);
        c.start_line[i]
    }

    pub fn end_line(&self, n: Ix) -> u32 {
        let (c, i) = self.at(n);
        c.end_line[i]
    }

    pub fn name(&self, n: Ix) -> &str {
        let (c, i) = self.at(n);
        c.name(i)
    }

    pub fn path(&self, n: Ix) -> &[u8] {
        let (c, i) = self.at(n);
        c.path(i)
    }

    /// Children of a structure node, in id order. Empty for a symbol.
    pub fn children(&self, n: Ix) -> &[Ix] {
        match (
            self.child_start.get(n as usize),
            self.child_start.get(n as usize + 1),
        ) {
            (Some(&a), Some(&b)) if n & SYMBOL_BIT == 0 => &self.children[a as usize..b as usize],
            _ => &[],
        }
    }

    /// Live structure nodes without a parent, in id order.
    pub fn roots(&self) -> impl Iterator<Item = Ix> + '_ {
        self.by_id
            .iter()
            .map(|&(_, i)| i)
            .filter(|&i| self.s.parent[i as usize] == NONE)
    }

    /// Every live structure node, in id order.
    pub fn nodes(&self) -> impl Iterator<Item = Ix> + '_ {
        self.by_id.iter().map(|&(_, i)| i)
    }

    /// The loaded symbols of `file`, or `None` if they are not loaded.
    pub fn symbols_of(&self, file: Ix) -> Option<impl ExactSizeIterator<Item = Ix> + use<>> {
        let p = self.groups.binary_search_by_key(&file, |g| g.file).ok()?;
        let g = self.groups[p];
        Some((g.start..g.start + g.len).map(|i| i | SYMBOL_BIT))
    }

    /// Whether symbols of `file` are in memory.
    pub fn symbols_loaded(&self, file: Ix) -> bool {
        self.groups.binary_search_by_key(&file, |g| g.file).is_ok()
    }

    /// The value of `key` for structure node `n`.
    pub fn metric(&self, key: MetricKey, n: Ix) -> Option<f64> {
        if n & SYMBOL_BIT != 0 {
            return None;
        }
        self.metric_column(key)?.get(n as usize)
    }

    pub fn metric_column(&self, key: MetricKey) -> Option<&MetricColumn> {
        self.metrics
            .binary_search_by_key(&key, |(k, _)| *k)
            .ok()
            .map(|p| &self.metrics[p].1)
    }

    /// Bytes in use by the graph's arrays and arenas (lengths, not spare
    /// capacity), so a load followed by an unload returns to the same number.
    pub fn heap_bytes(&self) -> usize {
        self.s.heap_bytes()
            + self.dead.len() * 8
            + self.free.len() * 4
            + self.child_start.len() * 4
            + self.children.len() * 4
            + self.by_id.len() * std::mem::size_of::<(NodeId, Ix)>()
            + self.sym.heap_bytes()
            + self.groups.len() * std::mem::size_of::<Group>()
            + self.sym_by_id.len() * std::mem::size_of::<(NodeId, u32)>()
            + self.out.heap_bytes()
            + self.inc.heap_bytes()
            + self
                .metrics
                .iter()
                .map(|(_, c)| c.heap_bytes())
                .sum::<usize>()
    }

    /// Rebuild child lists from parents, in id order.
    pub(crate) fn rebuild_children(&mut self) {
        let n = self.s.len();
        let mut start = vec![0u32; n + 1];
        for &(_, ix) in &self.by_id {
            let p = self.s.parent[ix as usize];
            if p != NONE {
                start[p as usize + 1] += 1;
            }
        }
        for i in 0..n {
            start[i + 1] += start[i];
        }
        let mut cursor = start.clone();
        let mut children = vec![0; start[n] as usize];
        for &(_, ix) in &self.by_id {
            let p = self.s.parent[ix as usize];
            if p != NONE {
                let c = &mut cursor[p as usize];
                children[*c as usize] = ix;
                *c += 1;
            }
        }
        self.child_start = start;
        self.children = children;
    }

    pub(crate) fn rebuild_sym_by_id(&mut self) {
        let mut v: Vec<(NodeId, u32)> = self
            .sym
            .ids
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, i as u32))
            .collect();
        v.sort_unstable_by_key(|(id, _)| key(*id));
        self.sym_by_id = v;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_bytes_get_f64_columns() {
        for k in MetricKey::ALL {
            let wide = matches!(MetricColumn::new(k, 1), MetricColumn::F64(_));
            let want = matches!(
                k,
                MetricKey::FirstCommitTime | MetricKey::LastCommitTime | MetricKey::Bytes
            );
            assert_eq!(wide, want, "{k:?}");
        }
        // Unix seconds survive the column unchanged.
        let mut c = MetricColumn::new(MetricKey::LastCommitTime, 1);
        c.set(0, Some(1_765_000_001.0));
        assert_eq!(c.get(0), Some(1_765_000_001.0));
    }
}
