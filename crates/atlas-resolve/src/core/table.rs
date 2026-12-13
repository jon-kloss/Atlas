//! The symbol table: every definition of the run by short name, and each
//! file's exported symbols. Built once per run, read by every file.

use std::collections::HashMap;
use std::mem::size_of;

use super::input::{FileIdx, Repo, SymRef};

/// Definitions by short name, and per-file export lists.
///
/// A symbol with the same qualified name and kind as an earlier symbol of
/// the same file (two `cfg` variants of one function) is one definition:
/// only the first, in file order, is listed. The table borrows names from
/// the [`Repo`] and stores `u32` indexes, so it costs about 24 bytes per
/// symbol plus one map entry per distinct name (see [`SymbolTable::heap_bytes`]).
///
/// Its content does not depend on input order or hash order: definitions are
/// sorted by (name, file, symbol) before use and the map is only looked up.
#[derive(Debug)]
pub struct SymbolTable<'a> {
    /// Short name to a range of `defs`.
    by_name: HashMap<&'a str, (u32, u32)>,
    /// Definitions grouped by name, each group in (file, symbol) order.
    defs: Vec<SymRef>,
    /// `exported[export_start[f]..export_start[f + 1]]` are file `f`'s
    /// exported symbols, in file order.
    export_start: Vec<u32>,
    exported: Vec<u32>,
}

/// Whether symbol `i` of `syms` repeats an earlier one with the same
/// qualified name and kind (a `cfg` variant), given the earlier ones seen.
pub(crate) fn first_of_duplicates(syms: &[super::input::SymbolIn]) -> Vec<bool> {
    let mut seen: HashMap<(&str, u8), ()> = HashMap::with_capacity(syms.len());
    syms.iter()
        .map(|s| {
            seen.insert((s.qualified.as_str(), s.kind.value()), ())
                .is_none()
        })
        .collect()
}

impl<'a> SymbolTable<'a> {
    /// Build the table for every file of `repo`.
    pub fn build(repo: &Repo<'a>) -> Self {
        let total: usize = repo.files().iter().map(|f| f.symbols.len()).sum();
        let mut all: Vec<(&'a str, SymRef)> = Vec::with_capacity(total);
        let mut export_start = Vec::with_capacity(repo.files().len() + 1);
        let mut exported = Vec::new();
        for (fi, f) in repo.files().iter().enumerate() {
            export_start.push(exported.len() as u32);
            let first = first_of_duplicates(f.symbols);
            for (si, s) in f.symbols.iter().enumerate() {
                if !first[si] {
                    continue;
                }
                let r = SymRef {
                    file: fi as FileIdx,
                    sym: si as u32,
                };
                all.push((s.name.as_str(), r));
                if s.exported {
                    exported.push(si as u32);
                }
            }
        }
        export_start.push(exported.len() as u32);
        // Keys are unique, so an unstable sort is deterministic.
        all.sort_unstable();
        let mut by_name = HashMap::new();
        let mut defs = Vec::with_capacity(all.len());
        let mut i = 0;
        while i < all.len() {
            let name = all[i].0;
            let start = i;
            while i < all.len() && all[i].0 == name {
                defs.push(all[i].1);
                i += 1;
            }
            by_name.insert(name, (start as u32, (i - start) as u32));
        }
        by_name.shrink_to_fit();
        exported.shrink_to_fit();
        SymbolTable {
            by_name,
            defs,
            export_start,
            exported,
        }
    }

    /// Every definition with this short name, in (file, symbol) order.
    pub fn defs(&self, name: &str) -> &[SymRef] {
        match self.by_name.get(name) {
            Some(&(start, len)) => &self.defs[start as usize..(start + len) as usize],
            None => &[],
        }
    }

    /// Indexes of the exported symbols of `file`, in file order.
    pub fn exports(&self, file: FileIdx) -> &[u32] {
        let f = file as usize;
        &self.exported[self.export_start[f] as usize..self.export_start[f + 1] as usize]
    }

    /// Number of definitions (duplicates counted once).
    pub fn len(&self) -> usize {
        self.defs.len()
    }

    /// Whether the table has no definitions.
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// Number of distinct short names.
    pub fn names(&self) -> usize {
        self.by_name.len()
    }

    /// Heap bytes the table holds, from capacities (names are borrowed and
    /// not counted). The map is counted as hashbrown lays it out: one
    /// control byte and one entry per bucket, buckets a power of two at
    /// most 7/8 full.
    pub fn heap_bytes(&self) -> usize {
        let entry = size_of::<(&str, (u32, u32))>() + 1;
        let buckets = match self.by_name.capacity() {
            0 => 0,
            c => c.saturating_mul(8).div_ceil(7).next_power_of_two(),
        };
        // Plus one trailing group of control bytes (16 with SSE2).
        let ctrl_tail = if buckets == 0 { 0 } else { 16 };
        buckets * entry
            + ctrl_tail
            + self.defs.capacity() * size_of::<SymRef>()
            + self.export_start.capacity() * size_of::<u32>()
            + self.exported.capacity() * size_of::<u32>()
    }
}
