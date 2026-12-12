//! Loading from a `Store`, and loading and unloading symbols.

use std::ops::Range;

use atlas_core::{AtlasError, MetricKey, NodeId, NodeKind, Result};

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
        let mut raw: Vec<(Option<NodeId>, Option<NodeId>)> = Vec::new();
        store.for_each_node(&kinds, |row| {
            g.s.push(&row, NONE, NONE);
            raw.push((row.parent, row.file));
        })?;
        // Rows arrive in the store's id order: ids are unique and sorted.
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
        g.load_metrics(store)?;
        if what == Load::Everything {
            let roots: Vec<Ix> = g.roots().collect();
            for r in roots {
                g.load_symbols(store, r)?;
            }
        }
        Ok(g)
    }

    /// Rebuild both CSRs from the store's `edge` table.
    pub fn load_edges(&mut self, store: &Store) -> Result<()> {
        let mut edges = Vec::new();
        let mut dropped = 0u64;
        store.for_each_edge(
            |e| match (self.structure_ix(e.src), self.structure_ix(e.dst)) {
                (Some(src), Some(dst)) => edges.push(EdgeIx {
                    src,
                    dst,
                    kind: e.kind,
                    confidence: e.confidence,
                    count: e.count,
                }),
                _ => dropped += 1,
            },
        )?;
        let n = self.s.len();
        let ids = &self.s.ids;
        self.out = Csr::build(n, &edges, true, |i| ids[i as usize]);
        self.inc = Csr::build(n, &edges, false, |i| ids[i as usize]);
        self.dropped_edges = dropped;
        Ok(())
    }

    fn load_metrics(&mut self, store: &Store) -> Result<()> {
        let mut cols = Vec::new();
        for key in MetricKey::ALL {
            let rows = store.metrics(key)?;
            let mut col = MetricColumn::new(key, self.s.len());
            let mut any = false;
            for (id, v) in rows {
                if let Some(ix) = self.structure_ix(id) {
                    col.set(ix as usize, Some(v));
                    any = true;
                }
            }
            if any {
                cols.push((key, col));
            }
        }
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
