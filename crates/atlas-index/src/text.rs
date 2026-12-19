//! The full-text index's place in the pipeline (story #315): which rows a
//! parsed file gives, keeping `text_index` in step with the node rows, and
//! the query with its check against the files.
//!
//! The table is filled by a cold index run with
//! [`crate::IndexOptions::text`] on, or afterwards by an open session in
//! the background ([`Fill`], story #436). The meta key `text_index` is `1`
//! while it holds the words of every parsed file; the incremental update
//! keeps it current then, and while a fill runs. A cold index with the
//! switch off empties it, so it never holds words of an older parse.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use atlas_core::text::{keep, lower, sub_words, tokens};
use atlas_core::{Lang, NodeId, NodeKind, Result, Subkind};
use atlas_graph::schema::meta_key;
use atlas_graph::text::{TextHit, TextQuery, terms};
use atlas_graph::{Store, WriteTx};
use atlas_parse::{
    FileParse, Queries, RowSpan, Symbol, ThreadCtx, extract_file, fingerprints, line_rows,
    may_have_docs,
};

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

/// Files a query parses at most for their doc ranges when the parse cache
/// has no entry for them (the cache off, an entry dropped, a file changed
/// since it was indexed): about 3 ms each (0.2 s for 64), and the search cannot be
/// stopped meanwhile. Past it, a file's symbols are taken without docs.
pub const MAX_PARSES: u32 = 64;

/// Files a query keeps read at once.
const OPEN_FILES: usize = 32;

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
/// word, or without phrases what each of the query's words matched in the
/// row ([`term_lines`]), inside the hit's own lines: the lines whose words
/// are in its row ([`FileRows`]), a symbol's doc comment and definition
/// without the symbols nested in it, and for a file the lines of no symbol.
///
/// Not faults, by design: words inside attribute arguments
/// (`#[cfg_attr(...)]`, `#[deprecated(note = "...")]`) and regular
/// expression literals are not indexed, so their lines never count;
/// generated and minified files, and files of a language without a grammar
/// (Go, for one), have no rows and so no hits.
pub fn search(store: &Store, root: &Path, q: &TextQuery) -> Result<Vec<TextHit>> {
    let phrases = phrases(&q.text);
    let wanted = q.limit as usize;
    let mut asked = q.clone();
    if !phrases.is_empty() {
        asked.limit = PHRASE_CANDIDATES;
    }
    let words = query_words(&q.text, q.prefix_last);
    let mut out = Vec::new();
    // Files read for this query, least recently used first: hits of one
    // file are not always next to one another. Their rows are kept for the
    // whole query (one number a line), so no file is parsed twice.
    let mut files: Vec<(NodeId, Vec<u8>)> = Vec::new();
    let mut rows_of: HashMap<NodeId, FileRows> = HashMap::new();
    let mut parses = MAX_PARSES;
    for mut hit in store.search_text(&asked)? {
        if out.len() == wanted {
            break;
        }
        let Some(node) = store.node(hit.node)? else {
            continue;
        };
        let file = node.file.unwrap_or(node.id);
        let at = match files.iter().position(|f| f.0 == file) {
            Some(i) => {
                // Least recently used goes first.
                let f = files.remove(i);
                files.push(f);
                files.len() - 1
            }
            None => {
                let Some(frow) = store.node(file)? else {
                    continue;
                };
                let bytes = read_regular(&frow.path.to_os(root));
                if let std::collections::hash_map::Entry::Vacant(e) = rows_of.entry(file) {
                    e.insert(FileRows::new(store, &frow, &bytes, &mut parses)?);
                }
                if files.len() == OPEN_FILES {
                    files.remove(0);
                }
                files.push((file, bytes));
                files.len() - 1
            }
        };
        let bytes = &files[at].1;
        let Some(rows) = rows_of.get(&file) else {
            continue;
        };
        let own = rows.own_lines(&node);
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

/// One term of the query, to show lines for (see [`term_lines`]).
struct Word {
    /// Lower-cased, as typed.
    word: String,
    /// Its sub-words when it has two or more (`AsRef`: `as`, `ref`).
    parts: Vec<String>,
    prefix: bool,
}

fn query_words(text: &str, prefix_last: bool) -> Vec<Word> {
    terms(text, prefix_last)
        .unwrap_or_default()
        .into_iter()
        .map(|t| Word {
            word: t.word,
            parts: t.parts,
            prefix: t.prefix,
        })
        .collect()
}

/// The row of each line of a file: a node id, the file's own for the lines
/// outside its symbols. Built from the parser's answer for the file's bytes
/// with [`atlas_parse::line_rows`], the rule the words were given to rows
/// by, so a hit's lines are counted over the span whose words are in its
/// row, doc comment included (#608). The doc range is the parser's: the
/// store keeps a symbol's definition lines, not its doc's, so it is read
/// from the parse cache's entry for the file, or the file is parsed again.
pub(crate) struct FileRows {
    file: NodeId,
    /// Per line (index 0 is line 1): an index into `ids`, or `None` for
    /// the file.
    rows: Vec<Option<u32>>,
    ids: Vec<NodeId>,
}

impl FileRows {
    /// The rows of `file`'s lines, its current contents being `bytes`.
    /// `parses` is how many files may still be parsed ([`MAX_PARSES`]).
    pub(crate) fn new(
        store: &Store,
        file: &atlas_graph::NodeRow,
        bytes: &[u8],
        parses: &mut u32,
    ) -> Result<Self> {
        let mut stored = store.symbols_of(file.id)?;
        // The parser's order: source order, outer before inner.
        stored.sort_by_key(|s| (s.start_line, std::cmp::Reverse(s.end_line), s.id.as_i64()));
        let docs = parsed_docs(store, file.lang, bytes, &stored, parses);
        let spans: Vec<RowSpan> = stored
            .iter()
            .zip(docs)
            .map(|(s, doc)| RowSpan {
                lines: (s.start_line, s.end_line),
                doc,
            })
            .collect();
        let lines = bytes.iter().filter(|&&b| b == b'\n').count() + 1;
        Ok(FileRows {
            file: file.id,
            rows: line_rows(&spans, u32::try_from(lines).unwrap_or(u32::MAX)),
            ids: stored.into_iter().map(|s| s.id).collect(),
        })
    }

    /// The 1-based line ranges that belong to `node`'s row. A symbol the
    /// file's rows were not built with (stored after they were read) has
    /// its definition's lines.
    pub(crate) fn own_lines(&self, node: &atlas_graph::NodeRow) -> Vec<(u32, u32)> {
        let want = if node.id == self.file {
            None
        } else {
            match self.ids.iter().position(|&i| i == node.id) {
                Some(i) => u32::try_from(i).ok(),
                None => return vec![(node.start_line, node.end_line)],
            }
        };
        let mut out: Vec<(u32, u32)> = Vec::new();
        for (i, r) in self.rows.iter().enumerate() {
            if *r != want {
                continue;
            }
            let n = u32::try_from(i + 1).unwrap_or(u32::MAX);
            match out.last_mut() {
                Some(last) if last.1 + 1 == n => last.1 = n,
                _ => out.push((n, n)),
            }
        }
        out
    }
}

/// A symbol as both the store and the parser know it: lines, qualified name
/// and kind.
type SymbolKey<'a> = (u32, u32, &'a str, Subkind);

/// The doc lines of each stored symbol of a file, from the parser's answer
/// for `bytes` ([`parsed_symbols`]): a stored symbol takes the doc of the
/// parsed symbol with the same lines, name and kind (the n-th such stored
/// symbol, the n-th parsed one). No doc for a symbol the parse does not give
/// (a file changed since it was indexed, or a parse past the time limit).
fn parsed_docs(
    store: &Store,
    lang: Lang,
    bytes: &[u8],
    stored: &[atlas_graph::NodeRow],
    parses: &mut u32,
) -> Vec<Option<(u32, u32)>> {
    let mut out = vec![None; stored.len()];
    if stored.is_empty() || !may_have_docs(lang, bytes) {
        return out;
    }
    let parsed = parsed_symbols(store, lang, bytes, parses);
    let mut by_key: HashMap<SymbolKey<'_>, Vec<Option<(u32, u32)>>> = HashMap::new();
    for s in parsed.iter().rev() {
        by_key
            .entry((
                s.start_line,
                s.end_line,
                s.qualified.as_str(),
                s.kind.into(),
            ))
            .or_default()
            .push(s.doc.map(|d| d.lines));
    }
    for (o, s) in out.iter_mut().zip(stored) {
        if let Some(v) = by_key.get_mut(&(s.start_line, s.end_line, s.name.as_str(), s.subkind)) {
            *o = v.pop().flatten();
        }
    }
    out
}

/// The symbols the parser gives for `bytes`: the parse cache's entry for
/// them when the index left one (the parse whose symbols the words were
/// given by), else a parse now while `parses` allows, else none. Reading the entry takes well under a
/// millisecond; a parse about 3 ms for an 18 KB Rust file, and the first
/// compiles the queries (about 0.2 s), on a 4 vCPU Xeon.
fn parsed_symbols(store: &Store, lang: Lang, bytes: &[u8], parses: &mut u32) -> Vec<Symbol> {
    if let Some((plain, refs)) = fingerprints(lang) {
        let hash = *blake3::hash(bytes).as_bytes();
        for fp in [refs, plain] {
            if let Ok(Some(p)) = store.cache_get(&hash, lang, fp)
                && let Some(f) = crate::cache::decode_payload(&p)
            {
                return f.symbols;
            }
        }
    }
    if *parses == 0 {
        return Vec::new();
    }
    *parses -= 1;
    PARSER.with(|p| {
        let mut p = p.borrow_mut();
        let Some(ctx) = p.get_or_insert_with(|| queries().map(ThreadCtx::new)) else {
            return Vec::new();
        };
        ctx.count_lines = false;
        extract_file(ctx, lang, bytes).symbols
    })
}

/// The parser's compiled queries, built once per process on first use.
fn queries() -> Option<&'static Queries> {
    static QUERIES: OnceLock<Option<Queries>> = OnceLock::new();
    QUERIES.get_or_init(|| Queries::new().ok()).as_ref()
}

thread_local! {
    /// One parser per thread for [`parsed_symbols`]; `None` inside when the
    /// queries do not compile.
    static PARSER: RefCell<Option<Option<ThreadCtx<'static>>>> = const { RefCell::new(None) };
}

/// A token of the file, lower-cased, with its sub-words and line.
struct Tok {
    whole: String,
    /// Empty for a token without sub-words.
    subs: Vec<String>,
    line: u32,
}

/// Every token of the given lines, in order.
fn word_stream(bytes: &[u8], ranges: &[(u32, u32)]) -> Vec<Tok> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    for (i, line) in text.split('\n').enumerate() {
        let n = u32::try_from(i + 1).unwrap_or(u32::MAX);
        if !ranges.iter().any(|(s, e)| *s <= n && n <= *e) {
            continue;
        }
        for t in tokens(line) {
            let mut subs = Vec::new();
            sub_words(t, |w| subs.push(lower(w)));
            out.push(Tok {
                whole: lower(t),
                subs,
                line: n,
            });
        }
    }
    out
}

/// Every word in order with its line, a token with sub-words as its
/// sub-words: what a phrase is matched against.
fn sub_word_stream(stream: &[Tok]) -> Vec<(&str, u32)> {
    let mut out = Vec::new();
    for t in stream {
        if t.subs.is_empty() {
            out.push((t.whole.as_str(), t.line));
        } else {
            out.extend(t.subs.iter().map(|s| (s.as_str(), t.line)));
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

/// The lines holding what the query matched in the row, and how many.
fn word_lines(stream: &[Tok], words: &[Word]) -> (Vec<u32>, u32) {
    // The words the index keeps: a term's sub-words are only those.
    let subs: Vec<(&str, u32)> = sub_word_stream(stream)
        .into_iter()
        .filter(|(w, _)| keep(w))
        .collect();
    let mut all = std::collections::BTreeSet::new();
    for w in words {
        term_lines(stream, &subs, w, &mut all);
    }
    let lines = all.iter().copied().take(MAX_LINES).collect();
    (lines, u32::try_from(all.len()).unwrap_or(u32::MAX))
}

/// The lines where one term matched, by the rule the row matched it by
/// ([`atlas_graph::text`]): the index holds each token whole and as its
/// sub-words, and a term matches a row holding its word, or, for a term
/// with sub-words, holding all of them. So a line counts when
/// - a token on it is the word (lower-cased; a prefix for a prefix term),
///   whole or as one of its sub-words: `asref` finds `AsRef`, `ref` finds
///   `AsRef` too;
/// - for a term with sub-words, its sub-words follow one another on it in
///   order, inside one token or across tokens of the line: `AsRef` finds `as_ref` and
///   `AsRef`, not a line with only `as` (#608).
///
/// A row matched only through sub-words that never follow one another
/// (`as` on one line, `ref` on another) shows the lines of each.
fn term_lines(
    stream: &[Tok],
    subs: &[(&str, u32)],
    w: &Word,
    out: &mut std::collections::BTreeSet<u32>,
) {
    let is = |x: &str, want: &str, prefix: bool| {
        if prefix {
            x.starts_with(want)
        } else {
            x == want
        }
    };
    let mut found = false;
    for t in stream {
        let hit = is(&t.whole, &w.word, w.prefix)
            || (w.parts.is_empty() && t.subs.iter().any(|s| is(s, &w.word, w.prefix)));
        if hit {
            found = true;
            out.insert(t.line);
        }
    }
    if w.parts.is_empty() {
        return;
    }
    let last = w.parts.len() - 1;
    for start in 0..subs.len().saturating_sub(last) {
        let line = subs[start].1;
        let run = w.parts.iter().enumerate().all(|(i, p)| {
            let (x, n) = subs[start + i];
            n == line && is(x, p, w.prefix && i == last)
        });
        if run {
            found = true;
            out.insert(subs[start].1);
        }
    }
    if !found {
        for (s, n) in subs {
            let any = w
                .parts
                .iter()
                .enumerate()
                .any(|(i, p)| is(s, p, w.prefix && i == last));
            if any {
                out.insert(*n);
            }
        }
    }
}

/// Lines where any phrase occurs (every phrase must occur somewhere), and
/// how many there are in all; `None`
/// when a phrase does not occur.
fn phrase_lines(stream: &[Tok], phrases: &[Vec<String>]) -> Option<(Vec<u32>, u32)> {
    let stream = sub_word_stream(stream);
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

/// Files read, parsed and written in one batch of a background fill. The
/// store is held only for the write of a batch.
pub const FILL_BATCH_FILES: usize = 64;

/// What a background fill did (story #436).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FillStats {
    /// Parsed files listed at the start.
    pub files: u64,
    /// Rows written.
    pub rows: u64,
    pub batches: u64,
    /// The store held for one batch's write: the longest and the median,
    /// ms.
    pub lock_max_ms: f64,
    pub lock_median_ms: f64,
    /// The segment merge at the end, ms, and the store held for the whole
    /// end (merge and flag), ms.
    pub merge_ms: f64,
    pub finish_lock_ms: f64,
    /// Start to end, ms.
    pub ms: f64,
}

/// A file a fill could not read as stored, and the content it was stored
/// with.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Skipped {
    pub file: NodeId,
    pub hash: [u8; 32],
}

/// The skipped files still stored with the content they were skipped with:
/// no update has written their words since. Call with the store held.
pub(crate) fn still_missing(store: &Store, skipped: &[Skipped]) -> Result<Vec<Skipped>> {
    let mut out = Vec::new();
    for s in skipped {
        if store.node(s.file)?.and_then(|n| n.content_hash) == Some(s.hash) {
            out.push(*s);
        }
    }
    Ok(out)
}

/// The words of one file, read for a background fill.
pub(crate) struct FillFile {
    pub file: NodeId,
    /// The content the words came from: written only while the stored row
    /// still has it.
    pub hash: [u8; 32],
    /// The file's stored symbols when the words were read, sorted: an edit
    /// and its undo give the content back with new symbol ids.
    pub symbols: Vec<NodeId>,
    pub rows: Vec<(NodeId, String, String, String)>,
}

/// A background fill of the table (story #436): the files to do, and how
/// to read their words. The words are extracted without the store held;
/// the session writes each batch under it with [`fill_write`].
pub(crate) struct Fill {
    pub files: Vec<NodeId>,
    queries: std::sync::Arc<atlas_parse::Queries>,
    pool: rayon::ThreadPool,
    max_parse: u64,
    parse_cache: bool,
}

/// The parsed files of the store, by id: the ones the table holds words of.
pub(crate) fn fill_files(store: &Store) -> Result<Vec<NodeId>> {
    let mut out = Vec::new();
    store.for_each_node(&[NodeKind::File], |n| {
        if n.content_hash.is_some() && !n.flags.contains(atlas_core::NodeFlags::NOT_PARSED) {
            out.push(n.id);
        }
    })?;
    out.sort_unstable();
    Ok(out)
}

/// The start of a fill, in the caller's transaction: the table emptied
/// (rows left by a cancelled fill were not kept current) and incomplete.
pub(crate) fn fill_begin(tx: &mut WriteTx<'_>) -> Result<()> {
    tx.clear_text()?;
    tx.set_meta(meta_key::TEXT_INDEX, "0")
}

impl Fill {
    pub(crate) fn new(
        files: Vec<NodeId>,
        queries: std::sync::Arc<atlas_parse::Queries>,
        threads: usize,
        parse_cache: bool,
        max_parse: u64,
    ) -> Result<Fill> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.max(1))
            .stack_size(crate::cold::WORKER_STACK)
            .thread_name(|i| format!("atlas-text-{i}"))
            .build()
            .map_err(|e| atlas_core::AtlasError::Invalid(format!("thread pool: {e}")))?;
        Ok(Fill {
            files,
            queries,
            pool,
            max_parse,
            parse_cache,
        })
    }

    /// The words of `ids` as the store `reader` and the files under `root`
    /// are now. A file gone from the store is left out. A file that cannot
    /// be read as stored (changed on disk since, unreadable, too large) is
    /// returned apart, with its stored hash: the update that follows a
    /// change writes its words, and [`Fill`]'s caller checks at the end.
    pub(crate) fn read(
        &self,
        reader: &Store,
        root: &Path,
        ids: &[NodeId],
        cancel: &AtomicBool,
    ) -> Result<(Vec<FillFile>, Vec<Skipped>)> {
        let mut todo = Vec::with_capacity(ids.len());
        for &id in ids {
            crate::cold::check(cancel)?;
            let Some(row) = reader.node(id)? else {
                continue;
            };
            let Some(hash) = row.content_hash else {
                continue;
            };
            if row.kind != NodeKind::File || row.flags.contains(atlas_core::NodeFlags::NOT_PARSED) {
                continue;
            }
            let symbols = reader.symbols_of(id)?;
            let cached = if self.parse_cache {
                self.cached(reader, &hash, row.lang)
            } else {
                None
            };
            todo.push((row, hash, symbols, cached));
        }
        let (root, max_parse, queries) = (root, self.max_parse, &self.queries);
        use rayon::prelude::*;
        let all: Vec<std::result::Result<FillFile, Skipped>> = self.pool.install(|| {
            todo.into_par_iter()
                .take_any_while(|_| !cancel.load(Ordering::Relaxed))
                .map_init(
                    || atlas_parse::ThreadCtx::new(queries),
                    |ctx, (row, hash, mut symbols, cached)| {
                        let skipped = Skipped { file: row.id, hash };
                        let Some(bytes) = read_capped(&row.path.to_os(root), max_parse) else {
                            return Err(skipped);
                        };
                        if *blake3::hash(&bytes).as_bytes() != hash {
                            return Err(skipped);
                        }
                        let fp = match cached {
                            Some(mut fp) => {
                                fp.text =
                                    atlas_parse::extract_text(ctx, row.lang, &bytes, &fp.symbols);
                                fp
                            }
                            None => {
                                ctx.text = true;
                                ctx.refs = false;
                                atlas_parse::extract_file(ctx, row.lang, &bytes)
                            }
                        };
                        let rows = rows_of(row.id, &fp, &mut symbols);
                        let mut ids: Vec<NodeId> = symbols.iter().map(|s| s.id).collect();
                        ids.sort_unstable();
                        Ok(FillFile {
                            file: row.id,
                            hash,
                            symbols: ids,
                            rows,
                        })
                    },
                )
                .collect()
        });
        crate::cold::check(cancel)?;
        let mut done = Vec::with_capacity(all.len());
        let mut skipped = Vec::new();
        for r in all {
            match r {
                Ok(f) => done.push(f),
                Err(s) => skipped.push(s),
            }
        }
        Ok((done, skipped))
    }

    /// The cached parse of `hash`, written with or without references.
    fn cached(&self, reader: &Store, hash: &[u8; 32], lang: atlas_core::Lang) -> Option<FileParse> {
        [
            self.queries.fingerprint_with_refs(lang),
            self.queries.fingerprint(lang),
        ]
        .into_iter()
        .filter(|f| *f != 0)
        .find_map(|f| {
            let p = reader.cache_get(hash, lang, f).ok()??;
            crate::cache::decode_payload(&p)
        })
    }
}

/// The table's rows of one parse, its symbols matched to the stored ones by
/// their identity keys. A symbol with no stored row gives no row.
fn rows_of(
    file: NodeId,
    fp: &FileParse,
    stored: &mut [atlas_graph::NodeRow],
) -> Vec<(NodeId, String, String, String)> {
    let known: std::collections::HashMap<_, NodeId> = crate::nodes::known_keys(stored)
        .into_iter()
        .map(|(id, k)| (k, id))
        .collect();
    let ids: Vec<Option<NodeId>> = crate::nodes::parsed_keys(fp)
        .iter()
        .map(|k| known.get(k).copied())
        .collect();
    fp.text
        .rows
        .iter()
        .filter_map(|r| {
            let id = match r.symbol {
                None => file,
                Some(i) => (*ids.get(i as usize)?)?,
            };
            Some((id, r.ident.clone(), r.comment.clone(), r.string.clone()))
        })
        .collect()
}

/// The bytes of a regular file of at most `max` bytes.
fn read_capped(path: &Path, max: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let m = std::fs::symlink_metadata(path).ok()?;
    if !m.file_type().is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

/// Write the words of `done` whose files the store still holds with the
/// same content; returns the rows written. The store must be held from the
/// check to the write, so no update comes between.
pub(crate) fn fill_write(store: &mut Store, done: &[FillFile]) -> Result<u64> {
    let mut keep = Vec::with_capacity(done.len());
    for f in done {
        if store.node(f.file)?.and_then(|n| n.content_hash) != Some(f.hash) {
            continue;
        }
        let mut now: Vec<NodeId> = store.symbols_of(f.file)?.iter().map(|s| s.id).collect();
        now.sort_unstable();
        if now == f.symbols {
            keep.push(f);
        }
    }
    if keep.is_empty() {
        return Ok(0);
    }
    let files: Vec<NodeId> = keep.iter().map(|f| f.file).collect();
    let rows: Vec<(NodeId, &str, &str, &str)> = keep
        .iter()
        .flat_map(|f| f.rows.iter())
        .map(|(id, i, c, s)| (*id, i.as_str(), c.as_str(), s.as_str()))
        .collect();
    store.write(|tx| {
        tx.delete_text_of_files(&files)?;
        tx.replace_text(&rows, &[])
    })?;
    Ok(rows.len() as u64)
}

/// The end of a fill: one segment, as a cold index leaves it, and the
/// table complete. Returns how long the merge took, ms. The merge is one
/// FTS5 `optimize`: merging in steps (`merge` with a negative page count)
/// held the store for less each time but took 60 to 70 times longer in all
/// on django (story #436).
pub(crate) fn fill_finish(store: &mut Store, cancel: &AtomicBool) -> Result<f64> {
    let t = std::time::Instant::now();
    store.optimize_text()?;
    let ms = t.elapsed().as_secs_f64() * 1e3;
    crate::cold::check(cancel)?;
    store.write(|tx| tx.set_meta(meta_key::TEXT_INDEX, "1"))?;
    Ok(ms)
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

    fn lines_of(src: &str, q: &str) -> (Vec<u32>, u32) {
        let s = word_stream(src.as_bytes(), &[(1, u32::MAX)]);
        word_lines(&s, &query_words(q, false))
    }

    #[test]
    fn a_whole_token_query_finds_the_token_with_sub_words() {
        let src = "impl AsRef<str> for X {}\nfn as_ref(&self) {}\nlet r = &x;\nas_of\n";
        // The row holds `asref` whole: the line with the token counts.
        assert_eq!(lines_of(src, "asref"), (vec![1], 1));
        // A sub-word finds the tokens holding it.
        assert_eq!(lines_of(src, "ref"), (vec![1, 2], 2));
    }

    #[test]
    fn a_camel_case_query_counts_its_words_in_order_only() {
        let src = "impl AsRef<str> for X {}\nfn as_ref(&self) {}\nlet r = &x as u8;\nref\n";
        // Not line 3 (`as` alone) or line 4 (`ref` alone).
        assert_eq!(lines_of(src, "AsRef"), (vec![1, 2], 2));
        // Words that never follow one another: each one's lines.
        assert_eq!(lines_of("as x\nref\n", "AsRef"), (vec![1, 2], 2));
        let s = word_stream(b"AsRefMut\nas_rest\nas_r\n", &[(1, 9)]);
        assert_eq!(word_lines(&s, &query_words("AsRe", true)), (vec![1, 2], 2));
    }

    #[test]
    fn rows_of_lines_follow_the_parser_doc_range() {
        let node = |id: u64, start_line: u32, end_line: u32| atlas_graph::NodeRow {
            id: NodeId(id),
            parent: None,
            kind: atlas_core::NodeKind::Symbol,
            subkind: Subkind(0),
            name: String::new(),
            path: atlas_core::RepoPath::root(),
            file: Some(NodeId(9)),
            start_line,
            end_line,
            lang: Lang::Rust,
            flags: atlas_core::NodeFlags::default(),
            content_hash: None,
        };
        let spans = [
            RowSpan {
                lines: (5, 12),
                doc: Some((1, 2)),
            },
            RowSpan {
                lines: (9, 10),
                doc: Some((7, 7)),
            },
        ];
        let rows = FileRows {
            file: NodeId(9),
            rows: line_rows(&spans, 14),
            ids: vec![NodeId(1), NodeId(2)],
        };
        // Lines 3 and 4 (an attribute, a blank line) are the file's.
        assert_eq!(
            rows.own_lines(&node(1, 5, 12)),
            [(1, 2), (5, 6), (8, 8), (11, 12)]
        );
        assert_eq!(rows.own_lines(&node(2, 9, 10)), [(7, 7), (9, 10)]);
        assert_eq!(rows.own_lines(&node(9, 1, 14)), [(3, 4), (13, 14)]);
        // A symbol stored after the rows were built: its definition.
        assert_eq!(rows.own_lines(&node(4, 2, 3)), [(2, 3)]);
    }
}
