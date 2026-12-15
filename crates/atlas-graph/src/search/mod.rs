//! Fuzzy name search over files and symbols (SDD 10: "Part of a name:
//! files and symbols, fuzzy matched, ranked by reach").
//!
//! [`NameIndex`] holds every file and symbol name once; [`search_names`]
//! scans it in one pass and keeps the best `limit` hits.
//!
//! **What a query matches.** Leading and trailing whitespace is ignored.
//! - A query with a `/` matches the paths of files; symbols are left out.
//! - A query with `::` or `.` matches the qualified names of symbols that
//!   have a qualifier (`Shape::ar`) and the file names of files (`main.rs`).
//! - Any other query matches file names and the short names of symbols.
//! - An empty query returns the highest-ranked entries (in effect the
//!   landmarks).
//! - A query of one or two bytes ([`SHORT_QUERY`]) matches only where it
//!   starts the name or words in it: `hr` finds `HttpResponse` and `h`
//!   finds `do_hash`, but `_` and `as` in `class` find nothing. This keeps
//!   the shortest queries from scoring almost every name.
//! - A query longer than [`MAX_QUERY`] bytes returns nothing.
//!
//! Matching is by [`matcher`]: subsequence, ASCII case folded.
//!
//! **Order** (open question Q22, assumed): match tier first (exact, prefix,
//! word-start, other: see [`Tier`]), then rank descending (a file's reach;
//! a symbol takes its file's), then score descending, then the matched text
//! (bytes), then node id. The order is total, so results are the same on
//! every run and whatever the entry order or chunking of the scan.
//!
//! **Work per name.** Each live entry costs a mask test; survivors a
//! subsequence test; then a prefix test, and only then the scoring table,
//! which is skipped when the entry could not beat the worst kept hit (once
//! `limit` exact or prefix hits are kept, no other entry is scored). This
//! is what keeps one- and two-letter queries cheap: they are answered by
//! the many prefix matches. Before any text is read, the columns say
//! whether the text can start with the query's first byte and whether a
//! word of it does (word-start bits of the name, or of the whole path or
//! qualified name), so an entry that could only reach a tier below the
//! worst kept hit costs no text read.
//!
//! **Threads.** None are started here (the crate runs in WebAssembly). A
//! caller that needs more speed splits `0..index.len()` into ranges, runs
//! [`search_range`] on each into its own [`TopHits`], merges them with
//! [`TopHits::merge`] and calls [`finish`].

pub mod index;
pub mod matcher;

use std::cmp::Ordering;
use std::ops::Range;

use atlas_core::{NodeId, NodeKind};

pub use index::{ApplyPlan, NameIndex, NameKind, NameRow, RankPlan};
pub use matcher::Tier;

use index::{FULL_SHIFT, LETTERS, presence};

/// Longest query, in bytes, after trimming.
pub const MAX_QUERY: usize = 256;

/// A query of at most this many bytes matches only at word starts: tiers
/// exact, prefix and word-start, never [`Tier::Other`].
pub const SHORT_QUERY: usize = 2;

/// Most highlight positions returned per hit.
pub const MAX_MATCHED: usize = 64;

/// Which text of an entry a hit matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    /// The file name or the short symbol name.
    Name,
    /// The file path.
    Path,
    /// The qualified symbol name.
    Qualified,
}

/// Which entries to search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchOpts {
    pub files: bool,
    pub symbols: bool,
}

impl Default for SearchOpts {
    fn default() -> Self {
        SearchOpts {
            files: true,
            symbols: true,
        }
    }
}

/// One result.
#[derive(Clone, Debug, PartialEq)]
pub struct NameHit {
    pub node: NodeId,
    /// `File` or `Symbol`.
    pub kind: NodeKind,
    pub tier: Tier,
    pub score: f32,
    pub rank: f32,
    pub field: Field,
    /// Byte offsets in the matched text ([`NameHit::field`]) of the matched
    /// bytes, ascending, at most [`MAX_MATCHED`]. A multi-byte character
    /// matched by the query has all its bytes listed.
    pub matched: Vec<u32>,
    /// The entry in the index, valid until its next change.
    pub entry: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Empty,
    Name,
    Path,
    Qualified,
}

/// A prepared query.
#[derive(Clone, Debug)]
pub struct Query {
    raw: Vec<u8>,
    folded: Vec<u8>,
    mode: Mode,
    mask: u64,
    opts: SearchOpts,
    /// Longer than [`MAX_QUERY`]: matches nothing.
    refused: bool,
}

impl Query {
    pub fn new(text: &str, opts: SearchOpts) -> Query {
        let raw = text.trim().as_bytes().to_vec();
        let refused = raw.len() > MAX_QUERY;
        let folded = raw.to_ascii_lowercase();
        let has = |s: &[u8]| raw.windows(s.len()).any(|w| w == s);
        let mode = if raw.is_empty() {
            Mode::Empty
        } else if raw.contains(&b'/') {
            Mode::Path
        } else if has(b"::") || raw.contains(&b'.') {
            Mode::Qualified
        } else {
            Mode::Name
        };
        Query {
            mask: presence(&raw),
            raw,
            folded,
            mode,
            opts,
            refused,
        }
    }

    /// The text and field `e` is matched against, or `None` when the query
    /// leaves the entry out.
    fn target<'a>(&self, ix: &'a NameIndex, e: usize) -> Option<(&'a [u8], Field)> {
        let file = ix.is_file(e);
        if (file && !self.opts.files) || (!file && !self.opts.symbols) {
            return None;
        }
        let letters = (self.mask & LETTERS) << FULL_SHIFT;
        match (self.mode, file) {
            (Mode::Path, false) => None,
            (Mode::Path, true) => {
                (ix.mask[e] & letters == letters).then(|| (ix.full_text(e), Field::Path))
            }
            (Mode::Qualified, false) => (ix.short[e] > 0 && ix.mask[e] & letters == letters)
                .then(|| (ix.full_text(e), Field::Qualified)),
            (Mode::Empty, _) => Some((ix.short_name(e), Field::Name)),
            _ => (ix.mask[e] & self.mask == self.mask).then(|| (ix.short_name(e), Field::Name)),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Cand {
    entry: u32,
    tier: Tier,
    score: i32,
    rank: f32,
    field: Field,
}

/// The best hits seen so far, at most `limit`.
#[derive(Clone, Debug)]
pub struct TopHits {
    limit: usize,
    hits: Vec<Cand>,
    /// Index in `hits` of the worst kept hit, when full.
    worst: usize,
    /// Full, and the worst kept hit is a prefix or exact match.
    prefix_only: bool,
}

fn text_of<'a>(ix: &'a NameIndex, c: &Cand) -> &'a [u8] {
    match c.field {
        Field::Name => ix.short_name(c.entry as usize),
        Field::Path | Field::Qualified => ix.full_text(c.entry as usize),
    }
}

/// `Greater` when `a` ranks before `b`.
fn better(ix: &NameIndex, a: &Cand, b: &Cand) -> Ordering {
    a.tier
        .cmp(&b.tier)
        .then(a.rank.total_cmp(&b.rank))
        .then(a.score.cmp(&b.score))
        .then_with(|| text_of(ix, b).cmp(text_of(ix, a)))
        .then_with(|| ix.id(b.entry as usize).0.cmp(&ix.id(a.entry as usize).0))
}

impl TopHits {
    pub fn new(limit: usize) -> TopHits {
        TopHits {
            limit,
            hits: Vec::with_capacity(limit.min(4096)),
            worst: 0,
            prefix_only: false,
        }
    }

    pub fn len(&self) -> usize {
        self.hits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }

    fn full(&self) -> bool {
        self.hits.len() >= self.limit
    }

    fn worst(&self) -> Option<&Cand> {
        self.full().then(|| &self.hits[self.worst])
    }

    /// Whether a hit of `tier` and `rank` could be kept. On a tie with the
    /// worst kept hit, `bound` (an upper bound of the score, if given)
    /// must reach the worst hit's score.
    fn could_take(&self, tier: Tier, rank: f32, bound: Option<impl FnOnce() -> i32>) -> bool {
        let Some(w) = self.worst() else {
            return true;
        };
        match tier.cmp(&w.tier).then(rank.total_cmp(&w.rank)) {
            Ordering::Greater => true,
            Ordering::Less => false,
            Ordering::Equal => bound.is_none_or(|b| b() >= w.score),
        }
    }

    fn find_worst(&mut self, ix: &NameIndex) {
        let mut w = 0;
        for i in 1..self.hits.len() {
            if better(ix, &self.hits[i], &self.hits[w]) == Ordering::Less {
                w = i;
            }
        }
        self.worst = w;
        self.prefix_only = self.hits[w].tier >= Tier::Prefix;
    }

    fn offer(&mut self, ix: &NameIndex, c: Cand) {
        if self.limit == 0 {
            return;
        }
        if !self.full() {
            self.hits.push(c);
            if self.full() {
                self.find_worst(ix);
            }
            return;
        }
        if better(ix, &c, &self.hits[self.worst]) == Ordering::Greater {
            self.hits[self.worst] = c;
            self.find_worst(ix);
        }
    }

    /// Add the hits of another range of the same index and query.
    pub fn merge(&mut self, ix: &NameIndex, other: TopHits) {
        for c in other.hits {
            self.offer(ix, c);
        }
    }
}

/// Search `range` of the index's entries into `top`.
pub fn search_range(ix: &NameIndex, q: &Query, range: Range<usize>, top: &mut TopHits) {
    if q.refused || top.limit == 0 {
        return;
    }
    let end = range.end.min(ix.len());
    let range = range.start.min(end)..end;
    let mut scratch = matcher::Scratch::default();
    let letters = (q.mask & LETTERS) << FULL_SHIFT;
    // Bits every entry the query can match has; `target` checks exactly.
    let need = match q.mode {
        Mode::Empty => 0,
        Mode::Name => q.mask,
        Mode::Path | Mode::Qualified => letters,
    };
    let first = q.folded.first().copied().unwrap_or(0);
    let by_name = q.mode == Mode::Name;
    let qlen = q.raw.len();
    let short = qlen <= SHORT_QUERY;
    let first_start = index::start_bit(first);
    let start = range.start;
    for (k, &mk) in ix.mask[range].iter().enumerate() {
        if mk & need != need {
            continue;
        }
        let e = start + k;
        // By the columns alone: once only prefix or exact hits can be kept,
        // a name must start with the query's first byte; a short query
        // that is not a prefix must have its first byte start a word.
        if by_name
            && ix.first[e] != first
            && (top.prefix_only || (short && ix.starts[e] & first_start == 0))
        {
            continue;
        }
        if !ix.is_live(e) {
            continue;
        }
        let Some((text, field)) = q.target(ix, e) else {
            continue;
        };
        let rank = ix.rank(e);
        if q.mode == Mode::Empty {
            if top.worst().is_some_and(|w| rank < w.rank) {
                continue;
            }
            let c = Cand {
                entry: e as u32,
                tier: Tier::Other,
                score: 0,
                rank,
                field,
            };
            top.offer(ix, c);
            continue;
        }
        let tlen = text.len();
        let bound = || matcher::length_bound(qlen, tlen);
        // Whether the text may start with the query's first byte, by the
        // columns alone: a text that cannot is never read for the prefix.
        let maybe_prefix = match field {
            Field::Name => ix.first[e] == first,
            Field::Path | Field::Qualified => ix.may_lead_with(e, first),
        };
        if maybe_prefix {
            // The best this entry can be. Below the worst kept hit, it is
            // out whatever else it matches.
            let tier = if tlen == qlen {
                Tier::Exact
            } else {
                Tier::Prefix
            };
            if !top.could_take(tier, rank, Some(bound)) {
                continue;
            }
        }
        let prefix = maybe_prefix && matcher::is_prefix(&q.folded, text);
        // Not a prefix: word-start at best, and only if the query's first
        // byte starts a word of the name.
        let can_start = match field {
            Field::Name => ix.starts[e] & first_start != 0,
            Field::Path | Field::Qualified => ix.full_starts[e] & first_start != 0,
        };
        if !prefix && short && !can_start {
            continue;
        }
        let m = if prefix {
            matcher::prefix_match(&q.raw, text)
        } else {
            // At best word-start: skip unless that could still be kept.
            let best = if can_start {
                Tier::WordStart
            } else {
                Tier::Other
            };
            if !top.could_take(best, rank, Some(bound)) || !matcher::is_subsequence(&q.folded, text)
            {
                continue;
            }
            if let Some(tier) = matcher::word_start_tier(&q.folded, text)
                && ((short && tier == Tier::Other)
                    || !top.could_take(tier, rank, Some(|| matcher::score_bound(qlen, text))))
            {
                continue;
            }
            match matcher::match_with(&mut scratch, &q.raw, &q.folded, text) {
                Some(m) if !(short && m.tier == Tier::Other) => m,
                _ => continue,
            }
        };
        top.offer(
            ix,
            Cand {
                entry: e as u32,
                tier: m.tier,
                score: m.score,
                rank,
                field,
            },
        );
    }
}

/// The hits of `top` in final order, with highlight positions.
pub fn finish(ix: &NameIndex, q: &Query, top: TopHits) -> Vec<NameHit> {
    let mut hits = top.hits;
    hits.sort_by(|a, b| better(ix, b, a));
    hits.into_iter()
        .map(|c| {
            let e = c.entry as usize;
            NameHit {
                node: ix.id(e),
                kind: ix.kind(e).node_kind(),
                tier: c.tier,
                score: c.score as f32,
                rank: c.rank,
                field: c.field,
                matched: matcher::match_positions(&q.raw, &q.folded, text_of(ix, &c), MAX_MATCHED),
                entry: c.entry,
            }
        })
        .collect()
}

/// The best `limit` files and symbols for `query`, best first. See the
/// module docs for what matches and the order.
pub fn search_names(ix: &NameIndex, query: &str, limit: usize, opts: SearchOpts) -> Vec<NameHit> {
    let q = Query::new(query, opts);
    let mut top = TopHits::new(limit);
    search_range(ix, &q, 0..ix.len(), &mut top);
    finish(ix, &q, top)
}
