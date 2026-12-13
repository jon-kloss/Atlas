//! Topic search (decision 0038, story #347): a plain word such as
//! "database" or "API" expanded into evidence Atlas can check without
//! running code, every match with the reasons it matched.
//!
//! A query names a topic of the [`TopicTable`] (by id, title or alias), or
//! falls back to the word itself ([`table::fallback`]). Each evidence query
//! adds [`Reason`]s to files; [`TopicSearch::finish`] merges them into one
//! [`TopicMatch`] per file, grouped by [`Strength`]:
//!
//! | Evidence | Strength | Source |
//! | --- | --- | --- |
//! | Kind of file ("data definition file") | Strong | `node.subkind` |
//! | Imports a listed package ("imports sqlx") | Strong | added by the caller ([`TopicSearch::add`]); `atlas-index` confirms imports by parsing |
//! | A folder on the path ("folder migrations/") | Likely | file paths |
//! | A word of the file name ("file name has db") | Likely | file paths |
//! | A word of a symbol's name ("name `get_db` has db") | Likely | the name index ([`NameIndex`]) |
//! | Identifier words in the code ("uses db") | Likely with two or more topic words in one file, else Mentioned | the text index, ident column |
//! | Comment words ("comment says database") | Mentioned | the text index, comment column |
//! | String words ("string says database") | Mentioned | the text index, string column |
//!
//! Words match whole index words only ([`atlas_core::text`]): `db` matches
//! `get_db` and `getDb` but never `dbg`. Generated and vendored files are
//! left out unless the topic asks for that kind.
//!
//! **Order.** Strength (Strong first), score descending, then node id
//! (signed, as stored). Reasons in a match: strength, then evidence kind,
//! then word, then node. The same store and query give the same result
//! whatever the order of the evidence or of the name index.
//!
//! **Missing evidence degrades.** Without a text index (meta `text_index`
//! not `1`) the text queries are skipped and reported unavailable
//! ([`SourceReport::available`]); a source the caller does not run is not
//! listed. An AI model is never involved.
//!
//! Nothing here reads files or a clock (the crate runs in WebAssembly):
//! `atlas-index` adds the import evidence, the lines of each reason and
//! the timings.

pub mod table;

use std::collections::{HashMap, HashSet};

use atlas_core::text::{lower, sub_words, tokens};
use atlas_core::{FileKind, NodeFlags, NodeId, NodeKind, Result};

use crate::db_err;
use crate::schema::meta_key;
use crate::search::NameIndex;
use crate::search::index::presence;
use crate::store::Store;
use crate::text::{Columns, TextQuery};

pub use table::{Ecosystem, Topic, TopicError, TopicTable};

/// How strongly a file matches. Orders Strong first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Strength {
    Strong,
    Likely,
    Mentioned,
}

impl Strength {
    pub const ALL: [Strength; 3] = [Strength::Strong, Strength::Likely, Strength::Mentioned];

    pub fn name(self) -> &'static str {
        match self {
            Strength::Strong => "Strong",
            Strength::Likely => "Likely",
            Strength::Mentioned => "Mentioned",
        }
    }
}

/// What was found. Words and names are lower case but for a symbol name,
/// which is as written.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Evidence {
    /// The file is of a kind the topic lists.
    Kind(FileKind),
    /// The file imports a package the topic lists (normalised name).
    Imports(String),
    /// A folder of the file's path is a topic folder or word.
    Folder(String),
    /// A word of the file name is a topic word or folder.
    FileName(String),
    /// A word of a symbol's short name is a topic word.
    Name { word: String, name: String },
    /// An identifier word in the code.
    Ident(String),
    /// A comment word.
    Comment(String),
    /// A string literal word.
    Text(String),
}

impl Evidence {
    /// Position in the reason order.
    fn rank(&self) -> u8 {
        match self {
            Evidence::Kind(_) => 0,
            Evidence::Imports(_) => 1,
            Evidence::Folder(_) => 2,
            Evidence::FileName(_) => 3,
            Evidence::Name { .. } => 4,
            Evidence::Ident(_) => 5,
            Evidence::Comment(_) => 6,
            Evidence::Text(_) => 7,
        }
    }

    /// The word or name the evidence is about.
    pub fn word(&self) -> &str {
        match self {
            Evidence::Kind(k) => kind_name(*k),
            Evidence::Imports(w)
            | Evidence::Folder(w)
            | Evidence::FileName(w)
            | Evidence::Ident(w)
            | Evidence::Comment(w)
            | Evidence::Text(w) => w,
            Evidence::Name { word, .. } => word,
        }
    }

    /// The strength of this evidence alone (identifier words may be
    /// raised to Likely by [`TopicSearch::finish`]).
    pub fn strength(&self) -> Strength {
        match self {
            Evidence::Kind(_) | Evidence::Imports(_) => Strength::Strong,
            Evidence::Folder(_) | Evidence::FileName(_) | Evidence::Name { .. } => Strength::Likely,
            Evidence::Ident(_) | Evidence::Comment(_) | Evidence::Text(_) => Strength::Mentioned,
        }
    }

    /// Weight in a match's score.
    fn weight(&self) -> f64 {
        match self {
            Evidence::Kind(_) => 10.0,
            Evidence::Imports(_) => 8.0,
            Evidence::Folder(_) => 5.0,
            Evidence::FileName(_) => 5.0,
            Evidence::Name { .. } => 3.0,
            Evidence::Ident(_) => 1.0,
            Evidence::Comment(_) => 0.75,
            Evidence::Text(_) => 0.5,
        }
    }

    /// Words a user reads: "imports sqlx", "folder migrations/".
    pub fn describe(&self) -> String {
        match self {
            Evidence::Kind(k) => format!("{} file", kind_name(*k)),
            Evidence::Imports(p) => format!("imports {p}"),
            Evidence::Folder(f) => format!("folder {f}/"),
            Evidence::FileName(w) => format!("file name has {w}"),
            Evidence::Name { word, name } => format!("name {name} has {word}"),
            Evidence::Ident(w) => format!("uses {w}"),
            Evidence::Comment(w) => format!("comment says {w}"),
            Evidence::Text(w) => format!("string says {w}"),
        }
    }
}

fn kind_name(k: FileKind) -> &'static str {
    match k {
        FileKind::Source => "source",
        FileKind::Test => "test",
        FileKind::Data => "data definition",
        FileKind::Config => "configuration",
        FileKind::Asset => "asset",
        FileKind::Doc => "documentation",
        FileKind::Generated => "generated",
        FileKind::Vendored => "vendored",
    }
}

/// Why a file matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reason {
    pub evidence: Evidence,
    /// Where it was seen: the file, or one of its symbols.
    pub node: NodeId,
    /// 1-based line, filled by a caller that reads the file.
    pub line: Option<u32>,
    /// How many places gave the same evidence in this file (symbols with
    /// the word in their name, imports of the package); at least 1.
    pub count: u32,
}

impl Reason {
    pub fn new(evidence: Evidence, node: NodeId) -> Reason {
        Reason {
            evidence,
            node,
            line: None,
            count: 1,
        }
    }

    fn order(&self) -> (u8, &str, i64) {
        (
            self.evidence.rank(),
            self.evidence.word(),
            self.node.as_i64(),
        )
    }
}

/// One file and why it matched.
#[derive(Clone, Debug, PartialEq)]
pub struct TopicMatch {
    pub file: NodeId,
    /// The file's path; empty when the store has no row for it.
    pub path: String,
    pub strength: Strength,
    pub score: f64,
    /// The reasons, best first, at most [`TopicOptions::max_reasons`].
    pub reasons: Vec<Reason>,
    /// Reasons left out by the cap.
    pub more_reasons: u32,
}

/// An evidence query.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Kinds,
    Paths,
    Names,
    Text,
    Imports,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Kinds => "kinds",
            Source::Paths => "paths",
            Source::Names => "names",
            Source::Text => "text",
            Source::Imports => "imports",
        }
    }
}

/// What one evidence query did.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceReport {
    pub source: Source,
    /// False when the store lacks what the query needs (no text index).
    pub available: bool,
    /// Reasons it added.
    pub found: u64,
    /// It stopped at a cap ([`TopicOptions::text_hits_per_word`] or the
    /// caller's): more evidence may exist.
    pub truncated: bool,
    /// Milliseconds, filled by a caller that has a clock.
    pub ms: Option<f64>,
    /// Why it is unavailable, or what the caller noted.
    pub note: String,
}

/// Limits of a topic query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TopicOptions {
    /// Matches returned (all are counted in [`TopicResult::counts`]).
    pub limit: usize,
    /// Reasons kept per match.
    pub max_reasons: usize,
    /// Text index hits read per topic word.
    pub text_hits_per_word: u32,
    /// Keep files whose only evidence is Mentioned.
    pub mentioned: bool,
}

impl Default for TopicOptions {
    fn default() -> Self {
        TopicOptions {
            limit: 200,
            max_reasons: 8,
            text_hits_per_word: 2_000,
            mentioned: true,
        }
    }
}

/// The answer to a topic query.
#[derive(Clone, Debug, PartialEq)]
pub struct TopicResult {
    /// The topic searched: from the table, or the fallback (empty id).
    pub topic: Topic,
    /// The word was not a topic: its own words were searched.
    pub fallback: bool,
    pub matches: Vec<TopicMatch>,
    /// Matching files per strength, before the limit.
    pub counts: [u64; 3],
    pub sources: Vec<SourceReport>,
}

/// The topic for `text`: the table's, or the fallback. `None` when the
/// text has no word to search.
pub fn resolve(table: &TopicTable, text: &str) -> Option<(Topic, bool)> {
    match table.find(text) {
        Some(t) => Some((t.clone(), false)),
        None => table::fallback(text).map(|t| (t, true)),
    }
}

/// The lower-cased index words of a name: each token and its sub-words.
/// A token that looks like a hash ([`hash_like`]) gives nothing: its digit
/// splits make false words (`cb17fc3db95f` would give `db`).
fn name_words(name: &str, out: &mut Vec<String>) {
    out.clear();
    for t in tokens(name) {
        if hash_like(t) {
            continue;
        }
        out.push(lower(t));
        sub_words(t, |w| out.push(lower(w)));
    }
}

/// 16 bytes or more and either all hex digits with at least one digit, or
/// two or more runs of digits: `cb17fc3db95f6d13`, `WBtRtedDbYEF8RXi4EwQ`.
/// `getOauth2AccessToken` (one run) is a name.
fn hash_like(t: &str) -> bool {
    if t.len() < 16 {
        return false;
    }
    let b = t.as_bytes();
    let hex = b.iter().all(u8::is_ascii_hexdigit) && b.iter().any(u8::is_ascii_digit);
    let runs = b
        .iter()
        .enumerate()
        .filter(|(i, c)| c.is_ascii_digit() && (*i == 0 || !b[i - 1].is_ascii_digit()))
        .count();
    hex || runs >= 2
}

/// Reasons gathered per file.
#[derive(Default)]
struct Acc {
    reasons: Vec<Reason>,
}

impl Acc {
    /// Keep one reason per evidence (kind and word); for the same evidence
    /// keep the smallest (name, node) so the choice does not depend on
    /// the order evidence arrives in, and count the repeats.
    fn add(&mut self, r: Reason) {
        let same = |a: &Evidence, b: &Evidence| match (a, b) {
            (Evidence::Name { word: x, .. }, Evidence::Name { word: y, .. }) => x == y,
            _ => a == b,
        };
        if let Some(o) = self
            .reasons
            .iter_mut()
            .find(|o| same(&o.evidence, &r.evidence))
        {
            o.count = o.count.saturating_add(r.count);
            let key = |x: &Reason| match &x.evidence {
                Evidence::Name { name, .. } => (name.clone(), x.node.as_i64()),
                _ => (String::new(), x.node.as_i64()),
            };
            if key(&r) < key(o) {
                let count = o.count;
                *o = r;
                o.count = count;
            }
        } else {
            self.reasons.push(r);
        }
    }
}

/// A topic query in steps, so a caller can time each and add its own
/// evidence. [`TopicSearch::run_store`] runs every store step.
pub struct TopicSearch<'a> {
    store: &'a Store,
    names: &'a NameIndex,
    pub topic: Topic,
    pub fallback: bool,
    pub opts: TopicOptions,
    files: HashMap<NodeId, Acc>,
    /// Generated or vendored files, left out of the result.
    excluded: HashSet<NodeId>,
    pub sources: Vec<SourceReport>,
    text_ready: Option<bool>,
}

impl<'a> TopicSearch<'a> {
    pub fn new(
        store: &'a Store,
        names: &'a NameIndex,
        topic: Topic,
        fallback: bool,
        opts: TopicOptions,
    ) -> TopicSearch<'a> {
        TopicSearch {
            store,
            names,
            topic,
            fallback,
            opts,
            files: HashMap::new(),
            excluded: HashSet::new(),
            sources: Vec::new(),
            text_ready: None,
        }
    }

    /// Whether the store's text index is complete (meta `text_index`).
    pub fn text_index(&mut self) -> Result<bool> {
        if let Some(r) = self.text_ready {
            return Ok(r);
        }
        let r = self.store.meta(meta_key::TEXT_INDEX)?.as_deref() == Some("1");
        self.text_ready = Some(r);
        Ok(r)
    }

    /// Whether `file` is generated or vendored and so left out of the
    /// result (known after [`TopicSearch::kinds`]).
    pub fn is_excluded(&self, file: NodeId) -> bool {
        self.excluded.contains(&file)
    }

    /// Whether `file` already has kind-of-file evidence (Strong).
    pub fn has_kind(&self, file: NodeId) -> bool {
        self.files.get(&file).is_some_and(|a| {
            a.reasons
                .iter()
                .any(|r| matches!(r.evidence, Evidence::Kind(_)))
        })
    }

    /// Add evidence found by the caller, with its report.
    pub fn add(&mut self, found: Vec<(NodeId, Reason)>, mut report: SourceReport) {
        report.found = found.len() as u64;
        for (file, r) in found {
            self.files.entry(file).or_default().add(r);
        }
        self.sources.push(report);
    }

    fn report(&mut self, source: Source, found: u64, truncated: bool) {
        self.sources.push(SourceReport {
            source,
            available: true,
            found,
            truncated,
            ms: None,
            note: String::new(),
        });
    }

    /// Every store step: kinds, paths, names, text.
    pub fn run_store(&mut self) -> Result<()> {
        self.kinds()?;
        self.paths();
        self.symbol_names();
        self.text()
    }

    /// Kind of file, and which files are generated or vendored. One pass
    /// over the file rows.
    pub fn kinds(&mut self) -> Result<()> {
        let wanted: Vec<u8> = self.topic.kinds.iter().map(|k| k.value()).collect();
        let keep_gen = self.topic.kinds.contains(&FileKind::Generated);
        let keep_vend = self.topic.kinds.contains(&FileKind::Vendored);
        let mut st = self
            .store
            .conn
            .prepare_cached("SELECT hash, subkind, flags FROM node WHERE kind = ?1")
            .map_err(db_err)?;
        let mut rows = st.query([NodeKind::File.value()]).map_err(db_err)?;
        let mut found = Vec::new();
        while let Some(r) = rows.next().map_err(db_err)? {
            let id = NodeId::from_i64(r.get::<_, i64>(0).map_err(db_err)?);
            let sub = r.get::<_, Option<i64>>(1).map_err(db_err)?.unwrap_or(0);
            let flags = NodeFlags(r.get::<_, Option<i64>>(2).map_err(db_err)?.unwrap_or(0) as u32);
            if (flags.contains(NodeFlags::GENERATED) && !keep_gen)
                || (flags.contains(NodeFlags::VENDORED) && !keep_vend)
            {
                self.excluded.insert(id);
            }
            if let Ok(s) = u8::try_from(sub)
                && wanted.contains(&s)
                && let Some(k) = FileKind::from_value(s)
            {
                found.push((id, Reason::new(Evidence::Kind(k), id)));
            }
        }
        drop(rows);
        drop(st);
        let n = found.len() as u64;
        for (f, r) in found {
            self.files.entry(f).or_default().add(r);
        }
        self.report(Source::Kinds, n, false);
        Ok(())
    }

    /// Folders and file names, from the paths in the name index.
    pub fn paths(&mut self) {
        let folders: HashSet<&str> = self
            .topic
            .folders
            .iter()
            .chain(&self.topic.words)
            .map(String::as_str)
            .collect();
        let names = self.names;
        let mut found = Vec::new();
        let mut words = Vec::new();
        for e in 0..names.len() {
            if !names.is_live(e) || !names.is_file(e) {
                continue;
            }
            let Ok(path) = std::str::from_utf8(names.full_text(e)) else {
                continue;
            };
            let id = names.id(e);
            let mut segs: Vec<&str> = path.split('/').collect();
            let file = segs.pop().unwrap_or_default();
            let mut seen: Vec<String> = Vec::new();
            for s in segs {
                let l = lower(s);
                if folders.contains(l.as_str()) && !seen.contains(&l) {
                    seen.push(l.clone());
                    found.push((id, Reason::new(Evidence::Folder(l), id)));
                }
            }
            // `.env` is named `env`; `.pre-commit-config.yaml` is
            // `pre-commit-config`.
            let base = file.strip_prefix('.').unwrap_or(file);
            let stem = base.rsplit_once('.').map_or(base, |(s, _)| s);
            name_words(stem, &mut words);
            let mut seen: Vec<&str> = Vec::new();
            for w in &words {
                if folders.contains(w.as_str()) && !seen.contains(&w.as_str()) {
                    seen.push(w);
                    found.push((id, Reason::new(Evidence::FileName(w.clone()), id)));
                }
            }
        }
        let n = found.len() as u64;
        for (f, r) in found {
            self.files.entry(f).or_default().add(r);
        }
        self.report(Source::Paths, n, false);
    }

    /// Symbols whose short name has a topic word.
    pub fn symbol_names(&mut self) {
        let wanted: Vec<(&str, u64)> = self
            .topic
            .words
            .iter()
            .filter(|w| w.is_ascii())
            .map(|w| (w.as_str(), presence(w.as_bytes())))
            .collect();
        let other: Vec<&str> = self
            .topic
            .words
            .iter()
            .filter(|w| !w.is_ascii())
            .map(String::as_str)
            .collect();
        const SHORT_BITS: u64 = (1 << 38) - 1;
        let names = self.names;
        let mut found = Vec::new();
        let mut words = Vec::new();
        for e in 0..names.len() {
            if !names.is_live(e) || names.is_file(e) {
                continue;
            }
            let mask = names.mask[e] & SHORT_BITS;
            let may = !other.is_empty() || wanted.iter().any(|(_, m)| mask & m == *m);
            if !may {
                continue;
            }
            let Some(owner) = names.owner(e) else {
                continue;
            };
            let Ok(short) = std::str::from_utf8(names.short_name(e)) else {
                continue;
            };
            name_words(short, &mut words);
            let mut seen: Vec<&str> = Vec::new();
            for w in &words {
                let hit = wanted.iter().any(|(x, _)| x == w) || other.contains(&w.as_str());
                if hit && !seen.contains(&w.as_str()) {
                    seen.push(w);
                    found.push((
                        names.id(owner),
                        Reason::new(
                            Evidence::Name {
                                word: w.clone(),
                                name: short.to_owned(),
                            },
                            names.id(e),
                        ),
                    ));
                }
            }
        }
        let n = found.len() as u64;
        for (f, r) in found {
            self.files.entry(f).or_default().add(r);
        }
        self.report(Source::Names, n, false);
    }

    /// Identifier, comment and string words from the text index: one query
    /// per topic word, at most [`TopicOptions::text_hits_per_word`] rows
    /// each (the best by BM25).
    pub fn text(&mut self) -> Result<()> {
        if !self.text_index()? {
            self.sources.push(SourceReport {
                source: Source::Text,
                available: false,
                found: 0,
                truncated: false,
                ms: None,
                note: "no text index (run `atlas index` with the text index on)".into(),
            });
            return Ok(());
        }
        let mut owner: HashMap<NodeId, Option<NodeId>> = HashMap::new();
        let mut st = self
            .store
            .conn
            .prepare_cached(
                "SELECT n.kind, f.hash FROM node n LEFT JOIN node f ON f.id = n.file \
                 WHERE n.hash = ?1",
            )
            .map_err(db_err)?;
        let mut found = Vec::new();
        let mut truncated = false;
        let words = self.topic.words.clone();
        for w in &words {
            let q = TextQuery {
                text: w.clone(),
                limit: self.opts.text_hits_per_word,
                columns: Columns::ALL,
                any: false,
                prefix_last: false,
            };
            let hits = self.store.search_text(&q)?;
            truncated |= hits.len() as u64 >= u64::from(self.opts.text_hits_per_word);
            for h in hits {
                let file = match owner.get(&h.node) {
                    Some(f) => *f,
                    None => {
                        let f = st
                            .query_row([h.node.as_i64()], |r| {
                                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
                            })
                            .map(|(k, f)| {
                                if k == i64::from(NodeKind::File.value()) {
                                    Some(h.node)
                                } else {
                                    f.map(NodeId::from_i64)
                                }
                            })
                            .or_else(|e| match e {
                                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                                e => Err(e),
                            })
                            .map_err(db_err)?;
                        owner.insert(h.node, f);
                        f
                    }
                };
                let Some(file) = file else { continue };
                if self.excluded.contains(&file) {
                    continue;
                }
                for (col, ev) in [
                    (Columns::IDENT, Evidence::Ident(w.clone())),
                    (Columns::COMMENT, Evidence::Comment(w.clone())),
                    (Columns::STRING, Evidence::Text(w.clone())),
                ] {
                    if h.columns.contains(col) {
                        found.push((file, Reason::new(ev, h.node)));
                    }
                }
            }
        }
        drop(st);
        let n = found.len() as u64;
        for (f, r) in found {
            self.files.entry(f).or_default().add(r);
        }
        self.report(Source::Text, n, truncated);
        Ok(())
    }

    /// Merge the evidence into matches, best first.
    pub fn finish(self) -> Result<TopicResult> {
        let mut all: Vec<TopicMatch> = Vec::with_capacity(self.files.len());
        for (file, acc) in self.files {
            if self.excluded.contains(&file) {
                continue;
            }
            let mut reasons = acc.reasons;
            // A word already in a symbol's name says nothing more as an
            // identifier.
            let named: HashSet<String> = reasons
                .iter()
                .filter_map(|r| match &r.evidence {
                    Evidence::Name { word, .. } => Some(word.clone()),
                    _ => None,
                })
                .collect();
            reasons.retain(|r| !matches!(&r.evidence, Evidence::Ident(w) if named.contains(w)));
            let idents = reasons
                .iter()
                .filter(|r| matches!(r.evidence, Evidence::Ident(_)))
                .count();
            let strength_of = |r: &Reason| match r.evidence {
                Evidence::Ident(_) if idents >= 2 => Strength::Likely,
                _ => r.evidence.strength(),
            };
            let Some(strength) = reasons.iter().map(strength_of).min() else {
                continue;
            };
            if strength == Strength::Mentioned && !self.opts.mentioned {
                continue;
            }
            // Sorted first, so the score is summed in one order whatever
            // the order evidence arrived in.
            reasons.sort_by(|a, b| {
                strength_of(a)
                    .cmp(&strength_of(b))
                    .then_with(|| a.order().cmp(&b.order()))
            });
            let mut words: Vec<&str> = reasons.iter().map(|r| r.evidence.word()).collect();
            words.sort_unstable();
            words.dedup();
            let score: f64 = reasons
                .iter()
                .map(|r| {
                    let extra = f64::from(r.count.saturating_sub(1).min(6)) * 0.5;
                    r.evidence.weight() * (1.0 + extra / 3.0)
                })
                .sum::<f64>()
                + 0.5 * (words.len().saturating_sub(1).min(6)) as f64;
            let more = reasons.len().saturating_sub(self.opts.max_reasons);
            reasons.truncate(self.opts.max_reasons);
            all.push(TopicMatch {
                file,
                path: String::new(),
                strength,
                score,
                reasons,
                more_reasons: more as u32,
            });
        }
        all.sort_by(|a, b| {
            a.strength
                .cmp(&b.strength)
                .then(b.score.total_cmp(&a.score))
                .then(a.file.as_i64().cmp(&b.file.as_i64()))
        });
        let mut counts = [0u64; 3];
        for m in &all {
            counts[m.strength as usize] += 1;
        }
        all.truncate(self.opts.limit);
        for m in &mut all {
            if let Some(n) = self.store.node(m.file)? {
                m.path = String::from_utf8_lossy(n.path.as_bytes()).into_owned();
            }
        }
        Ok(TopicResult {
            topic: self.topic,
            fallback: self.fallback,
            matches: all,
            counts,
            sources: self.sources,
        })
    }
}

/// A whole topic query over the store: every store evidence step, no
/// imports, no lines, no timings. `None` when `text` has no word to search.
pub fn search(
    store: &Store,
    names: &NameIndex,
    table: &TopicTable,
    text: &str,
    opts: TopicOptions,
) -> Result<Option<TopicResult>> {
    let Some((topic, fallback)) = resolve(table, text) else {
        return Ok(None);
    };
    let mut s = TopicSearch::new(store, names, topic, fallback, opts);
    s.run_store()?;
    s.finish().map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_give_no_words_but_names_with_one_number_do() {
        assert!(hash_like("cb17fc3db95f6d139afc9d31a8e93293"));
        assert!(hash_like("WBtRtedDbYEF8RXi4EwQ"));
        assert!(!hash_like("getOauth2AccessToken"));
        assert!(!hash_like("OAuth2LoginController"));
        assert!(!hash_like("abcdefabcdefabcdef"));
        assert!(!hash_like("a1b2c3"));
        let mut w = Vec::new();
        name_words("getOauth2AccessToken", &mut w);
        assert!(w.contains(&"oauth".to_owned()));
        name_words("Xiaolai-Regular-cb17fc3db95f6d139afc9d31a8e93293", &mut w);
        assert!(!w.contains(&"db".to_owned()));
    }
}
