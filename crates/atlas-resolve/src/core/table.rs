//! The symbol table: every definition of the run by short name, and each
//! file's exported symbols. Built once per run, read by every file, and
//! patched in place when files change without the file list changing
//! (story #416).

use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
use std::mem::size_of;

use super::input::{FileIdx, FileMap, Repo, SymRef};

/// No group: the end of a chain.
const NONE: u32 = u32::MAX;

/// The file of a definition whose file was removed (left in a run until
/// the run is rewritten).
const GONE: FileIdx = FileIdx::MAX;

/// Make room for `add` more items in `v`, growing by a 32nd of its length
/// rather than doubling: patches add a little at a time to a large table.
fn room<T>(v: &mut Vec<T>, add: usize) {
    if v.capacity() - v.len() < add {
        v.reserve_exact(add + v.len() / 32);
    }
}

/// One short name: its text in [`SymbolTable::names`], its definitions in
/// [`SymbolTable::defs`], and the next group whose name has the same hash.
#[derive(Clone, Copy, Debug)]
struct Group {
    name: (u32, u32),
    start: u32,
    len: u32,
    next: u32,
}

/// A hasher for keys that are already hashes.
#[derive(Default)]
struct Passthrough(u64);

impl Hasher for Passthrough {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(b);
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }
}

/// FNV-1a over the name's bytes, then mixed: fixed, so the table is the
/// same in every process (lookups only; nothing is listed in hash order).
fn name_hash(name: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in name.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^ (h >> 33)
}

/// Definitions by short name, and per-file export lists.
///
/// A symbol with the same qualified name and kind as an earlier symbol of
/// the same file (two `cfg` variants of one function) is one definition:
/// only the first, in file order, is listed. The table owns the names it
/// is keyed by (one copy of each), so it borrows nothing from the [`Repo`]
/// and can be kept between edits; [`SymbolTable::patch`] brings it up to
/// date after files change. It costs about 24 bytes per symbol plus about
/// 40 bytes and the name per distinct name (see [`SymbolTable::heap_bytes`]).
///
/// Its content does not depend on input order or hash order: definitions are
/// kept in (file, symbol) order per name and the map is only looked up.
#[derive(Debug, Default)]
pub struct SymbolTable {
    /// Name hash to the first group of the chain for that hash.
    index: HashMap<u64, u32, BuildHasherDefault<Passthrough>>,
    groups: Vec<Group>,
    /// Name texts, back to back.
    names: String,
    /// Definitions, a run per group, each in (file, symbol) order.
    defs: Vec<SymRef>,
    /// Per file, its run of `exported`: the indexes of its exported
    /// symbols, in file order.
    exports: Vec<(u32, u32)>,
    exported: Vec<u32>,
    /// Live groups and definitions; the rest are left by patches until the
    /// table is compacted.
    live_groups: usize,
    live_defs: usize,
    live_exported: usize,
    /// Groups no chain reaches, to reuse.
    free: Vec<u32>,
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

/// The definitions file `fi` of `repo` adds to the table, as (short name,
/// symbol index), in symbol order, and its exported symbol indexes.
fn file_defs<'r>(repo: &'r Repo, fi: FileIdx) -> (Vec<(&'r str, u32)>, Vec<u32>) {
    let f = repo.file(fi);
    let first = first_of_duplicates(f.symbols);
    let mut defs = Vec::new();
    let mut exported = Vec::new();
    for (si, s) in f.symbols.iter().enumerate() {
        if !first[si] {
            continue;
        }
        defs.push((s.name.as_str(), si as u32));
        if s.exported {
            exported.push(si as u32);
        }
    }
    (defs, exported)
}

impl SymbolTable {
    /// Build the table for every file of `repo`.
    pub fn build(repo: &Repo) -> Self {
        let total: usize = repo.files().iter().map(|f| f.symbols.len()).sum();
        let mut all: Vec<(&str, SymRef)> = Vec::with_capacity(total);
        let mut exports = Vec::with_capacity(repo.files().len());
        let mut exported = Vec::new();
        for fi in 0..repo.files().len() as FileIdx {
            let (defs, ex) = file_defs(repo, fi);
            all.extend(
                defs.into_iter()
                    .map(|(name, sym)| (name, SymRef { file: fi, sym })),
            );
            exports.push((exported.len() as u32, ex.len() as u32));
            exported.extend(ex);
        }
        // Keys are unique, so an unstable sort is deterministic.
        all.sort_unstable();
        let mut t = SymbolTable {
            live_exported: exported.len(),
            exports,
            exported,
            ..SymbolTable::default()
        };
        t.defs.reserve_exact(all.len());
        // Room for every distinct name up front: patches grow these by a
        // 32nd, which would be slow for a whole build.
        let mut distinct = 0;
        let mut bytes = 0;
        for (i, (name, _)) in all.iter().enumerate() {
            if i == 0 || all[i - 1].0 != *name {
                distinct += 1;
                bytes += name.len();
            }
        }
        t.groups.reserve_exact(distinct);
        t.names.reserve_exact(bytes);
        t.index.reserve(distinct);
        let mut i = 0;
        while i < all.len() {
            let name = all[i].0;
            let start = t.defs.len() as u32;
            while i < all.len() && all[i].0 == name {
                t.defs.push(all[i].1);
                i += 1;
            }
            let len = t.defs.len() as u32 - start;
            t.add_group(name, start, len);
        }
        t.live_defs = t.defs.len();
        t.index.shrink_to_fit();
        t.groups.shrink_to_fit();
        t.names.shrink_to_fit();
        t
    }

    fn name_of(&self, g: &Group) -> &str {
        &self.names[g.name.0 as usize..(g.name.0 + g.name.1) as usize]
    }

    /// The group for `name`, if any.
    fn find(&self, name: &str) -> Option<u32> {
        let mut g = *self.index.get(&name_hash(name))?;
        while g != NONE {
            let grp = &self.groups[g as usize];
            if self.name_of(grp) == name {
                return Some(g);
            }
            g = grp.next;
        }
        None
    }

    /// Add a group for `name` (not in the table) over `defs[start..start + len]`.
    fn add_group(&mut self, name: &str, start: u32, len: u32) {
        let off = self.names.len() as u32;
        if self.names.capacity() - self.names.len() < name.len() {
            self.names.reserve_exact(name.len() + self.names.len() / 32);
        }
        self.names.push_str(name);
        let h = name_hash(name);
        let next = self.index.get(&h).copied().unwrap_or(NONE);
        let grp = Group {
            name: (off, name.len() as u32),
            start,
            len,
            next,
        };
        let g = match self.free.pop() {
            Some(g) => {
                self.groups[g as usize] = grp;
                g
            }
            None => {
                room(&mut self.groups, 1);
                self.groups.push(grp);
                (self.groups.len() - 1) as u32
            }
        };
        self.index.insert(h, g);
        self.live_groups += 1;
    }

    /// Take group `g` (of `name`) out of its chain.
    fn remove_group(&mut self, name: &str, g: u32) {
        let h = name_hash(name);
        let next = self.groups[g as usize].next;
        let head = self.index[&h];
        if head == g {
            if next == NONE {
                self.index.remove(&h);
            } else {
                self.index.insert(h, next);
            }
        } else {
            let mut p = head;
            while self.groups[p as usize].next != g {
                p = self.groups[p as usize].next;
            }
            self.groups[p as usize].next = next;
        }
        self.groups[g as usize].next = NONE;
        self.free.push(g);
        self.live_groups -= 1;
    }

    /// Bring the table up to date after the files `changed` changed from
    /// their inputs in `old` to those in `new`: two repositories with the
    /// same files in the same order, differing only in the symbols of
    /// `changed`. The table then answers as [`SymbolTable::build`] on `new`
    /// would.
    pub fn patch(&mut self, old: &Repo, new: &Repo, changed: &[FileIdx]) {
        debug_assert_eq!(old.files().len(), new.files().len());
        self.patch_files(old, new, &FileMap::identity(new.files().len()), changed);
    }

    /// [`SymbolTable::patch`] across a change of the file list (story
    /// #418): files `map` removes leave, files it adds come in, every
    /// other file moves to its new index, and the files `changed` (new
    /// indexes of files in both) changed their symbols. Indexes move in
    /// order, so every run stays in (file, symbol) order.
    pub fn patch_files(&mut self, old: &Repo, new: &Repo, map: &FileMap, changed: &[FileIdx]) {
        debug_assert_eq!(map.old_len(), old.files().len());
        debug_assert_eq!(map.new_len(), new.files().len());
        debug_assert_eq!(self.exports.len(), old.files().len());
        // Every file whose definitions change, by new index.
        let mut touched: Vec<FileIdx> = changed.to_vec();
        touched.extend(map.added());
        touched.sort_unstable();
        touched.dedup();
        let mut by_name: BTreeMap<&str, Vec<SymRef>> = BTreeMap::new();
        if !map.is_identity() {
            // Removed files' definitions are marked gone; the rest move.
            for d in &mut self.defs {
                d.file = map.new_of(d.file).unwrap_or(GONE);
            }
            for o in map.removed() {
                for (name, _) in file_defs(old, o).0 {
                    by_name.entry(name).or_default();
                }
                self.live_exported -= self.exports[o as usize].1 as usize;
            }
            let exports = std::mem::take(&mut self.exports);
            self.exports = map.remap_vec(exports, || (0, 0));
        }
        // Per name, the new definitions of the touched files.
        // Sorted, so the layout a patch leaves does not depend on hash order.
        for &fi in &touched {
            if let Some(o) = map.old_of(fi) {
                for (name, _) in file_defs(old, o).0 {
                    by_name.entry(name).or_default();
                }
            }
            let (defs, ex) = file_defs(new, fi);
            for (name, sym) in defs {
                by_name
                    .entry(name)
                    .or_default()
                    .push(SymRef { file: fi, sym });
            }
            // The file's exports.
            let (start, len) = self.exports[fi as usize];
            self.live_exported -= len as usize;
            self.live_exported += ex.len();
            if ex.len() <= len as usize {
                self.exported[start as usize..start as usize + ex.len()].copy_from_slice(&ex);
            } else {
                let at = self.exported.len() as u32;
                room(&mut self.exported, ex.len());
                self.exported.extend_from_slice(&ex);
                self.exports[fi as usize].0 = at;
            }
            self.exports[fi as usize].1 = ex.len() as u32;
        }
        for (name, mut adds) in by_name {
            let g = self.find(name);
            let mut defs: Vec<SymRef> = match g {
                Some(g) => {
                    let grp = self.groups[g as usize];
                    self.defs[grp.start as usize..(grp.start + grp.len) as usize]
                        .iter()
                        .copied()
                        .filter(|d| d.file != GONE && touched.binary_search(&d.file).is_err())
                        .collect()
                }
                None => Vec::new(),
            };
            defs.append(&mut adds);
            defs.sort_unstable();
            match g {
                Some(g) => {
                    let grp = self.groups[g as usize];
                    self.live_defs -= grp.len as usize;
                    if defs.is_empty() {
                        self.remove_group(name, g);
                        continue;
                    }
                    self.live_defs += defs.len();
                    let start = if defs.len() <= grp.len as usize {
                        grp.start
                    } else {
                        self.defs.len() as u32
                    };
                    self.put_defs(start, &defs);
                    let grp = &mut self.groups[g as usize];
                    grp.start = start;
                    grp.len = defs.len() as u32;
                }
                None if defs.is_empty() => {}
                None => {
                    let start = self.defs.len() as u32;
                    self.put_defs(start, &defs);
                    self.live_defs += defs.len();
                    self.add_group(name, start, defs.len() as u32);
                }
            }
        }
        if self.defs.len() > 2 * self.live_defs + 1024
            || self.exported.len() > 2 * self.live_exported + 1024
            || self.groups.len() > 2 * self.live_groups + 1024
        {
            self.compact();
        }
    }

    fn put_defs(&mut self, start: u32, defs: &[SymRef]) {
        let s = start as usize;
        if s == self.defs.len() {
            room(&mut self.defs, defs.len());
            self.defs.extend_from_slice(defs);
        } else {
            self.defs[s..s + defs.len()].copy_from_slice(defs);
        }
    }

    /// Drop what patches left behind.
    fn compact(&mut self) {
        let mut live: Vec<(u32, String)> = Vec::with_capacity(self.live_groups);
        for &head in self.index.values() {
            let mut g = head;
            while g != NONE {
                let grp = &self.groups[g as usize];
                live.push((g, self.name_of(grp).to_owned()));
                g = grp.next;
            }
        }
        // Group order does not matter to lookups; sorted for a layout that
        // does not depend on hash order.
        live.sort_unstable_by(|a, b| a.1.cmp(&b.1));
        let old_groups = std::mem::take(&mut self.groups);
        let old_defs = std::mem::take(&mut self.defs);
        self.index.clear();
        self.names.clear();
        self.free.clear();
        self.live_groups = 0;
        self.defs.reserve_exact(self.live_defs);
        self.groups.reserve_exact(live.len());
        self.names
            .reserve_exact(live.iter().map(|(_, n)| n.len()).sum::<usize>());
        self.index.reserve(live.len());
        for (g, name) in &live {
            let grp = old_groups[*g as usize];
            let start = self.defs.len() as u32;
            self.defs
                .extend_from_slice(&old_defs[grp.start as usize..(grp.start + grp.len) as usize]);
            self.add_group(name, start, grp.len);
        }
        let old_exported = std::mem::take(&mut self.exported);
        self.exported.reserve_exact(self.live_exported);
        for e in &mut self.exports {
            let at = self.exported.len() as u32;
            self.exported
                .extend_from_slice(&old_exported[e.0 as usize..(e.0 + e.1) as usize]);
            e.0 = at;
        }
        self.names.shrink_to_fit();
        self.groups.shrink_to_fit();
    }

    /// Every definition with this short name, in (file, symbol) order.
    pub fn defs(&self, name: &str) -> &[SymRef] {
        match self.find(name) {
            Some(g) => {
                let g = &self.groups[g as usize];
                &self.defs[g.start as usize..(g.start + g.len) as usize]
            }
            None => &[],
        }
    }

    /// Indexes of the exported symbols of `file`, in file order.
    pub fn exports(&self, file: FileIdx) -> &[u32] {
        let (start, len) = self.exports[file as usize];
        &self.exported[start as usize..(start + len) as usize]
    }

    /// Number of definitions (duplicates counted once).
    pub fn len(&self) -> usize {
        self.live_defs
    }

    /// Whether the table has no definitions.
    pub fn is_empty(&self) -> bool {
        self.live_defs == 0
    }

    /// Number of distinct short names.
    pub fn names(&self) -> usize {
        self.live_groups
    }

    /// Whether `other` answers every lookup as this table does: the same
    /// names with the same definitions, and the same exports per file.
    pub fn same(&self, other: &SymbolTable) -> bool {
        if self.live_groups != other.live_groups
            || self.live_defs != other.live_defs
            || self.exports.len() != other.exports.len()
        {
            return false;
        }
        let groups_match = self.index.values().all(|&head| {
            let mut g = head;
            while g != NONE {
                let grp = &self.groups[g as usize];
                let name = self.name_of(grp);
                if self.defs(name) != other.defs(name) {
                    return false;
                }
                g = grp.next;
            }
            true
        });
        groups_match
            && (0..self.exports.len() as FileIdx).all(|f| self.exports(f) == other.exports(f))
    }

    /// Heap bytes the table holds, from capacities. The map is counted as
    /// hashbrown lays it out: one control byte and one entry per bucket,
    /// buckets a power of two at most 7/8 full.
    pub fn heap_bytes(&self) -> usize {
        let entry = size_of::<(u64, u32)>() + 1;
        let buckets = match self.index.capacity() {
            0 => 0,
            c => c.saturating_mul(8).div_ceil(7).next_power_of_two(),
        };
        // Plus one trailing group of control bytes (16 with SSE2).
        let ctrl_tail = if buckets == 0 { 0 } else { 16 };
        buckets * entry
            + ctrl_tail
            + self.groups.capacity() * size_of::<Group>()
            + self.names.capacity()
            + self.defs.capacity() * size_of::<SymRef>()
            + self.exports.capacity() * size_of::<(u32, u32)>()
            + self.exported.capacity() * size_of::<u32>()
            + self.free.capacity() * size_of::<u32>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::input::{FileInput, SymbolIn};
    use atlas_core::{FileRefs, Lang, NodeId, RepoPath, SymbolKind};

    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 33) % n as u64) as usize
        }
    }

    fn symbols(rng: &mut Lcg) -> Vec<SymbolIn> {
        (0..rng.below(8))
            .map(|i| {
                let name = format!("n{}", rng.below(12));
                // Some `cfg` variants: same qualified name and kind.
                let kind = if rng.below(2) == 0 {
                    SymbolKind::Function
                } else {
                    SymbolKind::Struct
                };
                SymbolIn {
                    id: NodeId(i as u64 + 1),
                    qualified: name.clone(),
                    name,
                    kind,
                    parent: None,
                    exported: rng.below(2) == 0,
                    start_line: i as u32 + 1,
                    end_line: i as u32 + 1,
                }
            })
            .collect()
    }

    fn repo<'a>(paths: &'a [RepoPath], syms: &'a [Vec<SymbolIn>], refs: &'a FileRefs) -> Repo<'a> {
        let files = paths
            .iter()
            .zip(syms)
            .enumerate()
            .map(|(i, (p, s))| FileInput {
                file: NodeId(1000 + i as u64),
                path: p,
                lang: Lang::Rust,
                unit: None,
                flags: Default::default(),
                symbols: s,
                refs,
            })
            .collect();
        Repo::new(files, Vec::new()).unwrap()
    }

    #[test]
    fn patches_answer_as_a_fresh_build() {
        let mut rng = Lcg(416);
        let n = 30;
        let paths: Vec<RepoPath> = (0..n)
            .map(|i| RepoPath::from_bytes(format!("f{i:02}.rs")).unwrap())
            .collect();
        let refs = FileRefs::default();
        let mut syms: Vec<Vec<SymbolIn>> = (0..n).map(|_| symbols(&mut rng)).collect();
        let mut table = SymbolTable::build(&repo(&paths, &syms, &refs));
        for step in 0..2_000 {
            let old_syms = syms.clone();
            let mut changed: Vec<FileIdx> = (0..1 + rng.below(3))
                .map(|_| rng.below(n) as FileIdx)
                .collect();
            for &f in &changed {
                syms[f as usize] = symbols(&mut rng);
            }
            changed.sort_unstable();
            changed.dedup();
            let old = repo(&paths, &old_syms, &refs);
            let new = repo(&paths, &syms, &refs);
            table.patch(&old, &new, &changed);
            if step % 97 == 0 {
                table.compact();
            }
            let fresh = SymbolTable::build(&new);
            assert!(table.same(&fresh), "step {step}");
            assert!(fresh.same(&table), "step {step}");
            for k in 0..12 {
                let name = format!("n{k}");
                assert_eq!(table.defs(&name), fresh.defs(&name), "step {step}");
            }
            assert_eq!(table.len(), fresh.len());
            assert_eq!(table.names(), fresh.names());
        }
    }

    #[test]
    fn patches_across_added_and_removed_files_answer_as_a_fresh_build() {
        let mut rng = Lcg(418);
        // Files by name; each step adds, removes or edits some.
        let mut names: Vec<u32> = (0..20).map(|i| i * 10).collect();
        let mut syms: Vec<Vec<SymbolIn>> = (0..20).map(|_| symbols(&mut rng)).collect();
        let refs = FileRefs::default();
        let paths_of = |names: &[u32]| -> Vec<RepoPath> {
            names
                .iter()
                .map(|n| RepoPath::from_bytes(format!("f{n:05}.rs")).unwrap())
                .collect()
        };
        let mut next = 1_000;
        let paths = paths_of(&names);
        let mut table = SymbolTable::build(&repo(&paths, &syms, &refs));
        for step in 0..1_500 {
            let (old_names, old_syms) = (names.clone(), syms.clone());
            let mut removed: Vec<FileIdx> = Vec::new();
            let mut changed_names: Vec<u32> = Vec::new();
            for _ in 0..1 + rng.below(3) {
                match rng.below(3) {
                    0 if names.len() > 3 => {
                        let i = rng.below(names.len());
                        let n = names.remove(i);
                        syms.remove(i);
                        if let Some(o) = old_names.iter().position(|&x| x == n) {
                            removed.push(o as FileIdx);
                        }
                    }
                    1 => {
                        // A name between existing ones, so indexes shift.
                        next += 1;
                        let n = (rng.below(200) as u32) * 10 + 1 + (next % 9);
                        if !names.contains(&n) {
                            let at = names.partition_point(|&x| x < n);
                            names.insert(at, n);
                            syms.insert(at, symbols(&mut rng));
                        }
                    }
                    _ => {
                        let i = rng.below(names.len());
                        syms[i] = symbols(&mut rng);
                        changed_names.push(names[i]);
                    }
                }
            }
            let (op, np) = (paths_of(&old_names), paths_of(&names));
            let old = repo(&op, &old_syms, &refs);
            let new = repo(&np, &syms, &refs);
            let map = FileMap::by_path(&old, &new, &removed).unwrap();
            let changed: Vec<FileIdx> = changed_names
                .iter()
                .filter_map(|n| names.iter().position(|x| x == n))
                .map(|i| i as FileIdx)
                .filter(|&i| map.old_of(i).is_some())
                .collect();
            table.patch_files(&old, &new, &map, &changed);
            if step % 89 == 0 {
                table.compact();
            }
            let fresh = SymbolTable::build(&new);
            assert!(table.same(&fresh), "step {step}");
            assert!(fresh.same(&table), "step {step}");
            assert_eq!(table.len(), fresh.len());
            assert_eq!(table.names(), fresh.names());
        }
    }

    #[test]
    fn a_table_with_other_definitions_is_not_the_same() {
        let paths: Vec<RepoPath> = (0..2)
            .map(|i| RepoPath::from_bytes(format!("f{i}.rs")).unwrap())
            .collect();
        let refs = FileRefs::default();
        let mut rng = Lcg(7);
        let a: Vec<Vec<SymbolIn>> = (0..2).map(|_| symbols(&mut rng)).collect();
        let mut b = a.clone();
        b[1].push(SymbolIn {
            name: "extra".into(),
            qualified: "extra".into(),
            ..a[0].first().cloned().unwrap_or(SymbolIn {
                id: NodeId(1),
                name: String::new(),
                qualified: String::new(),
                kind: SymbolKind::Function,
                parent: None,
                exported: false,
                start_line: 1,
                end_line: 1,
            })
        });
        let ta = SymbolTable::build(&repo(&paths, &a, &refs));
        let tb = SymbolTable::build(&repo(&paths, &b, &refs));
        assert!(!ta.same(&tb));
        assert!(!tb.same(&ta));
    }
}
