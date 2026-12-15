//! The full-text index (decision 0029, story #315): writes and the ranked
//! query over `text_index`, a contentless FTS5 table with `detail=column`
//! holding one row per symbol, and per file for the words outside its
//! symbols. A row's rowid is the node's number in the store (story #385),
//! dense: FTS5 delta-encodes rowids, and random 64-bit node ids made the
//! table about three times larger. Whether a node has a row is read from
//! `text_index_docsize`, which holds one row per rowid.
//!
//! **Ranking.** FTS5's `bm25()` returns 0 for every row of a contentless
//! `detail=column` table (it needs token positions the table does not
//! keep), so [`Store::search_text`] computes BM25 itself from what the table
//! does expose: which columns of a row hold a word (column-filtered
//! queries), how many rows hold a word in each column (an `fts5vocab`
//! table), the row count and mean column lengths (the FTS5 averages
//! record) and each row's column lengths (`text_index_docsize`). The table
//! keeps no counts within a row, so every present word counts once.
//!
//! **Safety.** Repository text goes in only as bound parameters. A query is
//! built from the user's words, each quoted as an FTS5 string, so nothing
//! the user types is read as FTS5 syntax (`OR`, `NEAR`, `*`, `"`, `:`).

use std::collections::HashMap;

use atlas_core::text::{MAX_WORD_BYTES, keep, lower, sub_words};
use atlas_core::{NodeId, Result};
use rusqlite::params;

use crate::db_err;
use crate::store::Store;
use crate::text_shadow::{averages, lengths};
use crate::write::WriteTx;

/// Columns of `text_index`, as a set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Columns(pub u8);

impl Columns {
    pub const NONE: Columns = Columns(0);
    pub const IDENT: Columns = Columns(1);
    pub const COMMENT: Columns = Columns(2);
    pub const STRING: Columns = Columns(4);
    pub const ALL: Columns = Columns(7);

    pub fn contains(self, other: Columns) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn union(self, other: Columns) -> Columns {
        Columns(self.0 | other.0)
    }

    fn each(self) -> impl Iterator<Item = usize> {
        (0..3).filter(move |c| self.0 & (1 << c) != 0)
    }
}

/// Column names in table order.
const NAMES: [&str; 3] = ["ident", "comment", "string"];

/// Weight of a word found in each column: a name in the code counts four
/// times a word in a comment or a string.
pub const WEIGHTS: [f64; 3] = [4.0, 1.0, 1.0];
/// BM25 term saturation and length normalisation.
pub const K1: f64 = 1.2;
pub const B: f64 = 0.75;
/// Words of a query beyond this many are ignored.
pub const MAX_QUERY_WORDS: usize = 16;
/// Candidates whose row lengths are read for the final order: at least
/// this many, and at least [`RERANK_PER_HIT`] per hit asked for.
pub const RERANK_MIN: usize = 256;
pub const RERANK_PER_HIT: usize = 8;

/// A ranked text query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextQuery {
    /// The user's words. Every word must be found in the row, in any of
    /// `columns` (or, with `any`, at least one). Punctuation separates
    /// words and is never syntax, but for a `*` right after a word, which
    /// makes it a prefix (`conn*` finds `connection`).
    pub text: String,
    /// Most hits returned.
    pub limit: u32,
    /// Columns searched; [`Columns::ALL`] for every one.
    pub columns: Columns,
    /// A row needs only one of the words: for a list of related words (a
    /// topic). Rows with more of them, and rarer ones, rank higher.
    pub any: bool,
    /// The last word is also a prefix, for search as you type.
    pub prefix_last: bool,
}

impl TextQuery {
    pub fn new(text: impl Into<String>, limit: u32) -> TextQuery {
        TextQuery {
            text: text.into(),
            limit,
            columns: Columns::ALL,
            any: false,
            prefix_last: false,
        }
    }
}

/// One row found: a symbol, or a file for its words outside symbols.
#[derive(Clone, Debug, PartialEq)]
pub struct TextHit {
    pub node: NodeId,
    /// BM25 score: higher is better; only comparable within one query.
    pub score: f64,
    /// The columns holding at least one of the query's words.
    pub columns: Columns,
    /// Matching lines, 1-based, filled by a caller that reads the file
    /// (`atlas-index`); empty from [`Store::search_text`].
    pub lines: Vec<u32>,
    /// How many distinct lines match in this hit, those in `lines` included:
    /// for a symbol hit the lines inside the symbol's own range (without
    /// the symbols nested in it), for a file hit the lines of the file
    /// outside its symbols. Filled with `lines`, 0 from [`Store::search_text`].
    pub matching_lines: u32,
}

/// One word of a query: the word, and when written in camel case or with
/// digits, its sub-words, any row holding all of which also matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    pub word: String,
    pub parts: Vec<String>,
    /// The word (and its last part) is a prefix.
    pub prefix: bool,
    /// For a prefix, the indexed words it stands for (the most frequent
    /// [`MAX_PREFIX_WORDS`]), of the word and of its last part; empty
    /// until the store fills them, and then FTS5's own `*` is used.
    pub word_alts: Vec<String>,
    pub last_alts: Vec<String>,
}

/// Words a prefix stands for at most: FTS5 expands a prefix by scanning
/// every word that has it, in each of the per-column queries of a search
/// (linux: up to 117 ms for `driver pro`), so a prefix is expanded once
/// from the vocabulary to its most frequent words instead. Eight, not 32:
/// typed-prefix queries on linux p95 32 ms against 41 ms (story #315).
pub const MAX_PREFIX_WORDS: usize = 8;

fn piece(word: &str, alts: &[String], prefix: bool) -> String {
    match (prefix, alts.len()) {
        (false, _) => quote(word),
        (true, 0) => format!("{} *", quote(word)),
        (true, 1) => quote(&alts[0]),
        (true, _) => {
            let a: Vec<String> = alts.iter().map(|w| quote(w)).collect();
            format!("({})", a.join(" OR "))
        }
    }
}

impl Term {
    fn expression(&self) -> String {
        let whole = piece(&self.word, &self.word_alts, self.prefix);
        if self.parts.is_empty() {
            whole
        } else {
            let last = self.parts.len() - 1;
            let parts: Vec<String> = self
                .parts
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if i == last {
                        piece(p, &self.last_alts, self.prefix)
                    } else {
                        quote(p)
                    }
                })
                .collect();
            format!("({whole} OR ({}))", parts.join(" AND "))
        }
    }
}

fn quote(word: &str) -> String {
    // Words are alphanumeric, so this never fires; kept so a change to the
    // tokenizer cannot open a hole.
    format!("\"{}\"", word.replace('"', "\"\""))
}

/// The words of `text` as written, each with whether a `*` follows it.
fn words_of(text: &str) -> Vec<(&str, bool)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        let inside = i < text.len() && c.is_alphanumeric();
        match (start, inside) {
            (None, true) => start = Some(i),
            (Some(s), false) => {
                out.push((&text[s..i], c == '*'));
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// The terms of a query, lower-cased, de-duplicated, in order. `None` when
/// a word is longer than any indexed word, so nothing can match. With
/// `prefix_last`, the last word is a prefix as if a `*` followed it.
pub fn terms(text: &str, prefix_last: bool) -> Option<Vec<Term>> {
    let mut words = words_of(text);
    if prefix_last && let Some(w) = words.last_mut() {
        w.1 = true;
    }
    let mut out: Vec<Term> = Vec::new();
    for (tok, prefix) in words {
        let word = lower(tok);
        if word.len() > MAX_WORD_BYTES {
            return None;
        }
        if !keep(&word) || out.iter().any(|t| t.word == word && t.prefix == prefix) {
            continue;
        }
        let mut parts = Vec::new();
        sub_words(tok, |w| {
            let w = lower(w);
            if keep(&w) && !parts.contains(&w) {
                parts.push(w);
            }
        });
        if parts.len() < 2 {
            parts.clear();
        }
        out.push(Term {
            word,
            parts,
            prefix,
            word_alts: Vec::new(),
            last_alts: Vec::new(),
        });
        if out.len() == MAX_QUERY_WORDS {
            break;
        }
    }
    Some(out)
}

/// The FTS5 expression for `terms` in `columns`: every term in one of
/// them, or with `any` at least one term.
pub fn match_expression(terms: &[Term], columns: Columns, any: bool) -> String {
    let all: Vec<String> = terms.iter().map(Term::expression).collect();
    let join = if any { " OR " } else { " AND " };
    format!("{}: ({})", filter(columns), all.join(join))
}

fn filter(columns: Columns) -> String {
    let names: Vec<&str> = columns.each().map(|c| NAMES[c]).collect();
    format!("{{{}}}", names.join(" "))
}

impl WriteTx<'_> {
    /// Delete the rows of the nodes in `old`, then insert `rows` (node,
    /// ident, comment, string). A node keeps one row: a row given for a node
    /// that has one replaces it. Every node of `rows` must be stored (write
    /// the nodes first); a node of `old` that is not stored has no row.
    pub fn replace_text(
        &mut self,
        rows: &[(NodeId, &str, &str, &str)],
        old: &[NodeId],
    ) -> Result<()> {
        let mut gone = Vec::with_capacity(old.len());
        for id in old {
            if let Some(n) = self.num_opt(*id)? {
                gone.push(n);
            }
        }
        self.delete_text_rows(&gone)?;
        let tx = self.tx;
        let mut ins = tx
            .prepare_cached(
                "INSERT INTO text_index (rowid, ident, comment, string) VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(db_err)?;
        let mut nums = Vec::with_capacity(rows.len());
        for (id, ..) in rows {
            nums.push(self.num(*id, "text row node")?);
        }
        // A node keeps one row: one written again without its old row in
        // `old` replaces it, rather than leaving postings no delete reaches.
        self.delete_text_rows(&nums)?;
        for (row, (_, i, c, s)) in nums.into_iter().zip(rows) {
            ins.execute(params![row, i, c, s]).map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete the rows numbered `rows` that exist (FTS5 must not be told to
    /// delete a row it does not hold).
    fn delete_text_rows(&mut self, rows: &[i64]) -> Result<()> {
        let mut has = self
            .tx
            .prepare_cached("SELECT 1 FROM text_index_docsize WHERE id = ?1")
            .map_err(db_err)?;
        let mut del = self
            .tx
            .prepare_cached("DELETE FROM text_index WHERE rowid = ?1")
            .map_err(db_err)?;
        for r in rows {
            if has.exists([r]).map_err(db_err)? {
                del.execute([r]).map_err(db_err)?;
            }
        }
        Ok(())
    }

    /// Delete the rows of each file in `files` and of every node the store
    /// lists as owned by it (`node.file`). Run before the nodes go.
    pub fn delete_text_of_files(&mut self, files: &[NodeId]) -> Result<()> {
        let mut gone = Vec::new();
        for f in files {
            let Some(n) = self.num_opt(*f)? else {
                continue;
            };
            gone.push(n);
            let mut st = self
                .tx
                .prepare_cached("SELECT id FROM node WHERE file = ?1 AND id != ?1")
                .map_err(db_err)?;
            let rows = st.query_map([n], |r| r.get::<_, i64>(0)).map_err(db_err)?;
            for r in rows {
                gone.push(r.map_err(db_err)?);
            }
        }
        self.delete_text_rows(&gone)
    }

    /// Empty the table.
    pub fn clear_text(&mut self) -> Result<()> {
        self.tx
            .execute_batch("INSERT INTO text_index (text_index) VALUES ('delete-all');")
            .map_err(db_err)
    }
}

/// One candidate row while ranking.
struct Cand {
    /// Per column, the sum of the IDF of the terms found there.
    idf: [f64; 3],
    columns: Columns,
}

impl Store {
    /// Rows of the table.
    pub fn text_rows(&self) -> Result<u64> {
        self.conn
            .query_row("SELECT count(*) FROM text_index_docsize", [], |r| {
                r.get::<_, i64>(0)
            })
            .map(|n| n.max(0) as u64)
            .map_err(db_err)
    }

    /// Merge the table's segments into one (FTS5 `optimize`): faster
    /// queries on a large table. The pages of the old segments stay in the
    /// file as free pages. Run at the end of a cold index.
    pub fn optimize_text(&mut self) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO text_index (text_index) VALUES ('optimize')",
                [],
            )
            .map_err(db_err)?;
        Ok(())
    }

    fn vocab_ready(&self) -> Result<()> {
        self.conn
            .execute_batch(
                "CREATE VIRTUAL TABLE IF NOT EXISTS temp.atlas_text_vocab \
                 USING fts5vocab(main, text_index, col);",
            )
            .map_err(db_err)
    }

    /// Rows holding `word`, per column; for a prefix, the most rows any
    /// one word with it is in (a lower bound).
    fn doc_freq(&self, word: &str, prefix: bool) -> Result<[u64; 3]> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT col, max(doc) FROM temp.atlas_text_vocab \
                 WHERE term >= ?1 AND term <= ?2 GROUP BY col",
            )
            .map_err(db_err)?;
        let high = if prefix {
            format!("{word}\u{10FFFF}")
        } else {
            word.to_owned()
        };
        let mut out = [0u64; 3];
        let rows = st
            .query_map([word, high.as_str()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(db_err)?;
        for r in rows {
            let (col, n) = r.map_err(db_err)?;
            if let Some(c) = NAMES.iter().position(|x| *x == col) {
                out[c] = n.max(0) as u64;
            }
        }
        Ok(out)
    }

    /// The most frequent indexed words starting with `prefix`, at most
    /// [`MAX_PREFIX_WORDS`], most rows first.
    fn completions(&self, prefix: &str) -> Result<Vec<String>> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT term FROM temp.atlas_text_vocab WHERE term >= ?1 AND term <= ?2 \
                 GROUP BY term ORDER BY sum(doc) DESC, term LIMIT ?3",
            )
            .map_err(db_err)?;
        let high = format!("{prefix}\u{10FFFF}");
        let rows = st
            .query_map(
                rusqlite::params![prefix, high, MAX_PREFIX_WORDS as i64],
                |r| r.get::<_, String>(0),
            )
            .map_err(db_err)?;
        rows.map(|r| r.map_err(db_err)).collect()
    }

    /// Whether FTS5 accepts `expr`. A word Rust calls alphanumeric that
    /// `unicode61` splits (some combining marks) would turn into a phrase,
    /// which `detail=column` refuses.
    /// Other errors (a busy or broken database) are errors.
    fn accepts(&self, expr: &str) -> Result<bool> {
        let r = self
            .conn
            .prepare_cached("SELECT rowid FROM text_index WHERE text_index MATCH ?1 LIMIT 1")
            .and_then(|mut s| s.query_row([expr], |_| Ok(())).or_else(no_rows));
        match r {
            Ok(()) => Ok(true),
            Err(rusqlite::Error::SqliteFailure(_, Some(m))) if m.starts_with("fts5:") => Ok(false),
            Err(e) => Err(db_err(e)),
        }
    }

    /// The best rows for `q`, best first; ties by node id (signed, as
    /// stored). Lines are left empty. An empty or unmatched query gives no
    /// hits; nothing the user types is an error.
    pub fn search_text(&self, q: &TextQuery) -> Result<Vec<TextHit>> {
        let columns = Columns(q.columns.0 & Columns::ALL.0);
        if q.limit == 0 || columns == Columns::NONE {
            return Ok(Vec::new());
        }
        let Some(mut terms) = terms(&q.text, q.prefix_last) else {
            return Ok(Vec::new());
        };
        let mut kept = Vec::with_capacity(terms.len());
        for t in terms {
            let expr = match_expression(std::slice::from_ref(&t), Columns::ALL, false);
            if t.word.is_ascii() || self.accepts(&expr)? {
                kept.push(t);
            }
        }
        terms = kept;
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        // Without a readable averages record, rank without row lengths
        // rather than fail (the record is FTS5's own format).
        let (n, totals) = match averages(self)? {
            Some(a) => (a.0, Some(a.1)),
            None => (self.text_rows()?, None),
        };
        if n == 0 {
            return Ok(Vec::new());
        }
        self.vocab_ready()?;
        for t in terms.iter_mut().filter(|t| t.prefix) {
            t.word_alts = self.completions(&t.word)?;
            if let Some(p) = t.parts.last() {
                t.last_alts = self.completions(p)?;
            }
        }
        let all = match_expression(&terms, columns, q.any);

        let mut cands: HashMap<i64, Cand> = HashMap::new();
        let mut st = self
            .conn
            .prepare_cached("SELECT rowid FROM text_index WHERE text_index MATCH ?1")
            .map_err(db_err)?;
        for t in &terms {
            let mut idf = self.term_idf(t, n)?;
            for c in columns.each() {
                let expr = if terms.len() == 1 || q.any {
                    format!("{{{}}}: ({})", NAMES[c], t.expression())
                } else {
                    format!("{{{}}}: ({}) AND {all}", NAMES[c], t.expression())
                };
                let found: Vec<i64> = st
                    .query_map([expr.as_str()], |r| r.get::<_, i64>(0))
                    .map_err(db_err)?
                    .collect::<std::result::Result<_, _>>()
                    .map_err(db_err)?;
                // The vocabulary holds words as unicode61 folds them
                // (`cafe` for `café`): a word it does not know but that
                // matched takes its matches here as the frequency.
                if idf[c].is_nan() {
                    idf[c] = idf_of(found.len() as u64, n);
                }
                for id in found {
                    let e = cands.entry(id).or_insert(Cand {
                        idf: [0.0; 3],
                        columns: Columns::NONE,
                    });
                    e.idf[c] += idf[c];
                    e.columns = e.columns.union(Columns(1 << c));
                }
            }
        }

        // First order: as if every row had the mean length.
        // At the mean length BM25's length factor is 1.
        let mut first: Vec<(f64, i64)> = cands
            .iter()
            .map(|(id, c)| ((0..3).map(|k| WEIGHTS[k] * c.idf[k]).sum(), *id))
            .collect();
        first.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let keep_n = (q.limit as usize)
            .saturating_mul(RERANK_PER_HIT)
            .max(RERANK_MIN);
        first.truncate(keep_n);

        // Final order: with each row's own column lengths.
        let avg: Option<Vec<f64>> = totals.map(|totals| {
            totals
                .iter()
                .map(|t| (*t as f64 / n as f64).max(1.0))
                .collect()
        });
        let mut size = self
            .conn
            .prepare_cached(
                "SELECT d.sz, n.hash FROM node n \
                 LEFT JOIN text_index_docsize d ON d.id = n.id WHERE n.id = ?1",
            )
            .map_err(db_err)?;
        let mut hits = Vec::with_capacity(first.len());
        for (_, id) in first {
            let found: Option<(Option<Vec<u8>>, i64)> = size
                .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
                .map(Some)
                .or_else(|e| no_rows(e).map(|()| None))
                .map_err(db_err)?;
            // A row whose node is gone cannot be shown (never written so).
            let Some((sz, node)) = found else { continue };
            // A row whose length is unknown counts as of mean length.
            let len = sz.as_deref().and_then(lengths);
            let c = &cands[&id];
            let score: f64 = (0..3)
                .map(|k| {
                    let norm = match (&len, &avg) {
                        (Some(len), Some(avg)) => 1.0 - B + B * len[k] as f64 / avg[k],
                        _ => 1.0,
                    };
                    WEIGHTS[k] * c.idf[k] * (K1 + 1.0) / (1.0 + K1 * norm)
                })
                .sum();
            hits.push(TextHit {
                node: NodeId::from_i64(node),
                score,
                columns: c.columns,
                lines: Vec::new(),
                matching_lines: 0,
            });
        }
        hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(a.node.as_i64().cmp(&b.node.as_i64()))
        });
        hits.truncate(q.limit as usize);
        Ok(hits)
    }

    /// IDF of a term per column (BM25's, floored at a small positive
    /// value). A term found only through its sub-words takes the IDF of the
    /// rarest of them.
    fn term_idf(&self, t: &Term, n: u64) -> Result<[f64; 3]> {
        let mut df = self.doc_freq(&t.word, t.prefix)?;
        if !t.parts.is_empty() {
            let mut rarest = [u64::MAX; 3];
            let last = t.parts.len() - 1;
            for (i, p) in t.parts.iter().enumerate() {
                let d = self.doc_freq(p, t.prefix && i == last)?;
                for c in 0..3 {
                    rarest[c] = rarest[c].min(d[c]);
                }
            }
            for c in 0..3 {
                if df[c] == 0 && rarest[c] != u64::MAX {
                    df[c] = rarest[c];
                }
            }
        }
        // NaN: unknown to the vocabulary (see `search_text`).
        Ok(df.map(|d| if d == 0 { f64::NAN } else { idf_of(d, n) }))
    }
}

/// BM25's IDF, floored at a small positive value.
fn idf_of(df: u64, n: u64) -> f64 {
    let (d, n) = ((df as f64).min(n as f64), n as f64);
    ((n - d + 0.5) / (d + 0.5)).ln().max(1e-6)
}

fn no_rows(e: rusqlite::Error) -> std::result::Result<(), rusqlite::Error> {
    match e {
        rusqlite::Error::QueryReturnedNoRows => Ok(()),
        e => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_quote_every_word() {
        let t = terms("parseJson OR \"x\" NEAR(a b) *", false).unwrap();
        let words: Vec<&str> = t.iter().map(|t| t.word.as_str()).collect();
        assert_eq!(words, ["parsejson", "or", "near"]);
        assert_eq!(t[0].parts, ["parse", "json"]);
        assert_eq!(
            match_expression(&t, Columns::ALL, false),
            "{ident comment string}: ((\"parsejson\" OR (\"parse\" AND \"json\")) AND \"or\" AND \"near\")"
        );
        assert_eq!(terms(&"a".repeat(65), false), None);
        assert!(terms("\0 * \" :", false).unwrap().is_empty());
        // A `*` right after a word makes it a prefix; so does `prefix_last`.
        let t = terms("conn* data *x", false).unwrap();
        assert_eq!(
            match_expression(&t, Columns::IDENT, true),
            "{ident}: (\"conn\" * OR \"data\")"
        );
        let t = terms("open parseJs", true).unwrap();
        assert_eq!(
            match_expression(&t, Columns::ALL, false),
            "{ident comment string}: (\"open\" AND (\"parsejs\" * OR (\"parse\" AND \"js\" *)))"
        );
    }
}
