//! File-grain edges in memory, patched per source node (story #297).
//!
//! [`Graph::load_edges`] reads every edge projected to file grain
//! ([`Store::for_each_file_edge`](crate::Store::for_each_file_edge)).
//! After a save, the resolver rewrites the edges owned by a few files; the
//! caller then reads each changed source's new file-grain list
//! ([`Store::file_edges_from`](crate::Store::file_edges_from)) and hands
//! them to [`Graph::apply_edges`], which rewrites just those rows instead of
//! reloading every edge.

use std::collections::HashSet;

use atlas_core::{AtlasError, Confidence, EdgeKind, NodeId, Result};

use super::csr::Entry;
use super::nodes::{Ix, SYMBOL_BIT};
use super::{Graph, key};
use crate::write::EdgeRow;

/// One file-grain edge out of a known source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileEdge {
    pub dst: NodeId,
    pub kind: EdgeKind,
    pub confidence: Confidence,
    pub count: u32,
}

impl From<EdgeRow> for FileEdge {
    fn from(e: EdgeRow) -> FileEdge {
        FileEdge {
            dst: e.dst,
            kind: e.kind,
            confidence: e.confidence,
            count: e.count,
        }
    }
}

/// New outgoing edges for a few source nodes.
///
/// Each entry is the *complete* new outgoing file-grain list of one source
/// (usually a file): edges of that source that are not listed are gone. An
/// empty list removes every outgoing edge of the source.
///
/// Only the listed sources change. When a save removes or renames a symbol,
/// edges into it from other files change too (they now end nowhere, or the
/// resolver points them elsewhere): the caller lists those files as well
/// (the store's `edge_dst` index finds them).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EdgeDelta {
    pub files: Vec<(NodeId, Vec<FileEdge>)>,
}

fn invalid(msg: String) -> AtlasError {
    AtlasError::Invalid(msg)
}

impl Graph {
    /// Replace the outgoing edges of each source in `delta`, and the
    /// matching entries of the incoming rows, so `out` and `inc` are what
    /// [`Graph::load_edges`] would build from a store holding the new
    /// edges. Checked first: on an error nothing has changed.
    ///
    /// An edge whose destination is not a live structure node is left out,
    /// as [`Graph::load_edges`] leaves it out. Refused: a source that is not
    /// a live structure node, a source given twice, a (destination, kind)
    /// given twice in one list, and an edge from a node to itself (the load
    /// leaves those out). [`Graph::dropped_edges`] is not changed: it
    /// counts what the last full load dropped.
    ///
    /// Cost: in place ([`Csr`](super::Csr) `replace_rows`): the entries
    /// between touched rows shift by the size change before them, so up to
    /// both CSRs' columns move when a row grows or shrinks, none when every
    /// touched row keeps its length; plus sorting each touched row, which
    /// is long for a hub's incoming row.
    pub fn apply_edges(&mut self, delta: &EdgeDelta) -> Result<()> {
        // Validate and turn ids into indexes.
        let mut srcs: Vec<(Ix, Vec<Entry>)> = Vec::with_capacity(delta.files.len());
        for (src, list) in &delta.files {
            let s = self
                .structure_ix(*src)
                .ok_or_else(|| invalid(format!("edges from unknown node {:016x}", src.0)))?;
            let mut row = Vec::with_capacity(list.len());
            for e in list {
                let Some(d) = self.structure_ix(e.dst) else {
                    continue;
                };
                if d == s {
                    return Err(invalid(format!("edge from {:016x} to itself", src.0)));
                }
                row.push((d, e.kind, e.confidence, e.count));
            }
            row.sort_unstable_by_key(|&(d, k, _, _)| (key(self.s.ids[d as usize]), k));
            if row.windows(2).any(|w| (w[0].0, w[0].1) == (w[1].0, w[1].1)) {
                return Err(invalid(format!(
                    "an edge from {:016x} is given twice",
                    src.0
                )));
            }
            srcs.push((s, row));
        }
        srcs.sort_unstable_by_key(|(s, _)| *s);
        if srcs.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(invalid("a source is given twice".into()));
        }
        if srcs.is_empty() {
            return Ok(());
        }
        debug_assert!(srcs.iter().all(|(s, _)| s & SYMBOL_BIT == 0));

        // Rows follow the slot count.
        let n = self.s.len();
        for csr in [&mut self.out, &mut self.inc] {
            if csr.offsets.len() < n + 1 {
                let last = csr.offsets.last().copied().unwrap_or(0);
                csr.offsets.resize(n + 1, last);
            }
        }

        // Incoming rows touched: the old and the new targets of each source.
        let changed: Vec<Ix> = srcs.iter().map(|(s, _)| *s).collect();
        let mut added: Vec<(Ix, Entry)> = Vec::new();
        let mut touched: HashSet<Ix> = HashSet::new();
        for (s, row) in &srcs {
            for i in self.out.row(*s) {
                touched.insert(self.out.target[i]);
            }
            for &(d, k, c, cnt) in row {
                touched.insert(d);
                added.push((d, (*s, k, c, cnt)));
            }
        }
        added.sort_unstable_by_key(|(d, _)| *d);
        let mut touched: Vec<Ix> = touched.into_iter().collect();
        touched.sort_unstable();
        let mut inc_rows: Vec<(Ix, Vec<Entry>)> = Vec::with_capacity(touched.len());
        for d in touched {
            let mut row: Vec<Entry> = self
                .inc
                .row(d)
                .filter(|&i| changed.binary_search(&self.inc.target[i]).is_err())
                .map(|i| {
                    (
                        self.inc.target[i],
                        self.inc.kind[i],
                        self.inc.confidence[i],
                        self.inc.count[i],
                    )
                })
                .collect();
            let a = added.partition_point(|(x, _)| *x < d);
            let b = added.partition_point(|(x, _)| *x <= d);
            row.extend(added[a..b].iter().map(|(_, e)| *e));
            row.sort_unstable_by_key(|&(s, k, _, _)| (key(self.s.ids[s as usize]), k));
            inc_rows.push((d, row));
        }

        self.out.replace_rows(&srcs);
        self.inc.replace_rows(&inc_rows);
        Ok(())
    }
}
