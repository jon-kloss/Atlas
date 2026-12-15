//! The full-text index's place in the pipeline (story #315): which rows a
//! parsed file gives, keeping `text_index` in step with the node rows, and
//! the query with its check against the files.
//!
//! The table is filled only by a cold index run with
//! [`crate::IndexOptions::text`] on. The meta key `text_index` is `1` while
//! it holds the words of every parsed file; the incremental update keeps it
//! current only then. A cold index with the switch off empties it, so it
//! never holds words of an older parse.

use std::collections::HashSet;
use std::path::Path;

use atlas_core::text::{lower, sub_words, tokens};
use atlas_core::{NodeId, NodeKind, Result};
use atlas_graph::schema::meta_key;
use atlas_graph::text::{TextHit, TextQuery, terms};
use atlas_graph::{Store, WriteTx};
use atlas_parse::FileParse;

/// What a cold run does with the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Not filled; emptied if it held anything.
    Off,
    /// Emptied, then filled: no file has rows yet.
    Fresh,
    /// Complete before the run: each file's rows are replaced.
    Keep,
}

/// Whether the table holds the words of every parsed file.
pub(crate) fn complete(store: &Store) -> Result<bool> {
    Ok(store.meta(meta_key::TEXT_INDEX)?.as_deref() == Some("1"))
}

/// The mode of a cold run that has the switch `on`.
pub(crate) fn cold_mode(store: &Store, on: bool) -> Result<Mode> {
    Ok(match (on, complete(store)?) {
        (false, _) => Mode::Off,
        (true, false) => Mode::Fresh,
        (true, true) => Mode::Keep,
    })
}

/// The start of a cold run, in its first transaction (before any node is
/// deleted): empty the table unless its rows are kept, mark it incomplete
/// until the run ends, and when kept drop the rows of the files in `gone`
/// (removed, or no longer parsed).
pub(crate) fn begin(tx: &mut WriteTx<'_>, mode: Mode, rows: u64, gone: &[&[NodeId]]) -> Result<()> {
    match mode {
        Mode::Keep => {
            for ids in gone {
                tx.delete_text_of_files(ids)?;
            }
            // Complete again only when the run ends: a cancelled run may
            // leave new files without words.
            tx.set_meta(meta_key::TEXT_INDEX, "0")
        }
        Mode::Off | Mode::Fresh => {
            if rows > 0 {
                tx.clear_text()?;
            }
            tx.set_meta(meta_key::TEXT_INDEX, "0")
        }
    }
}

/// The end of a cold run that filled the table.
pub(crate) fn finish(store: &mut Store, mode: Mode) -> Result<()> {
    if mode == Mode::Off {
        return Ok(());
    }
    // One segment: on linux the slowest of 50 queries took 15 ms against
    // 35 ms without. The cost: the old segments' pages stay in the file as
    // free pages (3.9 MB on django), reused by later writes.
    store.optimize_text()?;
    store.write(|tx| tx.set_meta(meta_key::TEXT_INDEX, "1"))
}

/// Rows to write in one transaction, and the files whose old rows go first.
#[derive(Default)]
pub(crate) struct Batch {
    pub forget: Vec<NodeId>,
    pub rows: Vec<(NodeId, String, String, String)>,
}

impl Batch {
    /// The rows of one parsed file: `ids` are its symbols' node ids, in
    /// the order of `fp.symbols`.
    pub(crate) fn add(&mut self, file: NodeId, fp: &FileParse, ids: &[NodeId]) {
        for r in &fp.text.rows {
            let id = match r.symbol {
                None => Some(file),
                Some(i) => ids.get(i as usize).copied(),
            };
            if let Some(id) = id {
                self.rows
                    .push((id, r.ident.clone(), r.comment.clone(), r.string.clone()));
            }
        }
    }

    pub(crate) fn len(&self) -> u64 {
        self.rows.len() as u64
    }
}

/// The first half of writing `b` in the caller's transaction: drop the
/// rows of the forgotten files, before any of their nodes is deleted (their
/// symbols are found through `node.file`).
pub(crate) fn forget(tx: &mut WriteTx<'_>, b: &Batch) -> Result<()> {
    tx.delete_text_of_files(&b.forget)
}

/// The second half: insert `b`'s rows, once their nodes are written (a
/// row's rowid is its node's number, story #385).
pub(crate) fn insert(tx: &mut WriteTx<'_>, b: &Batch) -> Result<()> {
    let rows: Vec<(NodeId, &str, &str, &str)> = b
        .rows
        .iter()
        .map(|(id, i, c, s)| (*id, i.as_str(), c.as_str(), s.as_str()))
        .collect();
    tx.replace_text(&rows, &[])
}

/// The file of the last hit: id, bytes, and its symbols' line ranges.
type OpenFile = (NodeId, Vec<u8>, Vec<(u32, u32, NodeId)>);

/// Lines of a hit shown at most.
pub const MAX_LINES: usize = 3;

/// Query `store` and fill each hit's lines from the files under `root`.
///
/// Double-quoted parts of `q.text` are phrases: their words must follow
/// one another in the file (punctuation and line breaks between them are
/// allowed, and a camel-case name counts as its words in order). The table
/// keeps no positions, so a phrase is checked against the file: candidates
/// are read until `q.limit` hits are confirmed or [`PHRASE_CANDIDATES`]
/// have been looked at. A hit's lines are those holding a phrase's first
/// word, or without phrases any of the query's words, inside the hit's own
/// lines (a symbol's lines without those of symbols nested in it; for a
/// file, the lines outside its symbols).
pub fn search(store: &Store, root: &Path, q: &TextQuery) -> Result<Vec<TextHit>> {
    let phrases = phrases(&q.text);
    let wanted = q.limit as usize;
    let mut asked = q.clone();
    if !phrases.is_empty() {
        asked.limit = PHRASE_CANDIDATES;
    }
    let words = query_words(&q.text, q.prefix_last);
    let mut out = Vec::new();
    let mut files: Option<OpenFile> = None;
    for mut hit in store.search_text(&asked)? {
        if out.len() == wanted {
            break;
        }
        let Some(node) = store.node(hit.node)? else {
            continue;
        };
        let file = node.file.unwrap_or(node.id);
        if files.as_ref().map(|f| f.0) != Some(file) {
            let Some(frow) = store.node(file)? else {
                continue;
            };
            let bytes = read_regular(&frow.path.to_os(root));
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.split('\n').collect();
            // A symbol's doc comment is in its row (atlas-parse gives it the
            // words), so its lines start at the comment above it.
            let spans = store
                .symbols_of(file)?
                .into_iter()
                .map(|s| (doc_start(&lines, s.start_line), s.end_line, s.id))
                .collect();
            files = Some((file, bytes, spans));
        }
        let Some((_, bytes, spans)) = files.as_ref() else {
            continue;
        };
        let own = own_lines(&node, spans);
        let stream = word_stream(bytes, &own);
        let (lines, total) = if phrases.is_empty() {
            word_lines(&stream, &words)
        } else {
            match phrase_lines(&stream, &phrases) {
                Some(l) => l,
                None => continue,
            }
        };
        hit.lines = lines;
        hit.matching_lines = total;
        out.push(hit);
    }
    Ok(out)
}

/// The bytes of a regular file; nothing for a link, a folder or an error
/// (a file replaced by a link since the index is never followed).
pub(crate) fn read_regular(path: &Path) -> Vec<u8> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => std::fs::read(path).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Candidates read at most for a query with phrases.
pub const PHRASE_CANDIDATES: u32 = 2_000;

/// The phrases of a query: double-quoted parts with two or more words, as
/// lower-cased word sequences (camel-case names split into their words).
fn phrases(text: &str) -> Vec<Vec<String>> {
    let parts: Vec<&str> = text.split('"').collect();
    // An odd number of quotes: the last one opens nothing.
    let closed = parts.len() - usize::from(parts.len().is_multiple_of(2));
    parts[..closed]
        .iter()
        .copied()
        .skip(1)
        .step_by(2)
        .map(split_words)
        .filter(|p| p.len() >= 2)
        .collect()
}

/// Lower-cased words in order, a camel-case token as its sub-words.
fn split_words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for t in tokens(s) {
        let mut parts = Vec::new();
        sub_words(t, |w| parts.push(lower(w)));
        if parts.is_empty() {
            out.push(lower(t));
        } else {
            out.extend(parts);
        }
    }
    out
}

/// The query's words to show lines for: whole words, and prefixes.
struct Words {
    whole: HashSet<String>,
    prefixes: Vec<String>,
}

fn query_words(text: &str, prefix_last: bool) -> Words {
    let mut w = Words {
        whole: HashSet::new(),
        prefixes: Vec::new(),
    };
    for t in terms(text, prefix_last).unwrap_or_default() {
        let last = t.parts.len().saturating_sub(1);
        for (i, p) in t.parts.into_iter().enumerate() {
            if t.prefix && i == last {
                w.prefixes.push(p);
            } else {
                w.whole.insert(p);
            }
        }
        if t.prefix {
            w.prefixes.push(t.word);
        } else {
            w.whole.insert(t.word);
        }
    }
    w
}

/// The 1-based line ranges that belong to `node`'s row.
pub(crate) fn own_lines(
    node: &atlas_graph::NodeRow,
    spans: &[(u32, u32, NodeId)],
) -> Vec<(u32, u32)> {
    let (lo, hi) = if node.kind == NodeKind::File {
        (1, u32::MAX)
    } else {
        spans
            .iter()
            .find(|x| x.2 == node.id)
            .map_or((node.start_line, node.end_line), |x| (x.0, x.1))
    };
    // Symbols inside this range (other than itself) are cut out.
    let mut holes: Vec<(u32, u32)> = spans
        .iter()
        .filter(|(s, e, id)| *id != node.id && *s >= lo && *e <= hi && (*s, *e) != (lo, hi))
        .map(|(s, e, _)| (*s, *e))
        .collect();
    holes.sort_unstable();
    let mut out = Vec::new();
    let mut at = lo;
    for (s, e) in holes {
        if s > at {
            out.push((at, s - 1));
        }
        at = at.max(e.saturating_add(1));
    }
    if at <= hi {
        out.push((at, hi));
    }
    out
}

/// Doc comment and attribute lines right above 1-based line `start`: the
/// first of them, or `start` when there are none. A run of comment lines
/// counts only from its first doc line (`///`, `/**`, `#[`, `@`, docstring
/// or HTML comment marks) down: a plain `//`, `#` or `/* */` comment is not
/// a doc, the parser gives it to no symbol, so its words are in the file's
/// row and its lines are the file's (#562).
pub(crate) fn doc_start(lines: &[&str], start: u32) -> u32 {
    const LEADS: &[&str] = &["//", "#", "/*", "*", "@", "\"\"\"", "'''", "<!--"];
    const DOCS: &[&str] = &["///", "#[", "/**", "@", "\"\"\"", "'''", "<!--"];
    let mut k = start;
    let mut first_doc = start;
    while k > 1 {
        let Some(l) = lines.get(k as usize - 2) else {
            break;
        };
        let t = l.trim_start();
        if t.is_empty() || !LEADS.iter().any(|m| t.starts_with(m)) {
            break;
        }
        k -= 1;
        if DOCS.iter().any(|m| t.starts_with(m)) {
            first_doc = k;
        }
    }
    first_doc
}

/// Every word of the given lines with its line, in order; a camel-case
/// token as its sub-words.
fn word_stream(bytes: &[u8], ranges: &[(u32, u32)]) -> Vec<(String, u32)> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    for (i, line) in text.split('\n').enumerate() {
        let n = u32::try_from(i + 1).unwrap_or(u32::MAX);
        if !ranges.iter().any(|(s, e)| *s <= n && n <= *e) {
            continue;
        }
        for t in tokens(line) {
            let whole = lower(t);
            let mut parts = Vec::new();
            sub_words(t, |w| parts.push(lower(w)));
            if parts.is_empty() {
                out.push((whole, n));
            } else {
                out.extend(parts.into_iter().map(|p| (p, n)));
            }
        }
    }
    out
}

/// The lines kept for a hit (at most [`MAX_LINES`]) and every distinct
/// matching line seen, counted in the same pass.
#[derive(Default)]
struct Picked {
    lines: Vec<u32>,
    all: HashSet<u32>,
}

impl Picked {
    fn push(&mut self, n: u32) {
        if self.all.insert(n) && self.lines.len() < MAX_LINES {
            self.lines.push(n);
        }
    }

    fn done(self) -> (Vec<u32>, u32) {
        (
            self.lines,
            u32::try_from(self.all.len()).unwrap_or(u32::MAX),
        )
    }
}

fn word_lines(stream: &[(String, u32)], words: &Words) -> (Vec<u32>, u32) {
    let mut p = Picked::default();
    for (w, n) in stream {
        if words.whole.contains(w) || words.prefixes.iter().any(|x| w.starts_with(x.as_str())) {
            p.push(*n);
        }
    }
    p.done()
}

/// Lines where any phrase occurs (every phrase must occur somewhere), and
/// how many there are in all; `None`
/// when a phrase does not occur.
fn phrase_lines(stream: &[(String, u32)], phrases: &[Vec<String>]) -> Option<(Vec<u32>, u32)> {
    let mut p_ = Picked::default();
    for p in phrases {
        let mut found = false;
        for start in 0..stream.len() {
            if stream.len() - start < p.len() {
                break;
            }
            if p.iter().zip(&stream[start..]).all(|(a, (b, _))| a == b) {
                found = true;
                p_.push(stream[start].1);
            }
        }
        if !found {
            return None;
        }
    }
    let (mut lines, total) = p_.done();
    lines.sort_unstable();
    Some((lines, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrases_are_quoted_runs_of_two_words_or_more() {
        assert_eq!(
            phrases(r#"a "query set" b "one" "parseJson file""#),
            vec![vec!["query", "set"], vec!["parse", "json", "file"]]
        );
        assert!(phrases(r#"no "quotes"#).is_empty());
        assert!(phrases(r#"a "query set"#).is_empty());
        assert_eq!(phrases(r#""a b" "c d"#), vec![vec!["a", "b"]]);
    }

    #[test]
    fn phrase_lines_need_adjacent_words() {
        let s = word_stream(
            b"let x = queryset;\nfilter(rows)\nquery set\nQuerySet\n",
            &[(1, 9)],
        );
        let p = vec![vec!["query".to_owned(), "set".to_owned()]];
        assert_eq!(phrase_lines(&s, &p), Some((vec![3, 4], 2)));
        let p = vec![vec!["queryset".to_owned(), "filter".to_owned()]];
        // Across a line break.
        assert_eq!(phrase_lines(&s, &p), Some((vec![1], 1)));
        let p = vec![vec!["set".to_owned(), "filter".to_owned()]];
        assert_eq!(phrase_lines(&s, &p), None);
    }

    #[test]
    fn own_lines_cut_out_nested_symbols() {
        let n = |id: u64, s: u32, e: u32| (s, e, NodeId(id));
        let spans = vec![n(1, 2, 10), n(2, 4, 5), n(3, 7, 7)];
        let mut node = atlas_graph::NodeRow {
            id: NodeId(1),
            parent: None,
            kind: NodeKind::Symbol,
            subkind: atlas_core::Subkind(0),
            name: String::new(),
            path: atlas_core::RepoPath::root(),
            file: Some(NodeId(9)),
            start_line: 2,
            end_line: 10,
            lang: atlas_core::Lang::Rust,
            flags: atlas_core::NodeFlags::default(),
            content_hash: None,
        };
        assert_eq!(own_lines(&node, &spans), [(2, 3), (6, 6), (8, 10)]);
        node.kind = NodeKind::File;
        node.id = NodeId(9);
        assert_eq!(own_lines(&node, &spans), [(1, 1), (11, u32::MAX)]);
    }
}
