//! Fuzzy subsequence matching of a query against one name.
//!
//! Works on bytes. Case is folded for ASCII letters only; every other byte,
//! including each byte of a multi-byte character, must match exactly. Names
//! are untrusted: nothing here assumes a byte offset is a character
//! boundary, and positions are byte offsets.
//!
//! **Tiers**, best first: [`Tier::Exact`] (the whole name, case folded),
//! [`Tier::Prefix`], [`Tier::WordStart`] (the query splits into runs that
//! each begin at a word start, as `hr` in `HttpResponse` or `getcon` in
//! `get_config`) and [`Tier::Other`] (any subsequence).
//!
//! **Score**, within a tier: each matched byte earns [`MATCH`], more at a
//! word start, more again for the first query byte at the very start, more
//! when it follows the previous match directly, and one point when its case
//! matches the query. Each skipped byte costs one point, and a skipped word
//! start costs [`SKIP_WORD`] more, before, between and after the matches,
//! so a name whose words are all used and a shorter name score higher.
//!
//! A word starts at position 0, after a byte that is not a letter, digit or
//! non-ASCII byte (`_`, `-`, `.`, `/`, `:` and so on), at a lower-to-upper
//! case change, at the last capital of a run of capitals followed by a
//! lower-case letter (`S` in `HTTPServer`), and after a digit.
//!
//! The best alignment is found by dynamic programming over at most
//! [`DP_MAX_QUERY`] query bytes and [`DP_MAX_NAME`] name bytes; longer
//! inputs use the leftmost alignment, which may score lower, and never get
//! the word-start tier.

/// Match quality tier, best last so that `Ord` ranks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    Other = 0,
    WordStart = 1,
    Prefix = 2,
    Exact = 3,
}

pub const MATCH: i32 = 16;
pub const WORD_START: i32 = 12;
pub const FIRST_AT_START: i32 = 4;
pub const CONTIGUOUS: i32 = 4;
pub const CASE: i32 = 1;
pub const SKIP: i32 = 1;
pub const SKIP_WORD: i32 = 8;

pub const DP_MAX_QUERY: usize = 64;
pub const DP_MAX_NAME: usize = 512;

const NEG: i32 = i32::MIN / 4;

/// ASCII lower case.
#[inline]
pub fn fold(b: u8) -> u8 {
    b.to_ascii_lowercase()
}

#[inline]
fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b >= 0x80
}

/// Whether a word starts at `p` in `s`.
#[inline]
pub fn word_start(s: &[u8], p: usize) -> bool {
    let b = s[p];
    if !is_word_byte(b) {
        return false;
    }
    if p == 0 {
        return true;
    }
    let a = s[p - 1];
    if !is_word_byte(a) {
        return true;
    }
    if a.is_ascii_lowercase() && b.is_ascii_uppercase() {
        return true;
    }
    if a.is_ascii_digit() && !b.is_ascii_digit() {
        return true;
    }
    a.is_ascii_uppercase()
        && b.is_ascii_uppercase()
        && s.get(p + 1).is_some_and(|c| c.is_ascii_lowercase())
}

#[inline]
fn skip_cost(ws: bool) -> i32 {
    if ws { SKIP + SKIP_WORD } else { SKIP }
}

/// Whether the folded query is a subsequence of `s` (folded on the fly).
#[inline]
pub fn is_subsequence(folded_query: &[u8], s: &[u8]) -> bool {
    if folded_query.len() > s.len() {
        return false;
    }
    let mut qi = 0;
    for &b in s {
        if qi == folded_query.len() {
            break;
        }
        if fold(b) == folded_query[qi] {
            qi += 1;
        }
    }
    qi == folded_query.len()
}

/// A match: tier and score.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub tier: Tier,
    pub score: i32,
}

/// Buffers reused between names, so scoring allocates nothing.
#[derive(Clone, Debug, Default)]
pub struct Scratch {
    prev: Vec<i32>,
    cur: Vec<i32>,
    prev_w: Vec<bool>,
    cur_w: Vec<bool>,
    ws: Vec<bool>,
    cost: Vec<i32>,
    table: Vec<i32>,
}

/// Match `query` (as typed; `folded` is its ASCII lower case) against
/// `name`. `None` when the query is empty or not a subsequence of the name.
pub fn match_name(query: &[u8], folded: &[u8], name: &[u8]) -> Option<Match> {
    match_with(&mut Scratch::default(), query, folded, name)
}

/// [`match_name`] with reused buffers.
pub fn match_with(s: &mut Scratch, query: &[u8], folded: &[u8], name: &[u8]) -> Option<Match> {
    if query.is_empty() || !is_subsequence(folded, name) {
        return None;
    }
    if is_prefix(folded, name) {
        return Some(prefix_match(query, name));
    }
    if query.len() <= DP_MAX_QUERY && name.len() <= DP_MAX_NAME {
        dp(s, query, folded, name, None)
    } else {
        let pos = leftmost(folded, name)?;
        Some(Match {
            tier: Tier::Other,
            score: score_of(query, name, &pos),
        })
    }
}

/// The byte positions of the alignment [`match_name`] scored, capped at
/// `cap` positions.
pub fn match_positions(query: &[u8], folded: &[u8], name: &[u8], cap: usize) -> Vec<u32> {
    let mut pos = if query.is_empty() || !is_subsequence(folded, name) {
        Vec::new()
    } else if is_prefix(folded, name) {
        (0..query.len() as u32).collect()
    } else if query.len() <= DP_MAX_QUERY && name.len() <= DP_MAX_NAME {
        let mut out = Vec::new();
        dp(&mut Scratch::default(), query, folded, name, Some(&mut out));
        out
    } else {
        leftmost(folded, name).unwrap_or_default()
    };
    pos.truncate(cap);
    pos
}

/// Whether `name` starts with the folded query, case folded.
#[inline]
pub fn is_prefix(folded: &[u8], name: &[u8]) -> bool {
    name.len() >= folded.len() && name.iter().zip(folded).all(|(a, b)| fold(*a) == *b)
}

/// The match of a name that [`is_prefix`] accepts.
pub fn prefix_match(query: &[u8], name: &[u8]) -> Match {
    let tier = if name.len() == query.len() {
        Tier::Exact
    } else {
        Tier::Prefix
    };
    Match {
        tier,
        score: score_iter(query, name, 0..query.len()),
    }
}

fn leftmost(folded: &[u8], name: &[u8]) -> Option<Vec<u32>> {
    let mut out = Vec::with_capacity(folded.len());
    let mut qi = 0;
    for (j, &b) in name.iter().enumerate() {
        if qi < folded.len() && fold(b) == folded[qi] {
            out.push(j as u32);
            qi += 1;
        }
    }
    (qi == folded.len()).then_some(out)
}

/// The score of one alignment, by the rules in the module docs.
pub fn score_of(query: &[u8], name: &[u8], pos: &[u32]) -> i32 {
    score_iter(query, name, pos.iter().map(|p| *p as usize))
}

fn score_iter(query: &[u8], name: &[u8], pos: impl Iterator<Item = usize>) -> i32 {
    let mut score = 0i32;
    let mut next = 0usize;
    for (i, p) in pos.enumerate() {
        for k in next..p {
            score -= skip_cost(word_start(name, k));
        }
        score += MATCH;
        if word_start(name, p) {
            score += WORD_START;
        }
        if i == 0 && p == 0 {
            score += FIRST_AT_START;
        }
        if i > 0 && p == next {
            score += CONTIGUOUS;
        }
        if name[p] == query[i] {
            score += CASE;
        }
        next = p + 1;
    }
    for k in next..name.len() {
        score -= skip_cost(word_start(name, k));
    }
    score
}

/// An upper bound of the score any alignment of `m` query bytes can reach
/// in `name`: every match gets every bonus, and only the bytes and word
/// starts that must be skipped cost.
pub fn score_bound(m: usize, name: &[u8]) -> i32 {
    let m = m as i32;
    let n = name.len() as i32;
    let words = (0..name.len()).filter(|j| word_start(name, *j)).count() as i32;
    (MATCH + WORD_START + CASE) * m + FIRST_AT_START + CONTIGUOUS * (m - 1).max(0)
        - (n - m).max(0) * SKIP
        - (words - m).max(0) * SKIP_WORD
}

/// [`score_bound`] from lengths alone (looser; no pass over the name).
#[inline]
pub fn length_bound(m: usize, n: usize) -> i32 {
    let (m, n) = (m as i32, n as i32);
    (MATCH + WORD_START + CASE) * m + FIRST_AT_START + CONTIGUOUS * (m - 1).max(0)
        - (n - m).max(0) * SKIP
}

/// The tier of a name that matches but is not a prefix, by bit masks:
/// `Some` for names of at most 64 bytes, else `None` (score it to know).
pub fn word_start_tier(folded: &[u8], name: &[u8]) -> Option<Tier> {
    let n = name.len();
    if n > 64 || folded.is_empty() {
        return None;
    }
    let mut ws = 0u64;
    for j in 0..n {
        if word_start(name, j) {
            ws |= 1 << j;
        }
    }
    let mut x = 0u64;
    for (i, &c) in folded.iter().enumerate() {
        let mut eq = 0u64;
        for (j, &b) in name.iter().enumerate() {
            if fold(b) == c {
                eq |= 1 << j;
            }
        }
        x = if i == 0 {
            eq & ws
        } else {
            // Positions at least two after the first set one.
            let first = x.trailing_zeros();
            let after = if first + 2 >= 64 {
                0
            } else {
                !((1u64 << (first + 2)) - 1)
            };
            eq & ((x << 1) | (ws & after))
        };
        if x == 0 {
            return Some(Tier::Other);
        }
    }
    Some(Tier::WordStart)
}

/// The best alignment by dynamic programming. With `out`, also writes its
/// positions (this keeps the full table, so only for the final hits).
fn dp(
    s: &mut Scratch,
    query: &[u8],
    folded: &[u8],
    name: &[u8],
    out: Option<&mut Vec<u32>>,
) -> Option<Match> {
    let m = query.len();
    let n = name.len();
    let Scratch {
        prev,
        cur,
        prev_w,
        cur_w,
        ws,
        cost,
        table,
    } = s;
    ws.clear();
    cost.clear();
    for j in 0..n {
        let w = word_start(name, j);
        ws.push(w);
        cost.push(skip_cost(w));
    }
    for v in [&mut *prev, &mut *cur] {
        v.clear();
        v.resize(n, NEG);
    }
    for v in [&mut *prev_w, &mut *cur_w] {
        v.clear();
        v.resize(n, false);
    }
    let keep = out.is_some();
    if keep {
        table.clear();
        table.resize(m * n, NEG);
    }
    // Row i can only match at j in i..=n-m+i (room for the rest).
    for i in 0..m {
        let (lo, hi) = (i, n - m + i);
        // The next row reads index lo-1, which this row does not write.
        if lo >= 1 {
            cur[lo - 1] = NEG;
            cur_w[lo - 1] = false;
        }
        let mut lead = 0i32; // cost of the bytes before j, for row 0
        let mut gap = NEG; // best prev[j'] - cost(j'+1..j) over j' <= j-2
        let mut any_w = false; // prev_w[j'] for some j' <= j-2
        for j in lo..=hi {
            if i > 0 && j > lo {
                gap = gap.max(prev[j - 2]).saturating_sub(cost[j - 1]).max(NEG);
                any_w |= prev_w[j - 2];
            }
            if fold(name[j]) != folded[i] {
                cur[j] = NEG;
                cur_w[j] = false;
            } else {
                let b = MATCH
                    + if ws[j] { WORD_START } else { 0 }
                    + if name[j] == query[i] { CASE } else { 0 };
                if i == 0 {
                    cur[j] = b + if j == 0 { FIRST_AT_START } else { 0 } - lead;
                    cur_w[j] = ws[j];
                } else {
                    let contig = if prev[j - 1] > NEG {
                        prev[j - 1] + CONTIGUOUS
                    } else {
                        NEG
                    };
                    let best = contig.max(gap);
                    cur[j] = if best > NEG { best + b } else { NEG };
                    cur_w[j] = cur[j] > NEG && (prev_w[j - 1] || (ws[j] && any_w));
                }
            }
            lead += cost[j];
        }
        if keep {
            table[i * n + lo..=i * n + hi].copy_from_slice(&cur[lo..=hi]);
        }
        std::mem::swap(prev, cur);
        std::mem::swap(prev_w, cur_w);
    }
    // prev is now the last row, written at m-1..n.
    let mut best = NEG;
    let mut best_j = None;
    let mut trail = 0i32;
    let mut word = false;
    for j in (m - 1..n).rev() {
        if prev[j] > NEG {
            let s = prev[j] - trail;
            if s > best {
                best = s;
                best_j = Some(j);
            }
            word |= prev_w[j];
        }
        trail += cost[j];
    }
    let end = best_j?;
    if let Some(out) = out {
        out.clear();
        out.resize(m, 0);
        let mut j = end;
        for i in (0..m).rev() {
            out[i] = j as u32;
            if i == 0 {
                break;
            }
            let here = table[i * n + j];
            let b = MATCH
                + if ws[j] { WORD_START } else { 0 }
                + if name[j] == query[i] { CASE } else { 0 };
            let want = here - b;
            let row = &table[(i - 1) * n..i * n];
            if j >= 1 && row[j - 1] > NEG && row[j - 1] + CONTIGUOUS == want {
                j -= 1;
                continue;
            }
            // The gap predecessor: the j' <= j-2 whose value minus the
            // skipped cost equals `want`; the nearest one on ties.
            let mut skipped = cost[j - 1];
            let mut k = j - 1;
            let mut found = None;
            while k >= 1 {
                let jp = k - 1;
                if row[jp] > NEG && row[jp] - skipped == want {
                    found = Some(jp);
                    break;
                }
                skipped += cost[jp];
                k -= 1;
            }
            j = found.unwrap_or(j - 1);
        }
    }
    Some(Match {
        tier: if word { Tier::WordStart } else { Tier::Other },
        score: best,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(q: &str, name: &str) -> Option<Match> {
        let f = q.to_ascii_lowercase();
        match_name(q.as_bytes(), f.as_bytes(), name.as_bytes())
    }

    fn key(q: &str, name: &str) -> (Tier, i32) {
        let x = m(q, name).unwrap_or_else(|| panic!("{q} should match {name}"));
        (x.tier, x.score)
    }

    #[test]
    fn not_a_subsequence() {
        assert_eq!(m("xyz", "get_config"), None);
        assert_eq!(m("", "a"), None);
        assert_eq!(m("abc", "ab"), None);
        assert_eq!(m("ba", "ab"), None);
    }

    #[test]
    fn gcfg_prefers_get_config() {
        assert!(key("gcfg", "get_config") > key("gcfg", "gc_flag_reg"));
    }

    #[test]
    fn tiers_order() {
        assert_eq!(m("config", "config").unwrap().tier, Tier::Exact);
        assert_eq!(m("config", "Config").unwrap().tier, Tier::Exact);
        assert_eq!(m("conf", "config").unwrap().tier, Tier::Prefix);
        assert_eq!(m("gc", "get_config").unwrap().tier, Tier::WordStart);
        assert_eq!(m("hr", "HttpResponse").unwrap().tier, Tier::WordStart);
        assert_eq!(m("getcon", "get_config").unwrap().tier, Tier::WordStart);
        assert_eq!(m("serv", "HTTPServer").unwrap().tier, Tier::WordStart);
        assert_eq!(m("v2x", "parse_v2x").unwrap().tier, Tier::WordStart);
        assert_eq!(m("onfg", "config").unwrap().tier, Tier::Other);
        assert_eq!(m("gcfg", "get_config").unwrap().tier, Tier::Other);
        assert!(key("cfg", "cfg") > key("cfg", "cfg_x"));
        assert!(key("cfg", "cfg_x") > key("cfg", "my_cfg"));
        assert!(key("cfg", "my_cfg") > key("cfg", "conf_g"));
    }

    #[test]
    fn contiguous_beats_scattered() {
        assert!(key("ong", "xxongxx") > key("ong", "xoxnxgx"));
    }

    #[test]
    fn word_starts_beat_middles() {
        assert!(key("ab", "x_a_b") > key("ab", "xxaxb"));
    }

    #[test]
    fn case_match_breaks_ties() {
        assert!(key("Foo", "Foo") > key("Foo", "foo"));
        assert!(key("fb", "foo_bar") > key("FB", "foo_bar"));
    }

    #[test]
    fn shorter_names_win() {
        assert!(key("map", "map_a") > key("map", "map_ab"));
        assert!(key("rd", "read") > key("rd", "readx"));
    }

    #[test]
    fn non_ascii_is_exact_bytes() {
        // "é" is two bytes; É is a different two-byte sequence and not folded.
        assert_eq!(m("é", "café").unwrap().tier, Tier::Other);
        assert_eq!(m("caf", "café").unwrap().tier, Tier::Prefix);
        assert_eq!(m("CAFÉ", "café"), None);
        assert_eq!(m("CAFé", "café").unwrap().tier, Tier::Exact);
        let pos = match_positions("fé".as_bytes(), "fé".as_bytes(), "café".as_bytes(), 8);
        assert_eq!(pos, vec![2, 3, 4]);
    }

    #[test]
    fn invalid_utf8_names() {
        let name = b"ab\xff\xfecd";
        let x = match_name(b"ad", b"ad", name).unwrap();
        assert_eq!(x.tier, Tier::Other);
        assert_eq!(match_positions(b"ad", b"ad", name, 8), vec![0, 5]);
    }

    #[test]
    fn positions_follow_the_scored_alignment() {
        for (q, name) in [
            ("gcfg", "get_config"),
            ("hr", "HttpResponse"),
            ("ab", "aab_b"),
            ("ong", "longer"),
            ("srcma", "src/main.rs"),
            ("conf", "config"),
            ("xa", "xxxaxa_a"),
        ] {
            let f = q.to_ascii_lowercase();
            let pos = match_positions(q.as_bytes(), f.as_bytes(), name.as_bytes(), 64);
            assert_eq!(pos.len(), q.len());
            assert!(pos.windows(2).all(|w| w[0] < w[1]));
            for (i, p) in pos.iter().enumerate() {
                assert_eq!(fold(name.as_bytes()[*p as usize]), f.as_bytes()[i]);
            }
            assert_eq!(
                score_of(q.as_bytes(), name.as_bytes(), &pos),
                m(q, name).unwrap().score,
                "{q} {name}"
            );
        }
    }

    /// The bit-mask tier and the score bound agree with the scoring table
    /// on many generated names.
    #[test]
    fn fast_paths_agree_with_the_table() {
        let alphabet = b"abAB_c1.";
        let mut state = 12345u64;
        let mut next = |k: usize| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 33) as usize) % k
        };
        let mut checked = 0;
        for _ in 0..20_000 {
            let n = 1 + next(20);
            let name: Vec<u8> = (0..n).map(|_| alphabet[next(alphabet.len())]).collect();
            let m = 1 + next(4);
            let q: Vec<u8> = (0..m).map(|_| alphabet[next(alphabet.len())]).collect();
            let f = q.to_ascii_lowercase();
            let Some(x) = match_name(&q, &f, &name) else {
                continue;
            };
            assert!(x.score <= score_bound(m, &name), "{q:?} {name:?}");
            assert!(score_bound(m, &name) <= length_bound(m, name.len()));
            if !is_prefix(&f, &name) {
                assert_eq!(word_start_tier(&f, &name), Some(x.tier), "{q:?} {name:?}");
            }
            checked += 1;
        }
        assert!(checked > 1000);
    }

    #[test]
    fn long_inputs_fall_back_without_panic() {
        let name = "a_".repeat(2000);
        let q = "a".repeat(100);
        let x = m(&q, &name).unwrap();
        assert_eq!(x.tier, Tier::Other);
        let long_q = "z".repeat(10_000);
        assert_eq!(m(&long_q, &name), None);
        let pos = match_positions(q.as_bytes(), q.as_bytes(), name.as_bytes(), 64);
        assert_eq!(pos.len(), 64);
    }
}
