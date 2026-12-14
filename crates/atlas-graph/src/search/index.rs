//! The name index: every file and symbol once, in flat columns.

use std::collections::{HashMap, HashSet};

use atlas_core::{Lang, NodeId, NodeKind, RepoPath, Result};

use crate::store::Store;
use crate::write::NodeRow;

/// Longest text kept per entry, in bytes. A longer path or qualified name
/// keeps its last `MAX_TEXT` bytes, so the file or short name survives.
pub const MAX_TEXT: usize = 1024;

/// No owning file.
pub const NO_OWNER: u32 = u32::MAX;

const KIND_FILE: u8 = 1;
const KIND_SYMBOL: u8 = 2;
const DEAD: u8 = 0x80;

/// The presence bit of one byte: `a`-`z` (either case) are bits 0-25,
/// `0`-`9` bits 26-35, `_` bit 36, anything else bit 37.
#[inline]
pub fn presence_bit(b: u8) -> u64 {
    match b {
        b'a'..=b'z' => 1 << (b - b'a'),
        b'A'..=b'Z' => 1 << (b - b'A'),
        b'0'..=b'9' => 1 << (26 + (b - b'0')),
        b'_' => 1 << 36,
        _ => 1 << 37,
    }
}

/// The word-start bit of a byte (folded): `a`-`z` bits 0-25, any digit
/// bit 26, any non-ASCII byte bit 27; 0 for a byte that never starts a word.
#[inline]
pub fn start_bit(b: u8) -> u32 {
    match b.to_ascii_lowercase() {
        c @ b'a'..=b'z' => 1 << (c - b'a'),
        b'0'..=b'9' => 1 << 26,
        0x80..=0xff => 1 << 27,
        _ => 0,
    }
}

/// The word-start bits of the bytes that start a word in `s`
/// ([`super::matcher::word_start`]).
pub fn starts(s: &[u8]) -> u32 {
    (0..s.len())
        .filter(|j| super::matcher::word_start(s, *j))
        .fold(0, |m, j| m | start_bit(s[j]))
}

/// The presence mask of some bytes (bits 0-37).
pub fn presence(s: &[u8]) -> u64 {
    s.iter().fold(0, |m, b| m | presence_bit(*b))
}

/// Letters of the full text live in bits 38-63.
pub(crate) const FULL_SHIFT: u32 = 38;
pub(crate) const LETTERS: u64 = (1 << 26) - 1;

/// What kind of entry a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameKind {
    File,
    Symbol,
}

impl NameKind {
    pub fn node_kind(self) -> NodeKind {
        match self {
            NameKind::File => NodeKind::File,
            NameKind::Symbol => NodeKind::Symbol,
        }
    }
}

/// One entry to index: a file with its path, or a symbol with its
/// qualified name. Bytes are taken as they are; nothing needs to be UTF-8.
#[derive(Clone, Debug, PartialEq)]
pub struct NameRow {
    pub(crate) id: NodeId,
    pub(crate) kind: NameKind,
    /// The path (file) or qualified name (symbol), at most [`MAX_TEXT`].
    pub(crate) text: Vec<u8>,
    /// Where the file or short name starts in `text`.
    pub(crate) short: usize,
    pub(crate) file: Option<NodeId>,
    pub(crate) rank: f32,
}

fn tail(b: &[u8]) -> (&[u8], usize) {
    let cut = b.len().saturating_sub(MAX_TEXT);
    (&b[cut..], cut)
}

impl NameRow {
    /// A file: matched by its file name, or by its path for a query with a
    /// `/`. `rank` is the file's reach (or 0 until reach exists).
    pub fn file(id: NodeId, path: &RepoPath, rank: f32) -> NameRow {
        let bytes = path.as_bytes();
        let (text, _) = tail(bytes);
        let short = text
            .iter()
            .rposition(|b| *b == b'/')
            .map_or(0, |i| i + 1)
            .min(text.len());
        NameRow {
            id,
            kind: NameKind::File,
            text: text.to_vec(),
            short,
            file: None,
            rank,
        }
    }

    /// A symbol of `file`: matched by its short name ([`Lang::short_name`]),
    /// or by its qualified name for a query with `::` or `.`. It takes its
    /// file's rank when the file is in the index, else `rank`.
    pub fn symbol(id: NodeId, file: NodeId, qualified: &[u8], lang: Lang, rank: f32) -> NameRow {
        let short_start = match std::str::from_utf8(qualified) {
            Ok(s) => s.len() - lang.short_name(s).len(),
            Err(_) => 0,
        };
        let (text, cut) = tail(qualified);
        NameRow {
            id,
            kind: NameKind::Symbol,
            text: text.to_vec(),
            short: short_start.saturating_sub(cut),
            file: Some(file),
            rank,
        }
    }

    /// The row of a store node: files and symbols only, rank 0.
    pub fn from_node(n: &NodeRow) -> Option<NameRow> {
        match n.kind {
            NodeKind::File => Some(NameRow::file(n.id, &n.path, 0.0)),
            NodeKind::Symbol => Some(NameRow::symbol(
                n.id,
                n.file.unwrap_or(n.id),
                n.name.as_bytes(),
                n.lang,
                0.0,
            )),
            _ => None,
        }
    }

    pub fn id(&self) -> NodeId {
        self.id
    }
}

/// Every file and symbol name, for fuzzy search ([`super::search_names`]).
///
/// Columns are parallel vectors over entries; the texts sit in one byte
/// buffer. Per entry: id (8 bytes), text offset (4), short-name start (2),
/// owning file (4), kind (1), presence mask (8), first byte (1), word-start
/// bits (4), rank (4), plus its text.
/// The mask holds the presence bits of the short name (bits 0-37) and the
/// letters of the whole text (bits 38-63).
///
/// Entry indexes are valid until the next [`NameIndex::apply`].
#[derive(Clone, Debug, Default)]
pub struct NameIndex {
    pub(crate) ids: Vec<NodeId>,
    pub(crate) kind: Vec<u8>,
    pub(crate) text: Vec<u8>,
    /// `len + 1` offsets into `text`.
    pub(crate) start: Vec<u32>,
    pub(crate) short: Vec<u16>,
    pub(crate) owner: Vec<u32>,
    pub(crate) mask: Vec<u64>,
    /// The first byte of the short name, ASCII lower case (0 when empty).
    pub(crate) first: Vec<u8>,
    /// [`starts`] of the short name.
    pub(crate) starts: Vec<u32>,
    pub(crate) rank: Vec<f32>,
    dead: usize,
    /// Symbols whose file is not indexed yet: (entry, file id). Linked
    /// when the file arrives in a later [`NameIndex::apply`].
    orphans: Vec<(u32, NodeId)>,
}

/// A 4096-bit filter of 64-bit keys: `may_hold` is false only for a key
/// that was not added.
struct Prefilter([u64; 64]);

impl Prefilter {
    fn bit(key: u64) -> usize {
        // Ids may be structured (synthetic ones are): mix before taking bits.
        (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 52) as usize
    }

    fn of(keys: impl Iterator<Item = u64>) -> Prefilter {
        let mut f = Prefilter([0; 64]);
        for k in keys {
            let b = Self::bit(k);
            f.0[b >> 6] |= 1 << (b & 63);
        }
        f
    }

    #[inline]
    fn may_hold(&self, key: u64) -> bool {
        let b = Self::bit(key);
        self.0[b >> 6] & (1 << (b & 63)) != 0
    }
}

/// NaN and -0.0 become 0.0, so equal ranks compare equal.
fn clean_rank(r: f32) -> f32 {
    if r.is_nan() || r == 0.0 { 0.0 } else { r }
}

impl NameIndex {
    /// Build from rows in any order, streamed. Ids are expected to be
    /// unique, as in the store; a repeated id is indexed twice.
    pub fn build(rows: impl IntoIterator<Item = NameRow>) -> NameIndex {
        let rows = rows.into_iter();
        let mut ix = NameIndex::default();
        ix.reserve(rows.size_hint().0, 0);
        ix.start.push(0);
        let mut pending = Vec::new();
        for r in rows {
            ix.push(r, &mut pending);
        }
        ix.resolve_owners(pending);
        ix.shrink_to_fit();
        ix
    }

    /// Build from a store: one pass over its file and symbol rows, without
    /// loading symbols into a [`crate::Graph`]. Ranks are 0; see
    /// [`NameIndex::set_file_ranks`].
    pub fn from_store(store: &Store) -> Result<NameIndex> {
        let counts = store.counts()?;
        let n = (counts.files + counts.symbols) as usize;
        let mut ix = NameIndex::default();
        ix.reserve(n, n * 24);
        ix.start.push(0);
        let mut pending = Vec::new();
        store.for_each_node(&[NodeKind::File, NodeKind::Symbol], |row| {
            if let Some(r) = NameRow::from_node(&row) {
                ix.push(r, &mut pending);
            }
        })?;
        ix.resolve_owners(pending);
        ix.shrink_to_fit();
        Ok(ix)
    }

    fn reserve(&mut self, entries: usize, bytes: usize) {
        self.ids.reserve(entries);
        self.kind.reserve(entries);
        self.start.reserve(entries + 1);
        self.short.reserve(entries);
        self.owner.reserve(entries);
        self.mask.reserve(entries);
        self.first.reserve(entries);
        self.starts.reserve(entries);
        self.rank.reserve(entries);
        self.text.reserve(bytes);
    }

    pub fn shrink_to_fit(&mut self) {
        self.ids.shrink_to_fit();
        self.kind.shrink_to_fit();
        self.text.shrink_to_fit();
        self.start.shrink_to_fit();
        self.short.shrink_to_fit();
        self.owner.shrink_to_fit();
        self.mask.shrink_to_fit();
        self.first.shrink_to_fit();
        self.starts.shrink_to_fit();
        self.rank.shrink_to_fit();
    }

    /// Entries, dead ones included (a search skips them).
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// No live entries (dead ones may remain: see [`NameIndex::len`]).
    pub fn is_empty(&self) -> bool {
        self.live() == 0
    }

    /// Entries that are not removed.
    pub fn live(&self) -> usize {
        self.ids.len() - self.dead
    }

    /// Heap bytes held, by capacity.
    pub fn heap_bytes(&self) -> usize {
        self.ids.capacity() * 8
            + self.kind.capacity()
            + self.text.capacity()
            + self.start.capacity() * 4
            + self.short.capacity() * 2
            + self.owner.capacity() * 4
            + self.mask.capacity() * 8
            + self.first.capacity()
            + self.starts.capacity() * 4
            + self.rank.capacity() * 4
            + self.orphans.capacity() * 16
    }

    pub fn id(&self, e: usize) -> NodeId {
        self.ids[e]
    }

    pub(crate) fn is_live(&self, e: usize) -> bool {
        self.kind[e] & DEAD == 0
    }

    pub(crate) fn is_file(&self, e: usize) -> bool {
        self.kind[e] & !DEAD == KIND_FILE
    }

    /// File or symbol.
    pub fn kind(&self, e: usize) -> NameKind {
        if self.is_file(e) {
            NameKind::File
        } else {
            NameKind::Symbol
        }
    }

    /// The path (file) or qualified name (symbol).
    pub fn full_text(&self, e: usize) -> &[u8] {
        &self.text[self.start[e] as usize..self.start[e + 1] as usize]
    }

    /// The file name (file) or short name (symbol).
    pub fn short_name(&self, e: usize) -> &[u8] {
        &self.full_text(e)[self.short[e] as usize..]
    }

    /// The owning file's entry, for a symbol whose file is indexed.
    pub fn owner(&self, e: usize) -> Option<usize> {
        let o = self.owner[e];
        (o != NO_OWNER).then_some(o as usize)
    }

    /// The path of a file, or of a symbol's file when it is indexed.
    pub fn path(&self, e: usize) -> Option<&[u8]> {
        if self.is_file(e) {
            Some(self.full_text(e))
        } else {
            self.owner(e).map(|o| self.full_text(o))
        }
    }

    pub fn rank(&self, e: usize) -> f32 {
        self.rank[e]
    }

    /// Set every file's rank to `rank(file id)` and every symbol's to its
    /// file's (open question Q22: reach is per file). A symbol whose file
    /// is not indexed keeps its rank.
    pub fn set_file_ranks(&mut self, mut rank: impl FnMut(NodeId) -> f32) {
        for e in 0..self.len() {
            if self.is_file(e) {
                self.rank[e] = clean_rank(rank(self.ids[e]));
            }
        }
        for e in 0..self.len() {
            if let Some(o) = self.owner(e) {
                self.rank[e] = self.rank[o];
            }
        }
    }

    fn push(&mut self, r: NameRow, pending: &mut Vec<(u32, NodeId)>) {
        let e = self.ids.len() as u32;
        let short = &r.text[r.short..];
        let mask = presence(short) | ((presence(&r.text) & LETTERS) << FULL_SHIFT);
        self.ids.push(r.id);
        self.kind.push(match r.kind {
            NameKind::File => KIND_FILE,
            NameKind::Symbol => KIND_SYMBOL,
        });
        self.text.extend_from_slice(&r.text);
        self.start.push(self.text.len() as u32);
        self.short.push(r.short as u16);
        self.owner.push(NO_OWNER);
        self.mask.push(mask);
        self.first
            .push(short.first().map_or(0, u8::to_ascii_lowercase));
        self.starts.push(starts(short));
        self.rank.push(clean_rank(r.rank));
        if let Some(f) = r.file {
            pending.push((e, f));
        }
    }

    fn resolve_owners(&mut self, mut pending: Vec<(u32, NodeId)>) {
        let old = std::mem::take(&mut self.orphans);
        pending.extend(old.into_iter().filter(|(e, _)| self.is_live(*e as usize)));
        if pending.is_empty() {
            return;
        }
        let want: HashSet<NodeId> = pending.iter().map(|(_, f)| *f).collect();
        let want_bits = Prefilter::of(want.iter().map(|id| id.0));
        let mut files: HashMap<NodeId, u32> = HashMap::with_capacity(want.len());
        for e in 0..self.len() {
            if want_bits.may_hold(self.ids[e].0)
                && self.is_live(e)
                && self.is_file(e)
                && want.contains(&self.ids[e])
            {
                files.insert(self.ids[e], e as u32);
            }
        }
        for (e, f) in pending {
            if let Some(&o) = files.get(&f) {
                self.owner[e as usize] = o;
                self.rank[e as usize] = self.rank[o as usize];
            } else {
                self.orphans.push((e, f));
            }
        }
        self.orphans.sort_unstable_by_key(|(e, _)| *e);
    }

    fn kill(&mut self, e: usize) {
        if self.is_live(e) {
            self.kind[e] |= DEAD;
            self.dead += 1;
        }
    }

    /// A small change: remove the entries of `removed`, then add `added`.
    /// Removing (or re-adding) a file also removes its symbols, so a
    /// changed file comes back with all its symbols in `added`. A row whose
    /// id is already indexed replaces it. Removed entries are compacted
    /// away once they are a quarter of the index. The result searches the
    /// same as a [`NameIndex::build`] of the rows that are left.
    pub fn apply(&mut self, removed: &[NodeId], added: impl IntoIterator<Item = NameRow>) {
        if self.start.is_empty() {
            self.start.push(0);
        }
        let added: Vec<NameRow> = added.into_iter().collect();
        let mut gone: HashSet<NodeId> = removed.iter().copied().collect();
        // The last row of an id wins.
        let mut last: HashMap<NodeId, usize> = HashMap::with_capacity(added.len());
        for (i, r) in added.iter().enumerate() {
            gone.insert(r.id);
            last.insert(r.id, i);
        }
        if !gone.is_empty() && !self.ids.is_empty() {
            // A bit test rules out almost every entry before the set is
            // asked: the scans then cost little more than reading a column.
            let gone_bits = Prefilter::of(gone.iter().map(|id| id.0));
            let mut dead_files = HashSet::new();
            for e in 0..self.len() {
                if gone_bits.may_hold(self.ids[e].0)
                    && self.is_live(e)
                    && gone.contains(&self.ids[e])
                {
                    if self.is_file(e) {
                        dead_files.insert(e as u32);
                    }
                    self.kill(e);
                }
            }
            if !dead_files.is_empty() {
                let file_bits = Prefilter::of(dead_files.iter().map(|&o| u64::from(o)));
                for e in 0..self.len() {
                    let o = self.owner[e];
                    if o != NO_OWNER
                        && file_bits.may_hold(u64::from(o))
                        && self.is_live(e)
                        && dead_files.contains(&o)
                    {
                        self.kill(e);
                    }
                }
            }
        }
        let mut pending = Vec::new();
        // Files first, so a symbol finds a file added in the same batch.
        let (files, symbols): (Vec<_>, Vec<_>) = added
            .into_iter()
            .enumerate()
            .filter(|(i, r)| last[&r.id] == *i)
            .map(|(_, r)| r)
            .partition(|r| r.kind == NameKind::File);
        self.reserve(
            files.len() + symbols.len(),
            files.iter().chain(&symbols).map(|r| r.text.len()).sum(),
        );
        for r in files.into_iter().chain(symbols) {
            self.push(r, &mut pending);
        }
        self.resolve_owners(pending);
        if self.dead * 4 > self.len() {
            self.compact();
        }
    }

    /// Drop removed entries.
    pub fn compact(&mut self) {
        if self.dead == 0 {
            return;
        }
        let mut map = vec![NO_OWNER; self.len()];
        let mut out = NameIndex::default();
        out.reserve(self.live(), self.text.len());
        out.start.push(0);
        for e in 0..self.len() {
            if !self.is_live(e) {
                continue;
            }
            map[e] = out.ids.len() as u32;
            out.ids.push(self.ids[e]);
            out.kind.push(self.kind[e]);
            out.text.extend_from_slice(self.full_text(e));
            out.start.push(out.text.len() as u32);
            out.short.push(self.short[e]);
            out.owner.push(self.owner[e]);
            out.mask.push(self.mask[e]);
            out.first.push(self.first[e]);
            out.starts.push(self.starts[e]);
            out.rank.push(self.rank[e]);
        }
        out.orphans = self
            .orphans
            .iter()
            .filter(|(e, _)| map[*e as usize] != NO_OWNER)
            .map(|(e, f)| (map[*e as usize], *f))
            .collect();
        for o in &mut out.owner {
            if *o != NO_OWNER {
                *o = map[*o as usize];
            }
        }
        out.shrink_to_fit();
        *self = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> RepoPath {
        RepoPath::try_from(s).unwrap()
    }

    #[test]
    fn rows_and_columns() {
        let f = NameRow::file(NodeId(1), &p("src/shape.rs"), 2.0);
        let s = NameRow::symbol(NodeId(2), NodeId(1), b"Shape::area", Lang::Rust, 9.0);
        let ix = NameIndex::build([s, f]);
        assert_eq!(ix.live(), 2);
        let (fe, se) = if ix.is_file(0) { (0, 1) } else { (1, 0) };
        assert_eq!(ix.short_name(fe), b"shape.rs");
        assert_eq!(ix.full_text(fe), b"src/shape.rs");
        assert_eq!(ix.short_name(se), b"area");
        assert_eq!(ix.full_text(se), b"Shape::area");
        assert_eq!(ix.owner(se), Some(fe));
        assert_eq!(ix.path(se), Some(&b"src/shape.rs"[..]));
        assert_eq!(ix.rank(se), 2.0, "a symbol takes its file's rank");
        assert!(ix.heap_bytes() > 0);
    }

    #[test]
    fn long_text_keeps_the_tail() {
        let q = format!("{}::tail_name", "a".repeat(5000));
        let r = NameRow::symbol(NodeId(3), NodeId(9), q.as_bytes(), Lang::Rust, 0.0);
        assert_eq!(r.text.len(), MAX_TEXT);
        assert_eq!(&r.text[r.short..], b"tail_name");
        let r = NameRow::symbol(NodeId(3), NodeId(9), b"\xff::x", Lang::Rust, 0.0);
        assert_eq!(r.short, 0, "invalid UTF-8 is matched whole");
    }

    #[test]
    fn prefilter_never_misses_a_key_and_rejects_most_others() {
        let keys: Vec<u64> = (0..40u64)
            .map(|i| (i + 1) << 24)
            .chain([0, u64::MAX])
            .collect();
        let f = Prefilter::of(keys.iter().copied());
        assert!(keys.iter().all(|&k| f.may_hold(k)));
        let passed = (0..100_000u64)
            .map(|i| i.wrapping_mul(0x2545_F491_4F6C_DD1D))
            .filter(|&k| f.may_hold(k))
            .count();
        // 42 of 4096 bits set: about 1% pass.
        assert!(passed < 3_000, "{passed}");
    }

    #[test]
    fn apply_removes_a_files_symbols_and_compacts() {
        let mut ix = NameIndex::build([
            NameRow::file(NodeId(1), &p("a.rs"), 0.0),
            NameRow::symbol(NodeId(2), NodeId(1), b"f", Lang::Rust, 0.0),
            NameRow::file(NodeId(3), &p("b.rs"), 0.0),
        ]);
        ix.apply(&[NodeId(1)], []);
        assert_eq!(ix.live(), 1);
        assert_eq!(ix.len(), 1, "half the index was dead: compacted");
        assert_eq!(ix.id(0), NodeId(3));
    }

    #[test]
    fn masks() {
        assert_eq!(
            presence(b"aZ_9-"),
            1 | 1 << 25 | 1 << 36 | 1 << 35 | 1 << 37
        );
        let ix = NameIndex::build([NameRow::file(NodeId(1), &p("q/x.rs"), 0.0)]);
        let full = ix.mask[0] >> FULL_SHIFT;
        assert_eq!(full & (1 << (b'q' - b'a')), 1 << (b'q' - b'a'));
        assert_eq!(ix.mask[0] & (1 << (b'q' - b'a')), 0);
    }
}
