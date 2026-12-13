//! The full-text index (decision 0029, story #315): writes and the ranked
//! query over `text_index`, a contentless FTS5 table with `detail=column`
//! holding one row per symbol, and per file for the words outside its
//! symbols. A row's rowid is a `text_row` id, numbered densely, which maps
//! to the node: FTS5 delta-encodes rowids, and random 64-bit node ids made
//! the table about three times larger.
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

use atlas_core::text::{MAX_WORD_BYTES, keep, sub_words, tokens};
use atlas_core::{NodeId, Result};
use rusqlite::params;

use crate::db_err;
use crate::store::Store;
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
    /// `columns`; punctuation separates words and is never syntax.
    pub text: String,
    /// Most hits returned.
    pub limit: u32,
    /// Columns searched; [`Columns::ALL`] for every one.
    pub columns: Columns,
}

impl TextQuery {
    pub fn new(text: impl Into<String>, limit: u32) -> TextQuery {
        TextQuery {
            text: text.into(),
            limit,
            columns: Columns::ALL,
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
}

/// One word of a query: the word, and when written in camel case or with
/// digits, its sub-words, any row holding all of which also matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    pub word: String,
    pub parts: Vec<String>,
}

impl Term {
    fn expression(&self) -> String {
        if self.parts.is_empty() {
            quote(&self.word)
        } else {
            let parts: Vec<String> = self.parts.iter().map(|p| quote(p)).collect();
            format!("({} OR ({}))", quote(&self.word), parts.join(" AND "))
        }
    }
}

fn quote(word: &str) -> String {
    // Words are alphanumeric, so this never fires; kept so a change to the
    // tokenizer cannot open a hole.
    format!("\"{}\"", word.replace('"', "\"\""))
}

/// The terms of a query, lower-cased, de-duplicated, in order. `None` when
/// a word is longer than any indexed word, so nothing can match.
pub fn terms(text: &str) -> Option<Vec<Term>> {
    let mut out: Vec<Term> = Vec::new();
    for tok in tokens(text) {
        let word = tok.to_lowercase();
        if word.len() > MAX_WORD_BYTES {
            return None;
        }
        if !keep(&word) || out.iter().any(|t| t.word == word) {
            continue;
        }
        let mut parts = Vec::new();
        sub_words(tok, |w| {
            let w = w.to_lowercase();
            if keep(&w) && !parts.contains(&w) {
                parts.push(w);
            }
        });
        if parts.len() < 2 {
            parts.clear();
        }
        out.push(Term { word, parts });
        if out.len() == MAX_QUERY_WORDS {
            break;
        }
    }
    Some(out)
}

/// The FTS5 expression for `terms` in `columns`: every term in one of them.
pub fn match_expression(terms: &[Term], columns: Columns) -> String {
    let all: Vec<String> = terms.iter().map(Term::expression).collect();
    format!("{}: ({})", filter(columns), all.join(" AND "))
}

fn filter(columns: Columns) -> String {
    let names: Vec<&str> = columns.each().map(|c| NAMES[c]).collect();
    format!("{{{}}}", names.join(" "))
}

impl WriteTx<'_> {
    /// Delete the rows of the nodes in `old`, then insert `rows` (node,
    /// ident, comment, string). A node keeps one row: a node with a row
    /// that is not in `old` would get a second one, so callers list every
    /// node that may have a row.
    pub fn replace_text(
        &mut self,
        rows: &[(NodeId, &str, &str, &str)],
        old: &[NodeId],
    ) -> Result<()> {
        let mut gone = Vec::new();
        if !old.is_empty() {
            let mut st = self
                .tx
                .prepare_cached("DELETE FROM text_row WHERE node = ?1 RETURNING id")
                .map_err(db_err)?;
            for id in old {
                let rows = st
                    .query_map([id.as_i64()], |r| r.get::<_, i64>(0))
                    .map_err(db_err)?;
                for r in rows {
                    gone.push(r.map_err(db_err)?);
                }
            }
        }
        self.delete_text_rows(&gone)?;
        let mut num = self
            .tx
            .prepare_cached("INSERT INTO text_row (node) VALUES (?1)")
            .map_err(db_err)?;
        let mut ins = self
            .tx
            .prepare_cached(
                "INSERT INTO text_index (rowid, ident, comment, string) VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(db_err)?;
        for (id, i, c, s) in rows {
            let row = num.insert([id.as_i64()]).map_err(db_err)?;
            ins.execute(params![row, i, c, s]).map_err(db_err)?;
        }
        Ok(())
    }

    fn delete_text_rows(&mut self, rows: &[i64]) -> Result<()> {
        let mut del = self
            .tx
            .prepare_cached("DELETE FROM text_index WHERE rowid = ?1")
            .map_err(db_err)?;
        for r in rows {
            del.execute([r]).map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete the rows of each file in `files` and of every node the store
    /// lists as owned by it (`node.file`). Run before the nodes go.
    pub fn delete_text_of_files(&mut self, files: &[NodeId]) -> Result<()> {
        let mut gone = Vec::new();
        {
            let mut st = self
                .tx
                .prepare_cached(
                    "DELETE FROM text_row WHERE node = ?1 \
                     OR node IN (SELECT id FROM node WHERE file = ?1) RETURNING id",
                )
                .map_err(db_err)?;
            for f in files {
                let rows = st
                    .query_map([f.as_i64()], |r| r.get::<_, i64>(0))
                    .map_err(db_err)?;
                for r in rows {
                    gone.push(r.map_err(db_err)?);
                }
            }
        }
        self.delete_text_rows(&gone)
    }

    /// Empty the table.
    pub fn clear_text(&mut self) -> Result<()> {
        self.tx
            .execute_batch(
                "INSERT INTO text_index (text_index) VALUES ('delete-all'); DELETE FROM text_row;",
            )
            .map_err(db_err)
    }
}

/// The FTS5 averages record: row count and total words per column.
fn averages(store: &Store) -> Result<Option<(u64, [u64; 3])>> {
    let block: Option<Vec<u8>> = store
        .conn
        .prepare_cached("SELECT block FROM text_index_data WHERE id = 1")
        .and_then(|mut s| {
            let mut rows = s.query([])?;
            rows.next()?.map(|r| r.get(0)).transpose()
        })
        .map_err(db_err)?;
    let Some(block) = block else { return Ok(None) };
    let mut at = 0;
    let Some(n) = varint(&block, &mut at) else {
        return Ok(None);
    };
    let mut totals = [0u64; 3];
    for t in &mut totals {
        *t = varint(&block, &mut at).unwrap_or(0);
    }
    Ok(Some((n, totals)))
}

/// An SQLite varint (big-endian, seven bits a byte, a ninth byte of eight).
fn varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v: u64 = 0;
    for i in 0..9 {
        let x = *b.get(*at)?;
        *at += 1;
        if i == 8 {
            return Some((v << 8) | u64::from(x));
        }
        v = (v << 7) | u64::from(x & 0x7f);
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    Some(v)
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
        Ok(averages(self)?.map_or(0, |(n, _)| n))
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

    /// Rows holding `word`, per column.
    fn doc_freq(&self, word: &str) -> Result<[u64; 3]> {
        let mut st = self
            .conn
            .prepare_cached("SELECT col, doc FROM temp.atlas_text_vocab WHERE term = ?1")
            .map_err(db_err)?;
        let mut out = [0u64; 3];
        let rows = st
            .query_map([word], |r| {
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

    /// Whether FTS5 accepts `expr`. A word Rust calls alphanumeric that
    /// `unicode61` splits (some combining marks) would turn into a phrase,
    /// which `detail=column` refuses.
    fn accepts(&self, expr: &str) -> bool {
        self.conn
            .prepare_cached("SELECT rowid FROM text_index WHERE text_index MATCH ?1 LIMIT 1")
            .and_then(|mut s| s.query_row([expr], |_| Ok(())).or_else(no_rows))
            .is_ok()
    }

    /// The best rows for `q`, best first; ties by node id (signed, as
    /// stored). Lines are left empty. An empty or unmatched query gives no
    /// hits; nothing the user types is an error.
    pub fn search_text(&self, q: &TextQuery) -> Result<Vec<TextHit>> {
        let columns = Columns(q.columns.0 & Columns::ALL.0);
        if q.limit == 0 || columns == Columns::NONE {
            return Ok(Vec::new());
        }
        let Some(mut terms) = terms(&q.text) else {
            return Ok(Vec::new());
        };
        terms.retain(|t| {
            t.word.is_ascii()
                || self.accepts(&match_expression(std::slice::from_ref(t), Columns::ALL))
        });
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let Some((n, totals)) = averages(self)? else {
            return Ok(Vec::new());
        };
        if n == 0 {
            return Ok(Vec::new());
        }
        self.vocab_ready()?;
        let all = match_expression(&terms, columns);

        let mut cands: HashMap<i64, Cand> = HashMap::new();
        let mut st = self
            .conn
            .prepare_cached("SELECT rowid FROM text_index WHERE text_index MATCH ?1")
            .map_err(db_err)?;
        for t in &terms {
            let idf = self.term_idf(t, n)?;
            for c in columns.each() {
                let expr = if terms.len() == 1 {
                    format!("{{{}}}: ({})", NAMES[c], t.expression())
                } else {
                    format!("{{{}}}: ({}) AND {all}", NAMES[c], t.expression())
                };
                let rows = st
                    .query_map([expr.as_str()], |r| r.get::<_, i64>(0))
                    .map_err(db_err)?;
                for r in rows {
                    let e = cands.entry(r.map_err(db_err)?).or_insert(Cand {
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
        let avg: Vec<f64> = totals
            .iter()
            .map(|t| (*t as f64 / n as f64).max(1.0))
            .collect();
        let mut size = self
            .conn
            .prepare_cached(
                "SELECT d.sz, r.node FROM text_row r \
                 LEFT JOIN text_index_docsize d ON d.id = r.id WHERE r.id = ?1",
            )
            .map_err(db_err)?;
        let mut hits = Vec::with_capacity(first.len());
        for (_, id) in first {
            let found: Option<(Option<Vec<u8>>, i64)> = size
                .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
                .map(Some)
                .or_else(|e| no_rows(e).map(|()| None))
                .map_err(db_err)?;
            // A row without its number cannot be shown (never written so).
            let Some((sz, node)) = found else { continue };
            let mut len = [0u64; 3];
            if let Some(sz) = sz {
                let mut at = 0;
                for l in &mut len {
                    *l = varint(&sz, &mut at).unwrap_or(0);
                }
            }
            let c = &cands[&id];
            let score: f64 = (0..3)
                .map(|k| {
                    let norm = 1.0 - B + B * len[k] as f64 / avg[k];
                    WEIGHTS[k] * c.idf[k] * (K1 + 1.0) / (1.0 + K1 * norm)
                })
                .sum();
            hits.push(TextHit {
                node: NodeId::from_i64(node),
                score,
                columns: c.columns,
                lines: Vec::new(),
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
        let mut df = self.doc_freq(&t.word)?;
        if !t.parts.is_empty() {
            let mut rarest = [u64::MAX; 3];
            for p in &t.parts {
                let d = self.doc_freq(p)?;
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
        let n = n as f64;
        Ok(df.map(|d| {
            let d = (d as f64).min(n);
            ((n - d + 0.5) / (d + 0.5)).ln().max(1e-6)
        }))
    }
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
    fn varints_decode() {
        let mut at = 0;
        assert_eq!(varint(&[0x64, 0x81, 0x48], &mut at), Some(100));
        assert_eq!(varint(&[0x64, 0x81, 0x48], &mut at), Some(200));
        assert_eq!(varint(&[0x81], &mut 0), None);
    }

    #[test]
    fn terms_quote_every_word() {
        let t = terms("parseJson OR \"x\" NEAR(a b) *").unwrap();
        let words: Vec<&str> = t.iter().map(|t| t.word.as_str()).collect();
        assert_eq!(words, ["parsejson", "or", "near"]);
        assert_eq!(t[0].parts, ["parse", "json"]);
        assert_eq!(
            match_expression(&t, Columns::ALL),
            "{ident comment string}: ((\"parsejson\" OR (\"parse\" AND \"json\")) AND \"or\" AND \"near\")"
        );
        assert_eq!(terms(&"a".repeat(65)), None);
        assert!(terms("\0 * \" :").unwrap().is_empty());
    }
}
