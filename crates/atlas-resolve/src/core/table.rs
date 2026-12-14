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
/// Its content does not depend on input order or hash order: each name's
/// definitions are in (file, symbol) order, the groups are laid out in order
/// of first appearance, and the map is only looked up.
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
        // Group by name without sorting (story #410): count each name, then
        // lay the groups out in order of first appearance and fill them in
        // file order, so each group is in (file, symbol) order and nothing
        // depends on hash order.
        let mut by_name: HashMap<&'a str, (u32, u32)> = HashMap::with_capacity(all.len());
        for &(name, _) in &all {
            by_name.entry(name).or_insert((u32::MAX, 0)).1 += 1;
        }
        let mut defs = vec![SymRef { file: 0, sym: 0 }; all.len()];
        let mut next = 0u32;
        for &(name, r) in &all {
            let e = by_name.get_mut(name).expect("counted above");
            if e.0 == u32::MAX {
                e.0 = next;
                next += e.1;
                e.1 = 0;
            }
            defs[(e.0 + e.1) as usize] = r;
            e.1 += 1;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::input::{FileInput, SymbolIn};
    use atlas_core::{FileRefs, Lang, NodeFlags, NodeId, RepoPath, SymbolKind};

    #[test]
    fn groups_hold_every_definition_in_file_order() {
        let names = ["a", "b", "a", "c", "b", "a", "d"];
        let paths: Vec<RepoPath> = (0..5)
            .map(|i| RepoPath::from_bytes(format!("f{i}.rs").into_bytes()).unwrap())
            .collect();
        let syms: Vec<Vec<SymbolIn>> = (0..5)
            .map(|fi| {
                (0..7)
                    .map(|si| {
                        let n = names[(fi * 3 + si) % names.len()];
                        SymbolIn {
                            id: NodeId((fi * 10 + si + 1) as u64),
                            name: n.into(),
                            // Every third one repeats the qualified name and
                            // kind of an earlier one: a `cfg` variant.
                            qualified: if si % 3 == 2 {
                                n.into()
                            } else {
                                format!("{n}{si}")
                            },
                            kind: SymbolKind::Function,
                            parent: None,
                            exported: si % 2 == 0,
                            start_line: si as u32,
                            end_line: si as u32,
                        }
                    })
                    .collect()
            })
            .collect();
        let refs = FileRefs::default();
        let inputs = paths
            .iter()
            .zip(&syms)
            .enumerate()
            .map(|(i, (p, s))| FileInput {
                file: NodeId(1000 + i as u64),
                path: p,
                lang: Lang::Rust,
                unit: None,
                flags: NodeFlags::default(),
                symbols: s,
                refs: &refs,
            })
            .collect();
        let repo = Repo::new(inputs, Vec::new()).unwrap();
        let t = SymbolTable::build(&repo);
        let mut total = 0;
        for name in ["a", "b", "c", "d", "e"] {
            let mut want = Vec::new();
            for (fi, f) in repo.files().iter().enumerate() {
                let first = first_of_duplicates(f.symbols);
                for (si, s) in f.symbols.iter().enumerate() {
                    if first[si] && s.name == name {
                        want.push(SymRef {
                            file: fi as FileIdx,
                            sym: si as u32,
                        });
                    }
                }
            }
            total += want.len();
            assert_eq!(t.defs(name), want.as_slice(), "{name}");
        }
        assert_eq!(t.len(), total);
        assert_eq!(t.names(), 4);
    }
}
