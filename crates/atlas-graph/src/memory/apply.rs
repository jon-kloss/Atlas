//! In-place update for a changed file (or a few).

use std::collections::HashSet;

use atlas_core::{AtlasError, MetricKey, NodeId, NodeKind, Result};

use super::nodes::{Ix, NONE};
use super::{Graph, MetricColumn, key};
use crate::write::NodeRow;

/// What changed, as the indexer knows it.
///
/// Edges are not part of a change: after the resolver has written them,
/// call [`Graph::apply_edges`] for the sources whose edges changed (or
/// [`Graph::load_edges`] to reload them all). Removing a node here drops its
/// edges in both directions.
#[derive(Clone, Debug, Default)]
pub struct GraphChange {
    /// Structure nodes removed (a file's symbols go with it). Their children
    /// must be removed or moved in the same change.
    pub removed: Vec<NodeId>,
    /// Structure nodes added or updated. Symbols go in `symbols`.
    pub upserted: Vec<NodeRow>,
    /// For a file: its complete new symbol list. Ignored when that file's
    /// symbols are not loaded (a later load reads them from the store).
    pub symbols: Vec<(NodeId, Vec<NodeRow>)>,
    /// Metric values set, or cleared with `None`.
    pub metrics: Vec<(NodeId, MetricKey, Option<f64>)>,
}

fn invalid(msg: String) -> AtlasError {
    AtlasError::Invalid(msg)
}

impl Graph {
    /// Apply `change`. Checked first: on an error nothing has changed.
    pub fn apply(&mut self, change: &GraphChange) -> Result<()> {
        let removed: HashSet<NodeId> = change.removed.iter().copied().collect();
        let upserted: HashSet<NodeId> = change.upserted.iter().map(|r| r.id).collect();
        let known = |g: &Graph, id: NodeId| {
            upserted.contains(&id) || (g.structure_ix(id).is_some() && !removed.contains(&id))
        };

        // Validate.
        if upserted.len() != change.upserted.len() {
            return Err(invalid("duplicate id in upserted".into()));
        }
        let files: HashSet<NodeId> = change.symbols.iter().map(|(f, _)| *f).collect();
        if files.len() != change.symbols.len() {
            return Err(invalid("duplicate file in symbols".into()));
        }
        for id in &change.removed {
            if self.structure_ix(*id).is_none() {
                return Err(invalid(format!("remove of unknown node {:016x}", id.0)));
            }
        }
        for r in &change.upserted {
            if r.kind == NodeKind::Symbol {
                return Err(invalid(format!(
                    "symbol {:016x} in upserted; use symbols",
                    r.id.0
                )));
            }
            if removed.contains(&r.id) {
                return Err(invalid(format!(
                    "node {:016x} removed and upserted",
                    r.id.0
                )));
            }
            for link in [r.parent, r.file].into_iter().flatten() {
                if !known(self, link) {
                    return Err(invalid(format!(
                        "node {:016x} points at missing node {:016x}",
                        r.id.0, link.0
                    )));
                }
            }
        }
        for id in &change.removed {
            let ix = self.structure_ix(*id).unwrap_or(NONE);
            for &c in self.children(ix) {
                let cid = self.s.ids[c as usize];
                if !removed.contains(&cid) && !upserted.contains(&cid) {
                    return Err(invalid(format!(
                        "node {:016x} removed but its child {:016x} is not",
                        id.0, cid.0
                    )));
                }
            }
        }
        for (file, rows) in &change.symbols {
            if !known(self, *file) {
                return Err(invalid(format!("symbols for unknown file {:016x}", file.0)));
            }
            let ids: HashSet<NodeId> = rows.iter().map(|r| r.id).collect();
            for r in rows {
                if r.kind != NodeKind::Symbol {
                    return Err(invalid(format!("node {:016x} is not a symbol", r.id.0)));
                }
                for link in [r.parent, r.file].into_iter().flatten() {
                    if !ids.contains(&link) && !known(self, link) {
                        return Err(invalid(format!(
                            "symbol {:016x} points at missing node {:016x}",
                            r.id.0, link.0
                        )));
                    }
                }
            }
        }
        for (id, _, _) in &change.metrics {
            if !known(self, *id) {
                return Err(invalid(format!("metric for unknown node {:016x}", id.0)));
            }
        }

        // Remove.
        let mut gone: Vec<Ix> = change
            .removed
            .iter()
            .filter_map(|id| self.structure_ix(*id))
            .collect();
        gone.sort_unstable();
        gone.dedup();
        let mut structure_changed = !gone.is_empty();
        if !gone.is_empty() {
            self.remove_groups(|g| gone.binary_search(&g.file).is_ok());
            // A block whose unit goes away is kept under its file, so a
            // reused slot never inherits it.
            for g in &mut self.groups {
                if gone.binary_search(&g.unit).is_ok() {
                    g.unit = g.file;
                }
            }
            let ids: HashSet<NodeId> = removed.clone();
            self.by_id.retain(|(id, _)| !ids.contains(id));
            for &ix in &gone {
                self.set_dead(ix, true);
                for (_, col) in &mut self.metrics {
                    col.set(ix as usize, None);
                }
                self.s.parent[ix as usize] = NONE;
            }
            let at = |ix: Ix| gone.binary_search(&ix).is_ok();
            let n = self.s.len();
            if !self.out.is_empty() || !self.inc.is_empty() {
                self.out.retain_live(n, at);
                self.inc.retain_live(n, at);
            }
            self.free.extend_from_slice(&gone);
            self.free.sort_unstable();
        }

        // Upsert: give every new node a slot first, so rows may point at each
        // other.
        let mut slots = Vec::with_capacity(change.upserted.len());
        let mut fresh = Vec::new();
        for r in &change.upserted {
            match self.structure_ix(r.id) {
                Some(ix) => slots.push(ix),
                None => {
                    let ix = if self.free.is_empty() {
                        let ix = self.s.push(r, NONE, NONE) as Ix;
                        if self.dead.len() * 64 <= ix as usize {
                            self.dead.push(0);
                        }
                        ix
                    } else {
                        self.free.remove(0)
                    };
                    self.set_dead(ix, false);
                    fresh.push((r.id, ix));
                    slots.push(ix);
                    structure_changed = true;
                }
            }
        }
        if fresh.len() > 64 {
            self.by_id.extend_from_slice(&fresh);
            self.by_id.sort_unstable_by_key(|(id, _)| key(*id));
        } else {
            for (id, ix) in &fresh {
                let p = self.by_id.partition_point(|(i, _)| key(*i) < key(*id));
                self.by_id.insert(p, (*id, *ix));
            }
        }
        for (r, &ix) in change.upserted.iter().zip(&slots) {
            let parent = r.parent.and_then(|p| self.structure_ix(p)).unwrap_or(NONE);
            let file = r.file.and_then(|f| self.structure_ix(f)).unwrap_or(NONE);
            if self.s.parent[ix as usize] != parent {
                structure_changed = true;
            }
            self.s.set(ix as usize, r, parent, file);
        }
        if structure_changed {
            self.rebuild_children();
        }

        // Rows and columns follow the slot count.
        let n = self.s.len();
        for (_, col) in &mut self.metrics {
            col.resize(n);
        }
        for (_, csr) in [("out", &mut self.out), ("inc", &mut self.inc)] {
            if csr.offsets.len() < n + 1 {
                let last = csr.offsets.last().copied().unwrap_or(0);
                csr.offsets.resize(n + 1, last);
            }
        }

        // Symbols of loaded files.
        let mut symbols_changed = false;
        for (file, rows) in &change.symbols {
            let Some(f) = self.structure_ix(*file) else {
                continue;
            };
            let Ok(p) = self.groups.binary_search_by_key(&f, |g| g.file) else {
                continue;
            };
            let unit = self.groups[p].unit;
            self.remove_groups(|g| g.file == f);
            self.add_group(f, unit, rows.clone())?;
            symbols_changed = true;
        }
        if symbols_changed {
            self.rebuild_sym_by_id();
        }

        // Metrics.
        for (id, k, v) in &change.metrics {
            let Some(ix) = self.structure_ix(*id) else {
                continue;
            };
            let p = match self.metrics.binary_search_by_key(k, |(k, _)| *k) {
                Ok(p) => p,
                Err(p) => {
                    self.metrics.insert(p, (*k, MetricColumn::new(*k, n)));
                    p
                }
            };
            self.metrics[p].1.set(ix as usize, *v);
        }
        Ok(())
    }
}
