//! Topic search on an indexed folder (decision 0038, story #347): the
//! parts that read files. Loads a project's `.atlas/topics.toml`, adds the
//! import evidence (packages a file imports, confirmed by parsing it),
//! times each evidence query and fills the line of each reason shown.
//!
//! The topic table and the store queries are in `atlas_graph::topic`.
//!
//! **Repository data.** `.atlas/topics.toml` is read only as a regular file
//! (never through a link), at most [`MAX_FILE_BYTES`], and parsed strictly;
//! a bad file is reported in [`Loaded::error`] and the shipped table is
//! used. Its folder names are compared with stored paths, never opened.
//! Files are read only at their stored path under the root, never through
//! a link ([`crate::text`] does the same). Parsing runs the compiled
//! grammars only; the repository's code is never run.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

use atlas_core::text::{keep, lower, tokens};
use atlas_core::{ImportForm, NodeId, NodeKind, Result};
use atlas_graph::search::NameIndex;
use atlas_graph::text::{Columns, TextQuery};
use atlas_graph::topic::table::MAX_FILE_BYTES;
use atlas_graph::topic::{
    Ecosystem, Evidence, Reason, Source, SourceReport, TopicOptions, TopicResult, TopicSearch,
    TopicTable, resolve,
};
use atlas_graph::{NodeRow, Store};
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file};
use rayon::prelude::*;

use crate::text::{doc_start, own_lines, read_regular};

/// Where a project keeps its topics, under the root.
pub const PROJECT_FILE: &str = ".atlas/topics.toml";

/// Text index rows read per package to find files that may import it.
pub const IMPORT_HITS_PER_PACKAGE: u32 = 1_000;
/// Candidate files looked at most to confirm imports, per query.
pub const MAX_IMPORT_FILES: usize = 4_000;
/// Candidate files parsed again at most per query (those not in the parse
/// cache); the rest are left out and the source reported capped.
pub const MAX_PARSED_FILES: usize = 1_000;

/// The table for a folder.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub table: TopicTable,
    /// The project file was found and applied.
    pub project: bool,
    /// Why the project file was not used, when it exists but is bad.
    pub error: Option<String>,
}

/// The shipped table with `root/.atlas/topics.toml` applied when it is a
/// readable, valid regular file. Never fails: a bad file is reported.
pub fn load_table(root: &Path) -> Loaded {
    let shipped = || TopicTable::shipped();
    let path = root.join(PROJECT_FILE);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Loaded {
                table: shipped(),
                project: false,
                error: None,
            };
        }
        Err(e) => {
            return Loaded {
                table: shipped(),
                project: false,
                error: Some(format!("{PROJECT_FILE}: {e}")),
            };
        }
    };
    let refuse = |why: String| Loaded {
        table: shipped(),
        project: false,
        error: Some(format!("{PROJECT_FILE}: {why}")),
    };
    // The folder holding it must not be a link either: `.atlas` could
    // point anywhere.
    let dir_is_link = std::fs::symlink_metadata(root.join(".atlas"))
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false);
    if dir_is_link || !meta.file_type().is_file() {
        return refuse("not a regular file (links are not followed)".into());
    }
    if meta.len() > MAX_FILE_BYTES as u64 {
        return refuse(format!("larger than {MAX_FILE_BYTES} bytes"));
    }
    let mut bytes = Vec::new();
    let file = match std::fs::File::open(&path) {
        Ok(f) => f,
        Err(e) => return refuse(e.to_string()),
    };
    // The file opened must be the one checked: a link swapped in between
    // would be followed by `open`.
    if !same_file(&meta, &file) {
        return refuse("changed while being read (links are not followed)".into());
    }
    let read = file.take(MAX_FILE_BYTES as u64 + 1).read_to_end(&mut bytes);
    if let Err(e) = read {
        return refuse(e.to_string());
    }
    if bytes.len() > MAX_FILE_BYTES {
        return refuse(format!("larger than {MAX_FILE_BYTES} bytes"));
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return refuse("not UTF-8".into());
    };
    match TopicTable::with_project(&text) {
        Ok(table) => Loaded {
            table,
            project: true,
            error: None,
        },
        Err(e) => refuse(e.0),
    }
}

/// Whether the open `file` is the one `checked` described.
fn same_file(checked: &std::fs::Metadata, file: &std::fs::File) -> bool {
    let Ok(m) = file.metadata() else {
        return false;
    };
    if !m.file_type().is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        m.dev() == checked.dev() && m.ino() == checked.ino()
    }
    #[cfg(not(unix))]
    {
        m.len() == checked.len()
    }
}

fn ms(t: Instant) -> Option<f64> {
    Some(t.elapsed().as_secs_f64() * 1e3)
}

/// A topic query on `store` with every evidence source, timed, and the
/// lines of the reasons of the returned matches read from the files under
/// `root`. `None` when `text` has no word to search.
pub fn search(
    store: &Store,
    root: &Path,
    names: &NameIndex,
    table: &TopicTable,
    text: &str,
    opts: TopicOptions,
) -> Result<Option<TopicResult>> {
    let Some((topic, fallback)) = resolve(table, text) else {
        return Ok(None);
    };
    let mut s = TopicSearch::new(store, names, topic, fallback, opts);
    let steps: [fn(&mut TopicSearch<'_>) -> Result<()>; 4] = [
        |s| s.kinds(),
        |s| {
            s.paths();
            Ok(())
        },
        |s| {
            s.symbol_names();
            Ok(())
        },
        |s| s.text(),
    ];
    for step in steps {
        let t = Instant::now();
        step(&mut s)?;
        if let Some(r) = s.sources.last_mut() {
            r.ms = ms(t);
        }
    }
    let t = Instant::now();
    let (found, mut report) = imports(store, root, &mut s)?;
    report.ms = ms(t);
    s.add(found, report);
    let mut result = s.finish()?;
    fill_lines(store, root, &mut result)?;
    Ok(Some(result))
}

/// The package an import names in `eco`, normalised; `None` for a
/// relative or local import.
pub fn package_of(
    eco: Ecosystem,
    module: &str,
    first_name: Option<&str>,
    level: u8,
) -> Option<String> {
    let root = match eco {
        Ecosystem::Cargo => {
            let m = module.trim_start_matches("::");
            let seg = m.split("::").next().unwrap_or_default();
            let seg = if seg.is_empty() {
                first_name.unwrap_or_default()
            } else {
                seg
            };
            if matches!(seg, "" | "crate" | "self" | "super" | "Self") {
                return None;
            }
            seg.to_owned()
        }
        Ecosystem::Pypi => {
            if level > 0 {
                return None;
            }
            module.split('.').next().unwrap_or_default().to_owned()
        }
        Ecosystem::Npm => {
            let m = module.strip_prefix("node:").unwrap_or(module);
            if m.is_empty() || m.starts_with('.') || m.starts_with('/') {
                return None;
            }
            let mut parts = m.split('/');
            let first = parts.next().unwrap_or_default();
            if first.starts_with('@') {
                match parts.next() {
                    Some(second) if !second.is_empty() => format!("{first}/{second}"),
                    _ => return None,
                }
            } else {
                first.to_owned()
            }
        }
    };
    (!root.is_empty()).then(|| eco.normal(&root))
}

/// Files that import one of the topic's packages. Candidates come from the
/// text index (files whose identifiers or strings hold every word of the
/// package name); each one's imports are read from the parse cache (an
/// index run with references stores them) or, at most
/// [`MAX_PARSED_FILES`], by parsing it again, and compared. A package named
/// like one of the repository's own units is skipped, and so is a file
/// already Strong by its kind (parsing it would add no strength; on django
/// "tests" it saved parsing about 2,000 test files). Without a text index
/// the source is unavailable.
fn imports(
    store: &Store,
    root: &Path,
    s: &mut TopicSearch<'_>,
) -> Result<(Vec<(NodeId, Reason)>, SourceReport)> {
    let mut report = SourceReport {
        source: Source::Imports,
        available: true,
        found: 0,
        truncated: false,
        ms: None,
        note: String::new(),
    };
    if s.topic.packages.is_empty() {
        return Ok((Vec::new(), report));
    }
    if !s.text_index()? {
        report.available = false;
        report.note = "no text index to find candidate files".into();
        return Ok((Vec::new(), report));
    }
    // file -> packages it may import.
    let mut cands: BTreeMap<i64, (NodeRow, BTreeSet<String>)> = BTreeMap::new();
    let mut rows: BTreeMap<i64, Option<NodeRow>> = BTreeMap::new();
    let mut skipped: BTreeSet<i64> = BTreeSet::new();
    // The repository's own units are not packages it uses: every django
    // file imports `django`.
    let mut units = Vec::new();
    store.for_each_node(&[NodeKind::Unit], |n| units.push(n.name))?;
    let packages: Vec<(Ecosystem, String)> = s
        .topic
        .all_packages()
        .filter(|(e, p)| !units.iter().any(|u| e.normal(u) == *p))
        .map(|(e, p)| (e, p.to_owned()))
        .collect();
    for (eco, pkg) in &packages {
        let words: Vec<String> = tokens(pkg).map(lower).filter(|w| keep(w)).collect();
        if words.is_empty() {
            continue;
        }
        let q = TextQuery {
            text: words.join(" "),
            limit: IMPORT_HITS_PER_PACKAGE,
            columns: Columns::IDENT.union(Columns::STRING),
            any: false,
            prefix_last: false,
        };
        let hits = store.search_text(&q)?;
        report.truncated |= hits.len() as u64 >= u64::from(IMPORT_HITS_PER_PACKAGE);
        for h in hits {
            let file = match store.node(h.node)? {
                Some(n) if n.kind == NodeKind::File => n.id,
                Some(n) => match n.file {
                    Some(f) => f,
                    None => continue,
                },
                None => continue,
            };
            let row = match rows.get(&file.as_i64()) {
                Some(r) => r.clone(),
                None => {
                    let r = store.node(file)?;
                    rows.insert(file.as_i64(), r.clone());
                    r
                }
            };
            let Some(row) = row else { continue };
            if Ecosystem::of(row.lang) != Some(*eco) || s.is_excluded(row.id) {
                continue;
            }
            // Already Strong by its kind: parsing it adds no strength.
            if s.has_kind(row.id) {
                skipped.insert(row.id.as_i64());
                continue;
            }
            if !cands.contains_key(&file.as_i64()) && cands.len() >= MAX_IMPORT_FILES {
                report.truncated = true;
                continue;
            }
            cands
                .entry(file.as_i64())
                .or_insert_with(|| (row, BTreeSet::new()))
                .1
                .insert(pkg.clone());
        }
    }
    if cands.is_empty() {
        return Ok((Vec::new(), report));
    }
    let queries = match queries() {
        Ok(q) => q,
        Err(e) => {
            report.available = false;
            report.note = format!("grammars unavailable: {e}");
            return Ok((Vec::new(), report));
        }
    };
    // The parse cache first: an index run with references (`--links`)
    // stored every file's imports under its content hash.
    let mut found: Vec<(NodeId, Reason)> = Vec::new();
    let mut misses: Vec<&(NodeRow, BTreeSet<String>)> = Vec::new();
    let mut cached = 0usize;
    for c in cands.values() {
        let (row, pkgs) = c;
        let fingerprint = queries.fingerprint_with_refs(row.lang);
        let hit = match (row.content_hash, fingerprint) {
            (Some(h), f) if f != 0 => store
                .cache_get(&h, row.lang, f)?
                .and_then(|p| crate::cache::decode_payload(&p)),
            _ => None,
        };
        match hit {
            Some(fp) => {
                cached += 1;
                found.extend(imports_in(row, pkgs, &fp));
            }
            None => misses.push(c),
        }
    }
    if misses.len() > MAX_PARSED_FILES {
        misses.truncate(MAX_PARSED_FILES);
        report.truncated = true;
    }
    // Parsed in parallel; the result keeps the candidates' order.
    let per_file: Vec<Option<Vec<(NodeId, Reason)>>> = misses
        .par_iter()
        .map_init(
            || {
                let mut ctx = ThreadCtx::new(queries);
                ctx.refs = true;
                ctx.count_lines = false;
                ctx
            },
            |ctx, (row, pkgs)| confirm(ctx, root, row, pkgs),
        )
        .collect();
    let parsed = per_file.iter().filter(|f| f.is_some()).count();
    found.extend(per_file.into_iter().flatten().flatten());
    report.note = format!(
        "{} candidate files: {cached} from the parse cache, {parsed} parsed; \
         {} already strong by kind not parsed",
        cands.len(),
        skipped.len()
    );
    Ok((found, report))
}

/// The grammars, compiled once per process.
fn queries() -> std::result::Result<&'static Queries, String> {
    static Q: OnceLock<std::result::Result<Queries, String>> = OnceLock::new();
    Q.get_or_init(Queries::new).as_ref().map_err(Clone::clone)
}

/// The packages of `pkgs` that the file of `row` imports, by parsing it.
/// `None` when the file cannot be read or no longer has the stored
/// content.
fn confirm(
    ctx: &mut ThreadCtx<'_>,
    root: &Path,
    row: &NodeRow,
    pkgs: &BTreeSet<String>,
) -> Option<Vec<(NodeId, Reason)>> {
    let bytes = read_regular(&row.path.to_os(root));
    if bytes.is_empty() {
        return None;
    }
    // Lines must match the store: a file changed since the index is left.
    if row
        .content_hash
        .is_some_and(|h| *blake3::hash(&bytes).as_bytes() != h)
    {
        return None;
    }
    let fp = extract_file(ctx, row.lang, &bytes);
    Some(imports_in(row, pkgs, &fp))
}

/// The packages of `pkgs` that a parse of the file of `row` imports.
fn imports_in(row: &NodeRow, pkgs: &BTreeSet<String>, fp: &FileParse) -> Vec<(NodeId, Reason)> {
    let Some(eco) = Ecosystem::of(row.lang) else {
        return Vec::new();
    };
    // Rust: `mod config;` makes `config::x` local, not the crate.
    let local: BTreeSet<String> = fp
        .refs
        .imports
        .iter()
        .filter(|i| i.form == ImportForm::ModDecl)
        .flat_map(|i| {
            i.names
                .iter()
                .map(|n| n.name.clone())
                .chain(std::iter::once(i.module.clone()))
        })
        .map(|n| eco.normal(&n))
        .collect();
    let mut seen: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    for i in &fp.refs.imports {
        if i.form == ImportForm::ModDecl {
            continue;
        }
        let first = i.names.first().map(|n| n.name.as_str());
        let Some(p) = package_of(eco, &i.module, first, i.level) else {
            continue;
        };
        if pkgs.contains(&p) && !local.contains(&p) {
            let e = seen.entry(p).or_insert((i.line, 0));
            e.0 = e.0.min(i.line);
            e.1 += 1;
        }
    }
    seen.into_iter()
        .map(|(p, (line, count))| {
            let mut r = Reason::new(Evidence::Imports(p), row.id);
            r.line = Some(line);
            r.count = count;
            (row.id, r)
        })
        .collect()
}

/// Where a word counts in a line, by evidence: an identifier anywhere, a
/// comment word after a comment mark, a string word after a quote. The
/// file is not parsed again, so this is a guess that prefers such a line
/// and falls back to the first line with the word.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Any,
    Comment,
    Quoted,
}

/// The first line in `ranges` holding `word` as an index word (a token
/// lower-cased, or one of its sub-words), preferring one where it is in
/// the `place` the evidence names.
fn word_line(bytes: &[u8], ranges: &[(u32, u32)], word: &str, place: Place) -> Option<u32> {
    let text = String::from_utf8_lossy(bytes);
    let mut first = None;
    for (i, line) in text.split('\n').enumerate() {
        let n = u32::try_from(i + 1).unwrap_or(u32::MAX);
        if !ranges.iter().any(|(s, e)| *s <= n && n <= *e) {
            continue;
        }
        let from = match place {
            Place::Any => Some(0),
            Place::Comment => ["//", "#", "/*", "--", "<!--"]
                .iter()
                .filter_map(|m| line.find(m))
                .min()
                .or_else(|| line.trim_start().starts_with('*').then_some(0)),
            Place::Quoted => ['"', '\'', '`'].iter().filter_map(|q| line.find(*q)).min(),
        };
        let mut found_at = None;
        let mut at = 0;
        for t in tokens(line) {
            let pos = line[at..].find(t).map_or(at, |p| at + p);
            at = pos + t.len();
            let mut hit = lower(t) == word;
            atlas_core::text::sub_words(t, |w| hit |= lower(w) == word);
            if hit {
                found_at = Some(pos);
                if from.is_some_and(|f| pos >= f) {
                    return Some(n);
                }
            }
        }
        if found_at.is_some() && first.is_none() {
            first = Some(n);
        }
    }
    first
}

/// A symbol's lines (from its doc comment) and id.
type Span = (u32, u32, NodeId);

/// Fill the line of each shown reason that has one: a symbol's first line
/// for a name, and for identifier, comment and string words the first line
/// of the reason's own lines holding the word ([`word_line`]). One read
/// per file.
fn fill_lines(store: &Store, root: &Path, result: &mut TopicResult) -> Result<()> {
    for m in &mut result.matches {
        let wants_file = m.reasons.iter().any(|r| {
            r.line.is_none()
                && matches!(
                    r.evidence,
                    Evidence::Ident(_) | Evidence::Comment(_) | Evidence::Text(_)
                )
        });
        let mut file: Option<(Vec<u8>, Vec<Span>)> = None;
        for r in &mut m.reasons {
            if r.line.is_some() {
                continue;
            }
            match &r.evidence {
                Evidence::Name { .. } => {
                    r.line = store.node(r.node)?.map(|n| n.start_line).filter(|l| *l > 0);
                }
                Evidence::Ident(w) | Evidence::Comment(w) | Evidence::Text(w) if wants_file => {
                    let place = match &r.evidence {
                        Evidence::Comment(_) => Place::Comment,
                        Evidence::Text(_) => Place::Quoted,
                        _ => Place::Any,
                    };
                    if file.is_none() {
                        let Some(frow) = store.node(m.file)? else {
                            break;
                        };
                        let bytes = read_regular(&frow.path.to_os(root));
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        let lines: Vec<&str> = text.split('\n').collect();
                        let spans = store
                            .symbols_of(m.file)?
                            .into_iter()
                            .map(|s| (doc_start(&lines, s.start_line), s.end_line, s.id))
                            .collect();
                        file = Some((bytes, spans));
                    }
                    let Some((bytes, spans)) = &file else { break };
                    let Some(node) = store.node(r.node)? else {
                        continue;
                    };
                    let own = own_lines(&node, spans);
                    // A comment just above a nested symbol may belong to
                    // the outer row: then look in the node's whole range.
                    r.line = word_line(bytes, &own, w, place).or_else(|| {
                        let whole = if node.kind == NodeKind::File {
                            (1, u32::MAX)
                        } else {
                            (node.start_line, node.end_line)
                        };
                        word_line(bytes, &[whole], w, place)
                    });
                }
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_roots_per_ecosystem() {
        use Ecosystem::*;
        assert_eq!(
            package_of(Cargo, "sqlx::postgres", None, 0).as_deref(),
            Some("sqlx")
        );
        assert_eq!(
            package_of(Cargo, "", Some("tokio_postgres"), 0).as_deref(),
            Some("tokio_postgres")
        );
        assert_eq!(
            package_of(Cargo, "::serde", None, 0).as_deref(),
            Some("serde")
        );
        assert_eq!(package_of(Cargo, "crate::db", None, 0), None);
        assert_eq!(package_of(Cargo, "super::x", None, 0), None);
        assert_eq!(
            package_of(Pypi, "sqlalchemy.orm", None, 0).as_deref(),
            Some("sqlalchemy")
        );
        assert_eq!(package_of(Pypi, "models", None, 1), None);
        assert_eq!(
            package_of(Pypi, "PIL.Image", None, 0).as_deref(),
            Some("pil")
        );
        assert_eq!(
            package_of(Npm, "@prisma/client/runtime", None, 0).as_deref(),
            Some("@prisma/client")
        );
        assert_eq!(
            package_of(Npm, "lodash/fp", None, 0).as_deref(),
            Some("lodash")
        );
        assert_eq!(package_of(Npm, "node:fs", None, 0).as_deref(), Some("fs"));
        assert_eq!(package_of(Npm, "./db", None, 0), None);
        assert_eq!(package_of(Npm, "/abs", None, 0), None);
        assert_eq!(package_of(Npm, "@scope", None, 0), None);
    }

    #[test]
    fn word_lines_prefer_the_place_of_the_evidence() {
        let src = b"class Ledger:\n    x = \"ledger\"  # the ledger\n    getDb = 1\n// db here\n";
        let all = [(1, 10)];
        assert_eq!(word_line(src, &all, "ledger", Place::Any), Some(1));
        assert_eq!(word_line(src, &all, "ledger", Place::Quoted), Some(2));
        assert_eq!(word_line(src, &all, "ledger", Place::Comment), Some(2));
        assert_eq!(word_line(src, &all, "db", Place::Any), Some(3));
        assert_eq!(word_line(src, &all, "db", Place::Comment), Some(4));
        // Not in a comment anywhere: the first line with the word.
        assert_eq!(word_line(src, &all, "getdb", Place::Comment), Some(3));
        assert_eq!(word_line(src, &[(2, 2)], "db", Place::Any), None);
        assert_eq!(word_line(src, &all, "dbg", Place::Any), None);
    }
}
