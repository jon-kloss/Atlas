//! Loading from a `Store`, and loading and unloading symbols.

use std::ops::Range;

use atlas_core::{AtlasError, Confidence, EdgeKind, MetricKey, NodeId, NodeKind, Result};

use super::csr::{Csr, EdgeIx};
use super::nodes::{Ix, NONE, SYMBOL_BIT};
use super::{Graph, Group, Load, MetricColumn, key};
use crate::store::Store;
use crate::write::NodeRow;

fn dangling(what: &str, id: NodeId) -> AtlasError {
    AtlasError::Store(format!("{what} {:016x} is not in the store", id.0))
}

impl Graph {
    /// Load the store. Cost is one pass over `node`, `edge` and `metric`.
    pub fn load(store: &Store, what: Load) -> Result<Graph> {
        let mut g = Graph::default();
        let kinds: Vec<NodeKind> = NodeKind::ALL
            .into_iter()
            .filter(|k| *k != NodeKind::Symbol)
            .collect();
        // Rows arrive in the store's number order: sorted here by id.
        let (mut rows, by_num) = store.nodes_with_numbers(&kinds)?;
        rows.sort_unstable_by_key(|r| key(r.id));
        let mut raw: Vec<(Option<NodeId>, Option<NodeId>)> = Vec::with_capacity(rows.len());
        for row in rows {
            g.s.push(&row, NONE, NONE);
            raw.push((row.parent, row.file));
        }
        debug_assert!(g.s.ids.windows(2).all(|w| key(w[0]) < key(w[1])));
        g.by_id =
            g.s.ids
                .iter()
                .enumerate()
                .map(|(i, id)| (*id, i as Ix))
                .collect();
        for (i, (parent, file)) in raw.into_iter().enumerate() {
            if let Some(p) = parent {
                g.s.parent[i] = g.structure_ix(p).ok_or_else(|| dangling("parent", p))?;
            }
            if let Some(f) = file {
                g.s.file[i] = g.structure_ix(f).ok_or_else(|| dangling("file", f))?;
            }
        }
        g.s.shrink_to_fit();
        g.by_id.shrink_to_fit();
        g.dead = vec![0; g.s.len().div_ceil(64)];
        g.rebuild_children();
        g.load_edges(store)?;
        g.load_metrics(store, &by_num)?;
        if what == Load::Everything {
            let roots: Vec<Ix> = g.roots().collect();
            for r in roots {
                g.load_symbols(store, r)?;
            }
        }
        Ok(g)
    }

    /// Rebuild both CSRs from the store's `edge` table, projected to file
    /// grain ([`Store::for_each_file_edge`]). [`Graph::dropped_edges`]
    /// counts the edges with an end in no known file: a stored edge with a
    /// symbol end that has no file, plus each file-grain edge whose end is
    /// not a live structure node here.
    pub fn load_edges(&mut self, store: &Store) -> Result<()> {
        // Rows come by source: a cursor over `by_id` maps the source. Then
        // they are sorted by destination and a second cursor maps that
        // (millions of random lookups cost more than the sort).
        let by_id = &self.by_id;
        let mut pending: Vec<(Ix, i64, EdgeKind, Confidence, u32)> = Vec::new();
        let mut unknown = 0u64;
        let mut cursor = 0usize;
        let no_file =
            store.for_each_file_edge(|e| match ascending(by_id, key(e.src), &mut cursor) {
                Some(src) => pending.push((src, key(e.dst), e.kind, e.confidence, e.count)),
                None => unknown += 1,
            })?;
        pending.sort_unstable_by_key(|p| p.1);
        let mut edges = Vec::with_capacity(pending.len());
        let mut cursor = 0usize;
        for (src, dst, kind, confidence, count) in pending {
            match ascending(by_id, dst, &mut cursor) {
                Some(dst) => edges.push(EdgeIx {
                    src,
                    dst,
                    kind,
                    confidence,
                    count,
                }),
                None => unknown += 1,
            }
        }
        let n = self.s.len();
        let ids = &self.s.ids;
        self.out = Csr::build(n, &edges, true, |i| ids[i as usize]);
        self.inc = Csr::build(n, &edges, false, |i| ids[i as usize]);
        self.dropped_edges = no_file + unknown;
        Ok(())
    }

    /// `by_num` maps the structure nodes' store numbers to their ids: a
    /// value of any other node (a symbol) is left out, as before. One pass
    /// over `metric`.
    fn load_metrics(
        &mut self,
        store: &Store,
        by_num: &std::collections::HashMap<i64, NodeId>,
    ) -> Result<()> {
        let ix_of: std::collections::HashMap<i64, Ix> = by_num
            .iter()
            .filter_map(|(n, id)| self.structure_ix(*id).map(|ix| (*n, ix)))
            .collect();
        let len = self.s.len();
        let mut cols: Vec<Option<MetricColumn>> = MetricKey::ALL.iter().map(|_| None).collect();
        store.for_each_metric_by_number(|num, key, v| {
            let (Some(ix), Some(k)) = (
                ix_of.get(&num),
                MetricKey::ALL.iter().position(|k| k.value() == key),
            ) else {
                return;
            };
            cols[k]
                .get_or_insert_with(|| MetricColumn::new(MetricKey::ALL[k], len))
                .set(*ix as usize, Some(v));
        })?;
        let mut cols: Vec<(MetricKey, MetricColumn)> = MetricKey::ALL
            .into_iter()
            .zip(cols)
            .filter_map(|(k, c)| c.map(|c| (k, c)))
            .collect();
        cols.sort_by_key(|(k, _)| *k);
        self.metrics = cols;
        Ok(())
    }

    /// Load the symbols of every file at or under `unit` that is not loaded
    /// yet, as one block that [`Graph::unload_symbols`] drops. Loading the
    /// same unit again does nothing.
    pub fn load_symbols(&mut self, store: &Store, unit: Ix) -> Result<()> {
        if unit & SYMBOL_BIT != 0 || !self.is_live(unit) {
            return Err(AtlasError::Invalid(format!("no structure node {unit}")));
        }
        if self.groups.iter().any(|g| g.unit == unit) {
            return Ok(());
        }
        let mut files = Vec::new();
        let mut stack = vec![unit];
        while let Some(n) = stack.pop() {
            if self.s.kind[n as usize] == NodeKind::File {
                files.push(n);
            }
            stack.extend_from_slice(self.children(n));
        }
        files.sort_unstable();
        for f in files {
            if self.symbols_loaded(f) {
                continue;
            }
            let rows = store.symbols_of(self.s.ids[f as usize])?;
            self.add_group(f, unit, rows)?;
        }
        self.rebuild_sym_by_id();
        self.sym.shrink_to_fit();
        Ok(())
    }

    /// Drop the symbols brought in by `load_symbols(unit)`. Structure
    /// indexes do not change; symbol indexes do.
    pub fn unload_symbols(&mut self, unit: Ix) {
        self.remove_groups(|g| g.unit == unit);
    }

    /// Append the symbols of `file` as a group. Rows are checked before
    /// anything changes.
    pub(crate) fn add_group(&mut self, file: Ix, unit: Ix, mut rows: Vec<NodeRow>) -> Result<()> {
        rows.sort_unstable_by_key(|r| key(r.id));
        let start = self.sym.len() as u32;
        let mut resolved = Vec::with_capacity(rows.len());
        for r in &rows {
            if r.kind != NodeKind::Symbol {
                return Err(AtlasError::Invalid(format!(
                    "node {:016x} is not a symbol",
                    r.id.0
                )));
            }
            let parent = match r.parent {
                None => NONE,
                Some(p) => match rows.binary_search_by_key(&key(p), |x| key(x.id)) {
                    Ok(pos) => (start + pos as u32) | SYMBOL_BIT,
                    Err(_) => self.structure_ix(p).ok_or_else(|| dangling("parent", p))?,
                },
            };
            let owner = match r.file {
                None => NONE,
                Some(f) => self.structure_ix(f).ok_or_else(|| dangling("file", f))?,
            };
            resolved.push((parent, owner));
        }
        for (r, (parent, owner)) in rows.iter().zip(resolved) {
            self.sym.push(r, parent, owner);
        }
        let g = Group {
            file,
            unit,
            start,
            len: rows.len() as u32,
        };
        let at = self.groups.partition_point(|x| x.file < file);
        self.groups.insert(at, g);
        Ok(())
    }

    /// Drop every group `pred` selects and compact the symbol columns.
    pub(crate) fn remove_groups(&mut self, pred: impl Fn(&Group) -> bool) {
        let mut gone: Vec<(u32, u32)> = self
            .groups
            .iter()
            .filter(|g| pred(g))
            .map(|g| (g.start, g.len))
            .collect();
        if gone.is_empty() {
            return;
        }
        gone.sort_unstable();
        let total = self.sym.len() as u32;
        let mut keep: Vec<Range<usize>> = Vec::new();
        let mut at = 0u32;
        for &(s, l) in &gone {
            if s > at {
                keep.push(at as usize..s as usize);
            }
            at = s + l;
        }
        if total > at {
            keep.push(at as usize..total as usize);
        }
        // Rows removed before local index `i` (a kept row is never inside a removed range).
        let prefix: Vec<u32> = gone
            .iter()
            .scan(0u32, |acc, (_, l)| {
                *acc += l;
                Some(*acc)
            })
            .collect();
        let fast_shift = |i: u32| -> u32 {
            let k = gone.partition_point(|(s, _)| *s < i);
            if k == 0 { 0 } else { prefix[k - 1] }
        };
        let remap = |p: Ix| {
            if p & SYMBOL_BIT != 0 {
                let l = p & !SYMBOL_BIT;
                (l - fast_shift(l)) | SYMBOL_BIT
            } else {
                p
            }
        };
        self.sym = self.sym.kept(&keep, remap);
        self.groups.retain(|g| !pred(g));
        for g in &mut self.groups {
            g.start -= fast_shift(g.start);
        }
        self.groups.shrink_to_fit();
        self.rebuild_sym_by_id();
        self.sym_by_id.shrink_to_fit();
    }
}

/// The index of `id` in `by_id`, for ids given in ascending order between
/// calls with one `cursor`.
fn ascending(by_id: &[(NodeId, Ix)], id: i64, cursor: &mut usize) -> Option<Ix> {
    while *cursor < by_id.len() && key(by_id[*cursor].0) < id {
        *cursor += 1;
    }
    by_id
        .get(*cursor)
        .filter(|(i, _)| key(*i) == id)
        .map(|(_, ix)| *ix)
}
