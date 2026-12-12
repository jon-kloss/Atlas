//! Floor strips (SDD 4.1 "Floor", 18.5): per building, a short run of `u32`
//! words in one global [`FloorTable`] the shader reads to draw facade bands.
//!
//! A strip is `count` words, top band first. Each word packs
//! `end_fraction` (bits 0 to 15: where the band ends, as a share of the
//! facade height measured from the top, 0 to 65535), `flags` (bits 16 to 23)
//! and 8 spare bits. A band starts where the previous one ended; the last
//! band ends at 65535, and ends are strictly increasing.
//!
//! A strip reference is `offset << 8 | count` (offset in words, at most
//! 16,777,215; count 1 to 255). `0` means no strip: a plain facade. Word 0
//! of the table is never used, so no strip has offset 0.
//!
//! Bands are proportional to line counts. Lines outside any symbol become
//! [`GAP`] bands when the run is at least [`MIN_GAP_LINES`] long; shorter
//! runs are absorbed by the band before them (the first band for a leading
//! run), so a file with a blank line between functions keeps one band per
//! function. A class with members is a header band (its first line, flagged
//! [`CLASS_BREAK`]) followed by one [`MEMBER`] band per method; the next
//! band after the group is also flagged [`CLASS_BREAK`]. Symbols nested in
//! another symbol (other than methods of a class) are not floors. More than
//! [`MAX_FLOORS`] bands are merged pairwise, smallest pair first, flagged
//! [`MERGED`].

use std::collections::{BinaryHeap, HashMap};
use std::ops::Range;

use atlas_core::NodeId;

/// Heavier line above this band.
pub const CLASS_BREAK: u32 = 1;
/// The band is part of the current highlight.
pub const LIT: u32 = 2;
/// A method under a class.
pub const MEMBER: u32 = 4;
/// Lines outside any symbol.
pub const GAP: u32 = 8;
/// Several smaller bands merged to stay under the cap.
pub const MERGED: u32 = 16;

/// Most bands one building has.
pub const MAX_FLOORS: usize = 255;
/// Shortest run of lines outside symbols that gets a band of its own.
pub const MIN_GAP_LINES: u32 = 4;
/// Bits of a word that hold the end fraction.
pub const END_MASK: u32 = 0xFFFF;
const FLAG_SHIFT: u32 = 16;
const MAX_OFFSET: usize = (1 << 24) - 1;

/// A symbol of one file, in source order. Lines are 1-based and inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SymbolIn {
    pub node: NodeId,
    pub start_line: u32,
    pub end_line: u32,
    /// Index in the same slice of the class this is a member of.
    pub parent_class: Option<u32>,
}

/// Why a strip could not be stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorError {
    /// The table would pass 16,777,215 words.
    TableFull,
}

/// The words that changed: write `words` at `offset` in the consumer's copy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableDiff {
    pub offset: u32,
    pub words: Vec<u32>,
}

impl TableDiff {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

/// One band before packing.
#[derive(Clone, Copy)]
struct Band {
    lines: u32,
    flags: u32,
    node: Option<NodeId>,
}

/// Pack a word.
pub fn pack(end: u32, flags: u32) -> u32 {
    (end & END_MASK) | ((flags & 0xFF) << FLAG_SHIFT)
}

/// The end fraction of a word.
pub fn end_of(word: u32) -> u32 {
    word & END_MASK
}

/// The flags of a word.
pub fn flags_of(word: u32) -> u32 {
    (word >> FLAG_SHIFT) & 0xFF
}

/// Offset and count of a strip reference.
pub fn split(strip: u32) -> (usize, usize) {
    ((strip >> 8) as usize, (strip & 0xFF) as usize)
}

/// A symbol that becomes a floor, before gaps are placed.
struct Floor {
    start: u32,
    end: u32,
    flags: u32,
    node: NodeId,
}

/// Bands of a file: the lines each covers and what it is.
fn bands(symbols: &[SymbolIn], total_lines: u32) -> Vec<Band> {
    let valid = |s: &SymbolIn| s.start_line >= 1 && s.end_line >= s.start_line;
    // Classes with at least one valid member after their first line.
    let mut has_members = vec![false; symbols.len()];
    for s in symbols.iter().filter(|s| valid(s)) {
        if let Some(p) = s.parent_class.map(|p| p as usize)
            && let Some(c) = symbols.get(p)
            && c.parent_class.is_none()
            && valid(c)
            && s.start_line > c.start_line
        {
            has_members[p] = true;
        }
    }
    let mut floors: Vec<Floor> = Vec::new();
    let mut top_end = 0u32; // end line of the last top-level symbol taken
    let mut open: Option<(usize, u32)> = None; // class index and end line
    let mut after_group = false;
    for (i, s) in symbols.iter().enumerate().filter(|(_, s)| valid(s)) {
        let covered = floors.last().map_or(0, |f| f.end);
        match s.parent_class {
            None if s.start_line > top_end => {
                top_end = s.end_line;
                let start = s.start_line.max(covered + 1);
                if has_members[i] {
                    open = Some((i, s.end_line));
                    after_group = true;
                    floors.push(Floor {
                        start,
                        end: start,
                        flags: CLASS_BREAK,
                        node: s.node,
                    });
                } else {
                    open = None;
                    let flags = if after_group { CLASS_BREAK } else { 0 };
                    after_group = false;
                    floors.push(Floor {
                        start,
                        end: s.end_line.max(start),
                        flags,
                        node: s.node,
                    });
                }
            }
            Some(p) if open.is_some_and(|(c, e)| c == p as usize && s.start_line <= e) => {
                let e = open.map_or(s.end_line, |(_, e)| e);
                let start = s.start_line.max(covered + 1);
                let end = s.end_line.min(e);
                if end >= start {
                    floors.push(Floor {
                        start,
                        end,
                        flags: MEMBER,
                        node: s.node,
                    });
                }
            }
            _ => {} // nested in another symbol, or overlapping
        }
    }
    let mut out: Vec<Band> = Vec::new();
    let mut cursor = 1u32;
    let mut lead = 0u32; // a short run before the first floor
    let gap = |out: &mut Vec<Band>, n: u32, lead: &mut u32| {
        if n >= MIN_GAP_LINES {
            out.push(Band {
                lines: n,
                flags: GAP,
                node: None,
            });
        } else if let Some(last) = out.last_mut() {
            last.lines += n;
        } else {
            *lead += n;
        }
    };
    for f in &floors {
        if f.start > cursor {
            gap(&mut out, f.start - cursor, &mut lead);
        }
        let extra = std::mem::take(&mut lead);
        out.push(Band {
            lines: f.end - f.start + 1 + extra,
            flags: f.flags,
            node: Some(f.node),
        });
        cursor = f.end + 1;
    }
    if total_lines >= cursor && !floors.is_empty() {
        gap(&mut out, total_lines - cursor + 1, &mut lead);
    }
    out
}

/// Merge candidate: reversed (cost, left) for a min-heap, and both generations.
type HeapItem = (std::cmp::Reverse<(u64, usize)>, u32, u32);

/// Merge neighbours, smallest combined pair first, until `max` remain.
fn cap(mut bands: Vec<Band>, max: usize) -> Vec<Band> {
    if bands.len() <= max {
        return bands;
    }
    let n = bands.len();
    let mut prev: Vec<usize> = (0..n).map(|i| i.wrapping_sub(1)).collect();
    let mut next: Vec<usize> = (1..=n).collect();
    let mut alive = vec![true; n];
    let mut gen_of = vec![0u32; n];
    // (Reverse cost, Reverse left, left gen, right gen): a min-heap on cost.
    let mut heap: BinaryHeap<HeapItem> = BinaryHeap::new();
    let cost = |b: &[Band], l: usize, r: usize| u64::from(b[l].lines) + u64::from(b[r].lines);
    for l in 0..n - 1 {
        heap.push((
            std::cmp::Reverse((cost(&bands, l, l + 1), l)),
            gen_of[l],
            gen_of[l + 1],
        ));
    }
    let mut count = n;
    while count > max {
        let Some((std::cmp::Reverse((_, l)), gl, gr)) = heap.pop() else {
            break;
        };
        let r = next[l];
        if !alive[l] || r >= n || !alive[r] || gen_of[l] != gl || gen_of[r] != gr {
            continue;
        }
        let (a, b) = (bands[l], bands[r]);
        // The larger real band names the merge; a gap never beats a symbol.
        let node = match (a.node, b.node) {
            (Some(x), Some(y)) => Some(if b.lines > a.lines { y } else { x }),
            (x, y) => x.or(y),
        };
        bands[l] = Band {
            lines: a.lines + b.lines,
            flags: (a.flags & (CLASS_BREAK | LIT)) | (a.flags & b.flags & (MEMBER | GAP)) | MERGED,
            node,
        };
        alive[r] = false;
        let nr = next[r];
        next[l] = nr;
        if nr < n {
            prev[nr] = l;
        }
        gen_of[l] += 1;
        count -= 1;
        if nr < n {
            heap.push((
                std::cmp::Reverse((cost(&bands, l, nr), l)),
                gen_of[l],
                gen_of[nr],
            ));
        }
        let p = prev[l];
        if p < n {
            heap.push((
                std::cmp::Reverse((cost(&bands, p, l), p)),
                gen_of[p],
                gen_of[l],
            ));
        }
    }
    bands
        .into_iter()
        .zip(alive)
        .filter_map(|(b, a)| a.then_some(b))
        .collect()
}

/// End fractions: strictly increasing, the last one 65535.
fn ends(bands: &[Band]) -> Vec<u32> {
    let total: u64 = bands.iter().map(|b| u64::from(b.lines)).sum();
    let n = bands.len();
    let mut out = Vec::with_capacity(n);
    let mut cum = 0u64;
    for b in bands {
        cum += u64::from(b.lines);
        out.push(((cum * 65535 + total / 2) / total) as u32);
    }
    for i in 0..n {
        let lo = if i == 0 { 1 } else { out[i - 1] + 1 };
        out[i] = out[i].max(lo);
    }
    for i in (0..n).rev() {
        let hi = 65535 - (n - 1 - i) as u32;
        out[i] = out[i].min(hi);
    }
    out[n - 1] = 65535;
    out
}

/// Size class of a strip of `count` words: exact up to 16, then multiples
/// of 8, so freed strips are reused without much waste.
fn class_of(count: usize) -> usize {
    if count <= 16 {
        count
    } else {
        count.div_ceil(8) * 8
    }
}

/// The global floor table with its allocator.
#[derive(Debug)]
pub struct FloorTable {
    words: Vec<u32>,
    /// Per word, the symbol of the band it holds (0 for a gap): `symbol_of`.
    nodes: Vec<u64>,
    /// Free offsets per size class.
    free: HashMap<usize, Vec<u32>>,
    /// Per file: its strip reference.
    files: HashMap<u32, u32>,
    dirty: Option<Range<usize>>,
}

impl Default for FloorTable {
    fn default() -> Self {
        Self::new()
    }
}

impl FloorTable {
    pub fn new() -> Self {
        FloorTable {
            words: vec![0],
            nodes: vec![0],
            free: HashMap::new(),
            files: HashMap::new(),
            dirty: None,
        }
    }

    /// All words, for the consumer's copy. Word 0 is unused.
    pub fn words(&self) -> &[u32] {
        &self.words
    }

    /// Words held, free space included.
    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Number of files with a strip.
    pub fn strip_count(&self) -> usize {
        self.files.len()
    }

    /// Heap bytes: the words the GPU reads and the symbol side table.
    pub fn bytes(&self) -> (usize, usize) {
        (self.words.len() * 4, self.nodes.len() * 8)
    }

    /// A file's strip reference; 0 when it has none.
    pub fn strip_of(&self, file: u32) -> u32 {
        self.files.get(&file).copied().unwrap_or(0)
    }

    fn alloc(&mut self, count: usize) -> Result<usize, FloorError> {
        let class = class_of(count);
        if let Some(o) = self.free.get_mut(&class).and_then(Vec::pop) {
            return Ok(o as usize);
        }
        let o = self.words.len();
        if o + class - 1 > MAX_OFFSET {
            return Err(FloorError::TableFull);
        }
        self.words.resize(o + class, 0);
        self.nodes.resize(o + class, 0);
        Ok(o)
    }

    /// Build and store the strip of `file`, replacing any it had. `symbols`
    /// are in source order; `total_lines` is the file's line count. Returns
    /// the strip reference, 0 when the file has no floors.
    pub fn insert(
        &mut self,
        file: u32,
        symbols: &[SymbolIn],
        total_lines: u32,
    ) -> Result<u32, FloorError> {
        let bands = cap(bands(symbols, total_lines), MAX_FLOORS);
        if !bands.iter().any(|b| b.node.is_some()) {
            self.remove(file);
            return Ok(0);
        }
        let ends = ends(&bands);
        let count = bands.len();
        // Allocate first: on failure the file keeps its old strip.
        let o = self.alloc(count)?;
        self.remove(file);
        let class = class_of(count);
        for (i, b) in bands.iter().enumerate() {
            self.words[o + i] = pack(ends[i], b.flags);
            self.nodes[o + i] = b.node.map_or(0, |n| n.0.wrapping_add(1));
        }
        for i in count..class {
            self.words[o + i] = 0;
            self.nodes[o + i] = 0;
        }
        self.mark(o..o + class);
        let strip = ((o as u32) << 8) | count as u32;
        self.files.insert(file, strip);
        Ok(strip)
    }

    /// Free the strip of `file`, if any.
    pub fn remove(&mut self, file: u32) {
        if let Some(strip) = self.files.remove(&file) {
            let (o, count) = split(strip);
            self.free.entry(class_of(count)).or_default().push(o as u32);
        }
    }

    /// Free the strips of several files (a district leaving view).
    pub fn remove_all(&mut self, files: impl IntoIterator<Item = u32>) {
        for f in files {
            self.remove(f);
        }
    }

    fn mark(&mut self, r: Range<usize>) {
        self.dirty = Some(match self.dirty.take() {
            Some(d) => d.start.min(r.start)..d.end.max(r.end),
            None => r,
        });
    }

    /// The words written by `insert` since the last call, as one range.
    pub fn take_diff(&mut self) -> Option<TableDiff> {
        let r = self.dirty.take()?;
        Some(TableDiff {
            offset: r.start as u32,
            words: self.words[r].to_vec(),
        })
    }

    /// The floor (band index) at `v`, the facade height fraction from the
    /// top (0 top, 1 bottom). `None` for no strip or `v` outside 0 to 1.
    pub fn floor_at(&self, strip: u32, v: f32) -> Option<u32> {
        let (o, count) = split(strip);
        if strip == 0 || count == 0 || !(0.0..=1.0).contains(&v) {
            return None;
        }
        let words = self.words.get(o..o + count)?;
        let t = (v * 65535.0) as u32;
        // First band whose end is above `t`; the last band takes the rest.
        let i = words.partition_point(|&w| end_of(w) <= t);
        Some(i.min(count - 1) as u32)
    }

    /// The symbol of band `floor` of `file`; `None` for a gap, a file with
    /// no strip or an index out of range. A merged band names its largest
    /// symbol.
    pub fn symbol_of(&self, file: u32, floor: u32) -> Option<NodeId> {
        let (o, count) = split(self.strip_of(file));
        if count == 0 || floor as usize >= count {
            return None;
        }
        // Stored as id + 1 so that 0 can mean a gap.
        match self.nodes[o + floor as usize] {
            0 => None,
            n => Some(NodeId(n.wrapping_sub(1))),
        }
    }

    /// Light exactly `floors` of `file` (band indices), clearing the rest.
    /// Returns the changed words: empty when nothing changed.
    pub fn set_lit(&mut self, file: u32, floors: &[u32]) -> TableDiff {
        let (o, count) = split(self.strip_of(file));
        let (mut lo, mut hi) = (usize::MAX, 0usize);
        for i in 0..count {
            let want = floors.contains(&(i as u32));
            let w = self.words[o + i];
            let new = if want {
                w | (LIT << FLAG_SHIFT)
            } else {
                w & !(LIT << FLAG_SHIFT)
            };
            if new != w {
                self.words[o + i] = new;
                lo = lo.min(i);
                hi = i + 1;
            }
        }
        if lo == usize::MAX {
            return TableDiff::default();
        }
        TableDiff {
            offset: (o + lo) as u32,
            words: self.words[o + lo..o + hi].to_vec(),
        }
    }
}
