//! The resolve stage (SDD 18.2 stage 4, story #301): after a cold index,
//! turn every file's imports and references into edges, edge sites and the
//! name index, deterministically.
//!
//! [`index_links`] is a separate call with its own [`LinkEvent`] and
//! [`LinkSummary`]: the types of [`crate::index_cold`] are matched
//! exhaustively in `atlas-app`, which keeps calling `index_cold` only
//! (open question Q1). `atlas index --links` runs both.
//!
//! Two passes over the files, both in batches of [`LinkOptions::batch_files`]
//! files in path order:
//!
//! 1. **Read.** Each parsed file's [`FileParse`] comes from the parse cache
//!    by its stored content hash (the entry with references, which the cold
//!    index writes when [`crate::IndexOptions::refs`] is on), or is parsed
//!    again on a miss. Its symbols get their stored ids by identity key,
//!    as the cold index gave them. Only the symbols, the imports and the
//!    `Inherit` references are kept, for the symbol table and the language
//!    resolvers' `prepare`.
//! 2. **Resolve and write.** Each batch's references are read again, the
//!    files are resolved on the worker pool, and the rows are written in
//!    one transaction per batch, in file order. A file whose rows are
//!    already what the store holds is not written, so a second run on an
//!    unchanged store changes no row.
//!
//! So at most one batch of calls and type uses is in memory at a time;
//! symbols, imports and `Inherit` references of every file are held for the
//! whole run.
//!
//! References always come from the content the index stored: the cache
//! entry is looked up by the stored hash, so a file edited since the index
//! still resolves as it was indexed (its symbols in the store are that
//! version's too). Only on a cache miss are the bytes read again; if they
//! no longer match the stored hash the file gets no references and is
//! counted in [`LinkSummary::stale`]. Re-run the index to pick up edits.
//! Edges, sites and names of files that are no longer in the store are
//! deleted first, in their own transaction.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use atlas_core::identity::SymbolKey;
use atlas_core::refs::{mention_key, name_key};
use atlas_core::{
    AtlasError, Confidence, FileRefs, Lang, NodeFlags, NodeId, NodeKind, RepoPath, Result,
    SymbolKind,
};
use atlas_graph::SiteRow;
use atlas_graph::calls::FileCalls;
use atlas_graph::schema::meta_key;
use atlas_graph::{EdgeRow, NodeRow, Store};
use atlas_parse::{CacheKey, FileParse, ParseCache, Queries, ThreadCtx, extract_file};
use atlas_resolve::core::{
    FileEdges, FileInput, LangResolver, PreparedSet, Registry, Repo, ResolveStats, SymbolIn,
    SymbolTable, UnitIn, resolve_file_with,
};
use atlas_resolve::lang::Manifests;
use atlas_resolve::scip::{self, ScipIndex, import::merge_file_edges};
use rayon::prelude::*;

use crate::cache::{StoreCache, flush, now_secs};
use crate::cold::{BATCH_FILES, CANCELLED, WORKER_STACK};
use crate::nodes::{known_keys, parsed_keys};
use crate::scip_import::{self, CoverFile, ScipSummary};

/// A file read again on a cache miss is read up to this many bytes; a
/// longer one cannot match its stored hash and counts as stale.
const MAX_READ_BYTES: u64 = 64 << 20;

/// Flags of a file the parse stage did not read.
pub(crate) const UNPARSED: NodeFlags = NodeFlags(
    NodeFlags::NOT_PARSED.0
        | NodeFlags::GENERATED.0
        | NodeFlags::VENDORED.0
        | NodeFlags::MINIFIED.0
        | NodeFlags::SYMLINK.0,
);

/// The file flags links depend on: whether the parse stage read the file
/// ([`UNPARSED`], which [`has_refs`] reads). No language resolver reads a
/// file's flags ([`atlas_resolve::core::FileInput::flags`] is carried, not
/// looked at), so a change of any other flag (`PARSE_ERRORS` after a save
/// with a syntax error, say) changes no link: an update keeps the resolver
/// state and re-resolves the file alone (story #438).
pub(crate) fn link_flags(f: NodeFlags) -> u32 {
    f.bits() & UNPARSED.bits()
}

/// How to run the resolve stage.
pub struct LinkOptions {
    /// Workers; 0 means the core count minus one (SDD 18.6).
    pub threads: usize,
    /// The language resolvers, given the repository's manifests (read by
    /// the stage from the stored manifest files). [`LinkOptions::new`] uses
    /// [`atlas_resolve::lang::all`]; [`no_resolvers`] gives the baseline.
    pub resolvers: fn(Arc<Manifests>) -> Vec<Box<dyn LangResolver>>,
    /// Files per batch and per write transaction; 0 is taken as 1.
    pub batch_files: usize,
    /// Read parse results from the parse cache and store the ones parsed
    /// again. Off only to measure.
    pub parse_cache: bool,
    /// Run the measure stage ([`crate::measure`]) after the resolve stage
    /// and report it in [`LinkSummary::measure`].
    pub measure: bool,
    /// A SCIP index file whose definitions and references become `Exact`
    /// edges for the files it covers (story #309). The file is only read.
    pub scip: Option<PathBuf>,
}

impl LinkOptions {
    /// Every language resolver `atlas-resolve` has, default threads and
    /// batches.
    pub fn new() -> Self {
        LinkOptions {
            threads: 0,
            resolvers: atlas_resolve::lang::all,
            batch_files: BATCH_FILES,
            parse_cache: true,
            measure: true,
            scip: None,
        }
    }
}

/// No language resolver: only the language-neutral steps run.
pub fn no_resolvers(_: Arc<Manifests>) -> Vec<Box<dyn LangResolver>> {
    Vec::new()
}

impl Default for LinkOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// Which pass a [`LinkEvent::Progress`] counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkPass {
    /// Reading symbols and imports.
    Read,
    /// Resolving references and writing rows.
    Resolve,
}

/// What the resolve stage reports, on the caller's thread.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkEvent {
    /// The stage started; `files` file rows will be resolved.
    Started {
        files: u64,
    },
    /// After each batch of a pass.
    Progress {
        pass: LinkPass,
        done: u64,
        total: u64,
    },
    Finished(LinkSummary),
    Failed(AtlasError),
}

/// What a finished run did. Counts describe what the store holds after it;
/// timings are milliseconds and never stored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkSummary {
    /// File rows in the store.
    pub files: u64,
    /// Files whose references were read and resolved.
    pub files_resolved: u64,
    /// Files whose parse is not in the cache and whose bytes no longer
    /// match their stored hash: no references.
    pub stale: u64,
    /// Files whose parse has symbols the store lacks (the store was written
    /// by an older extractor; index again): no references.
    pub unmatched: u64,
    /// Files whose rows changed and were written.
    pub files_written: u64,
    /// Parse results read from the cache, and parsed again, over both
    /// passes.
    pub cache_hits: u64,
    pub cache_misses: u64,
    /// References read.
    pub references: u64,
    /// Imports read.
    pub imports: u64,
    /// Edges and sites the run's files own (written or already stored).
    pub edges: u64,
    pub sites: u64,
    /// Name index rows (distinct names per file): referenced and imported
    /// names, and mentions under `mention_key` (bug #395).
    pub ref_names: u64,
    /// References that gave at least one edge, by the confidence of the
    /// step that answered, indexed by [`Confidence::value`].
    pub by_confidence: [u64; 4],
    /// References with no definition found.
    pub unresolved: u64,
    /// Manifest files read for the language resolvers.
    pub manifests: u64,
    /// Edges of files no longer in the store, deleted.
    pub deleted_files: u64,
    pub threads: usize,
    pub read_ms: f64,
    pub resolve_ms: f64,
    pub write_ms: f64,
    pub total_ms: f64,
    /// Per language and reference kind.
    pub stats: ResolveStats,
    /// The measure stage, when [`LinkOptions::measure`] was on.
    pub measure: Option<Box<crate::measure::MeasureSummary>>,
    /// What the SCIP import did; `None` without [`LinkOptions::scip`].
    /// `by_confidence` and `stats` count the resolver's work, including
    /// for files whose edges SCIP then replaced.
    pub scip: Option<Box<ScipSummary>>,
}

impl LinkSummary {
    /// Share of references resolved at `Resolved` or better, in percent;
    /// 0 with no references.
    pub fn resolved_or_better_pct(&self) -> f64 {
        let good = self.by_confidence[Confidence::Resolved.value() as usize]
            + self.by_confidence[Confidence::Exact.value() as usize];
        if self.references == 0 {
            0.0
        } else {
            100.0 * good as f64 / self.references as f64
        }
    }
}

/// Resolve every file's references in `store` and write edges, sites and
/// name index rows (SDD 18.2 stage 4). Run after [`crate::index_cold`].
///
/// Every event goes to `events` on this thread, ending with exactly one
/// `Finished` or `Failed`. Setting `cancel` stops the run before the next
/// batch and returns an error for which [`crate::is_cancelled`] is true;
/// every batch is one transaction, so the store holds the rows of fully
/// written batches only. The output does not depend on `threads`.
pub fn index_links(
    opts: &LinkOptions,
    store: &mut Store,
    events: &dyn Fn(LinkEvent),
    cancel: &AtomicBool,
) -> Result<LinkSummary> {
    let result = run(opts, store, events, cancel).and_then(|mut s| {
        if s.files_written > 0 || s.deleted_files > 0 {
            crate::measure::bump_links_version(store)?;
        }
        if opts.measure {
            s.measure = Some(Box::new(crate::measure::measure(store, opts.threads)?));
        }
        Ok(s)
    });
    match result {
        Ok(s) => {
            events(LinkEvent::Finished(s.clone()));
            Ok(s)
        }
        Err(e) => {
            events(LinkEvent::Failed(e.clone()));
            Err(e)
        }
    }
}

fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(AtlasError::Invalid(CANCELLED.into()))
    } else {
        Ok(())
    }
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

fn db(e: impl std::fmt::Display) -> AtlasError {
    AtlasError::Store(e.to_string())
}

/// One file row, as the stage needs it.
#[derive(Clone)]
pub(crate) struct FileRow {
    pub(crate) id: NodeId,
    pub(crate) path: RepoPath,
    pub(crate) lang: Lang,
    pub(crate) flags: NodeFlags,
    pub(crate) unit: Option<NodeId>,
    pub(crate) hash: Option<[u8; 32]>,
}

/// What pass 1 keeps of a file.
#[derive(Default)]
pub(crate) struct Held {
    pub(crate) symbols: Vec<SymbolIn>,
    /// Imports and `Inherit` references only (what [`Registry::prepare`]
    /// may read of every file, see [`kept_for_prepare`]); the rest is read
    /// again in pass 2.
    pub(crate) refs: FileRefs,
    /// Pass 2 reads this file's references.
    pub(crate) resolve: bool,
    pub(crate) stale: bool,
    /// The parse has symbols the store does not (the store is older than
    /// the extractor): no references.
    pub(crate) unmatched: bool,
    /// A filter of the words of the imports (story #418), made on first use
    /// from `refs`, which never change once held: see
    /// [`crate::links_update`]'s path scan.
    pub(crate) words: std::sync::OnceLock<[u64; 4]>,
}

/// The parse cache entry key of a file, with references.
fn key_of(f: &FileRow, q: &Queries) -> Option<CacheKey> {
    let fingerprint = q.fingerprint_with_refs(f.lang);
    (fingerprint != 0).then_some(CacheKey {
        content_hash: f.hash?,
        lang: f.lang,
        fingerprint,
    })
}

/// Whether the parse stage read `f` and the language extracts references.
pub(crate) fn has_refs(f: &FileRow, q: &Queries) -> bool {
    f.hash.is_some()
        && f.flags.bits() & UNPARSED.bits() == 0
        && q.extracts_refs(f.lang)
        && q.fingerprint_with_refs(f.lang) != 0
}

pub(crate) struct Reader<'a> {
    pub(crate) root: &'a Path,
    pub(crate) queries: &'a Queries,
    pub(crate) cache: Option<&'a StoreCache>,
}

impl Reader<'_> {
    /// The file's parse with references, from the cache or parsed again;
    /// `None` when its bytes no longer match the stored hash. The flag is
    /// true for a cache hit.
    pub(crate) fn load(&self, ctx: &mut ThreadCtx<'_>, f: &FileRow) -> Option<(FileParse, bool)> {
        let key = key_of(f, self.queries)?;
        if let Some(fp) = self.cache.and_then(|c| c.get(&key)) {
            return Some((fp, true));
        }
        let bytes = read_file(&f.path.to_os(self.root))?;
        if *blake3::hash(&bytes).as_bytes() != key.content_hash {
            return None;
        }
        let fp = extract_file(ctx, f.lang, &bytes);
        if let Some(c) = self.cache {
            c.put(&key, &fp);
        }
        Some((fp, false))
    }
}

/// Read a regular file, never through a link, up to [`MAX_READ_BYTES`].
fn read_file(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_READ_BYTES).then_some(bytes)
}

/// Symbols of a parse with their stored ids, in the parse's order, or
/// `None` when a parsed symbol has no stored row (the store is older than
/// the parse).
pub(crate) fn symbols_from_parse(
    lang: Lang,
    fp: &FileParse,
    stored: &mut [NodeRow],
) -> Option<Vec<SymbolIn>> {
    let known: HashMap<SymbolKey<'_>, NodeId> = known_keys(stored)
        .into_iter()
        .map(|(id, k)| (k, id))
        .collect();
    let keys = parsed_keys(fp);
    fp.symbols
        .iter()
        .zip(&keys)
        .map(|(s, k)| {
            Some(SymbolIn {
                id: *known.get(k)?,
                name: lang.short_name(&s.qualified).to_owned(),
                qualified: s.qualified.clone(),
                kind: s.kind,
                parent: s.parent,
                exported: s.exported,
                start_line: s.start_line,
                end_line: s.end_line,
            })
        })
        .collect()
}

/// Symbols from the stored rows alone, in source order: for files whose
/// references are not read.
pub(crate) fn symbols_from_rows(lang: Lang, mut stored: Vec<NodeRow>) -> Vec<SymbolIn> {
    stored.sort_by(|a, b| {
        (a.start_line, std::cmp::Reverse(a.end_line), a.id).cmp(&(
            b.start_line,
            std::cmp::Reverse(b.end_line),
            b.id,
        ))
    });
    // Rows of an unknown kind are dropped before positions are given out,
    // so parents index the kept list.
    let kept: Vec<(&NodeRow, SymbolKind)> = stored
        .iter()
        .filter_map(|r| Some((r, r.subkind.symbol_kind(NodeKind::Symbol)?)))
        .collect();
    let index: HashMap<NodeId, u32> = kept
        .iter()
        .enumerate()
        .map(|(i, (r, _))| (r.id, i as u32))
        .collect();
    kept.iter()
        .map(|&(r, kind)| SymbolIn {
            id: r.id,
            name: lang.short_name(&r.name).to_owned(),
            qualified: r.name.clone(),
            kind,
            parent: r.parent.and_then(|p| index.get(&p).copied()),
            exported: r.flags.contains(NodeFlags::EXPORTED),
            start_line: r.start_line,
            end_line: r.end_line,
        })
        .collect()
}

/// Manifest file names in the order the walk prefers them for one folder
/// (`atlas_walk::units`, `ManifestKind` order). The store keeps no manifest
/// column, so a unit's manifest is the first of these present in its folder.
pub(crate) fn manifest_rank(name: &[u8]) -> Option<u8> {
    let ends = |ext: &[u8]| {
        name.len() > ext.len() && name[name.len() - ext.len()..].eq_ignore_ascii_case(ext)
    };
    Some(match name {
        b"package.json" => 0,
        b"Cargo.toml" => 1,
        b"go.mod" => 2,
        _ if ends(b".csproj") => 3,
        b"pom.xml" => 4,
        b"build.gradle" | b"build.gradle.kts" => 5,
        b"pyproject.toml" => 6,
        b"setup.py" => 7,
        b"CMakeLists.txt" => 8,
        b"project.godot" => 9,
        _ if ends(b".uproject") => 11,
        _ => return None,
    })
}

/// Units with their manifest names.
#[derive(Clone)]
pub(crate) struct Units {
    pub(crate) rows: Vec<(NodeId, RepoPath, String, String)>,
}

impl Units {
    pub(crate) fn as_input(&self) -> Vec<UnitIn<'_>> {
        self.rows
            .iter()
            .map(|(id, root, manifest, name)| UnitIn {
                id: *id,
                root,
                manifest,
                name,
            })
            .collect()
    }
}

/// File rows with their unit, units with their manifest.
pub(crate) fn load_rows(store: &Store) -> Result<(Vec<FileRow>, Units)> {
    let mut parent: HashMap<NodeId, (Option<NodeId>, NodeKind)> = HashMap::new();
    let mut units = Vec::new();
    store.for_each_node(&[NodeKind::Unit, NodeKind::Module], |n| {
        parent.insert(n.id, (n.parent, n.kind));
        if n.kind == NodeKind::Unit {
            units.push((n.id, n.path, n.name));
        }
    })?;
    let unit_of = |mut p: Option<NodeId>| {
        // Containment is a tree; the bound only guards a damaged store.
        for _ in 0..4096 {
            match p.and_then(|id| parent.get(&id).map(|v| (id, *v))) {
                Some((id, (_, NodeKind::Unit))) => return Some(id),
                Some((_, (up, _))) => p = up,
                None => return None,
            }
        }
        None
    };
    let mut files = Vec::new();
    let mut manifests: HashMap<NodeId, (u8, String)> = HashMap::new();
    store.for_each_node(&[NodeKind::File], |n| {
        let unit = unit_of(n.parent);
        // A manifest directly in a unit's folder, or Unity's
        // `ProjectSettings/ProjectVersion.txt` one folder down.
        let found = match (n.parent, n.path.file_name()) {
            (Some(u), Some(name)) if parent.get(&u).is_some_and(|(_, k)| *k == NodeKind::Unit) => {
                manifest_rank(name).map(|r| (u, r, String::from_utf8_lossy(name).into_owned()))
            }
            (Some(m), Some(b"ProjectVersion.txt"))
                if n.path
                    .parent()
                    .and_then(|d| d.file_name().map(<[u8]>::to_vec))
                    == Some(b"ProjectSettings".to_vec()) =>
            {
                match parent.get(&m) {
                    Some((Some(u), NodeKind::Module))
                        if parent.get(u).is_some_and(|(_, k)| *k == NodeKind::Unit) =>
                    {
                        Some((*u, 10, "ProjectSettings/ProjectVersion.txt".to_string()))
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some((u, rank, text)) = found {
            let e = manifests.entry(u).or_insert((u8::MAX, String::new()));
            if (rank, &text) < (e.0, &e.1) {
                *e = (rank, text);
            }
        }
        files.push(FileRow {
            id: n.id,
            path: n.path,
            lang: n.lang,
            flags: n.flags,
            unit,
            hash: n.content_hash,
        });
    })?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let rows = units
        .into_iter()
        .map(|(id, root, name)| {
            let manifest = manifests.remove(&id).map(|(_, m)| m).unwrap_or_default();
            (id, root, manifest, name)
        })
        .collect();
    Ok((files, Units { rows }))
}

/// Delete the edges, sites and names `files` own, in one transaction.
pub(crate) fn drop_rows_of(store: &mut Store, files: &[NodeId]) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    store.write(|tx| {
        for &id in files {
            tx.replace_file_edges(id, &[], &[])?;
            tx.replace_ref_names(id, &[])?;
        }
        Ok(())
    })
}

/// Delete every row the resolve stage wrote (edges with sites, sites, the
/// name index), in one transaction. Adapter sites and unsited edges stay.
/// For a run that indexes without links, so nothing of an older run's links
/// outlives the files it described. Returns the number of files that owned
/// rows.
pub fn clear_links(store: &mut Store) -> Result<u64> {
    let orphans = store.write(|tx| tx.delete_orphans())?;
    let mut owned = owners(store, "edge_site")?;
    owned.extend(owners(store, "ref_name")?);
    owned.sort_unstable();
    owned.dedup();
    drop_rows_of(store, &owned)?;
    crate::measure::clear(store)?;
    delete_scip_meta(store)?;
    Ok(owned.len() as u64 + orphans)
}

/// Ids of stored files that own rows in `table` (`edge_site` or
/// `ref_name`). Rows of deleted files are found by
/// [`atlas_graph::WriteTx::delete_orphans`].
pub(crate) fn owners(store: &Store, table: &str) -> Result<Vec<NodeId>> {
    let filter = if table == "edge_site" {
        format!(
            "WHERE NOT EXISTS (SELECT 1 FROM node r WHERE r.id = \
            CASE WHEN t.src = t.file THEN t.dst ELSE t.src END AND r.kind = {})",
            NodeKind::Resource.value()
        )
    } else {
        String::new()
    };
    let mut st = store
        .raw_connection()
        .prepare(&format!(
            "SELECT DISTINCT n.hash FROM {table} t JOIN node n ON n.id = t.file {filter} ORDER BY n.hash"
        ))
        .map_err(db)?;
    let rows = st.query_map([], |r| r.get::<_, i64>(0)).map_err(db)?;
    rows.map(|r| r.map(NodeId::from_i64).map_err(db)).collect()
}

/// What a file owns in the store, as [`stored_rows`] reads it.
pub(crate) type StoredRows = (LinkRows, Vec<i64>);

/// The projections replaced together whenever any of them changes.
#[derive(Default, PartialEq, Eq)]
pub(crate) struct LinkRows {
    pub edges: Vec<EdgeRow>,
    pub sites: Vec<SiteRow>,
    pub calls: FileCalls,
}

impl LinkRows {
    pub(crate) fn write(&self, tx: &mut atlas_graph::WriteTx<'_>, file: NodeId) -> Result<()> {
        tx.replace_file_links(file, &self.edges, &self.sites, &self.calls)
    }
}

/// The rows `file` owns now: edges, sites and names (sorted as
/// [`FileEdges`] sorts them, names ascending as `i64`). Edges and sites
/// with an end whose node is gone are left out: then the rows read are
/// never "the same" as anything, so the file's rows are written again
/// without them (story #385). See [`has_dangling_rows`].
pub(crate) fn stored_rows(store: &Store, file: NodeId) -> Result<StoredRows> {
    let c = store.raw_connection();
    let f = file.as_i64();
    let mut st = c
        .prepare_cached(
            "SELECT a.hash, b.hash, s.kind, s.line FROM edge_site s \
             JOIN node a ON a.id = s.src JOIN node b ON b.id = s.dst \
             WHERE s.file = (SELECT id FROM node WHERE hash = ?1) AND a.kind != ?2 AND b.kind != ?2",
        )
        .map_err(db)?;
    let mut sites = st
        .query_map([f, i64::from(NodeKind::Resource.value())], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, u8>(2)?,
                r.get::<_, u32>(3)?,
            ))
        })
        .map_err(db)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db)?;
    // Line, then ids as signed integers.
    sites.sort_unstable_by_key(|&(s, d, k, line)| (line, s, d, k));
    let mut sites_out = Vec::with_capacity(sites.len());
    for (s, d, k, line) in sites {
        let Some(kind) = atlas_core::EdgeKind::from_value(k) else {
            return Err(AtlasError::Store(format!("unknown edge kind {k}")));
        };
        sites_out.push(SiteRow {
            src: NodeId::from_i64(s),
            dst: NodeId::from_i64(d),
            kind,
            file,
            line,
        });
    }
    let mut st = c
        .prepare_cached(
            "SELECT a.hash, b.hash, e.kind, e.confidence, e.count FROM edge e \
             JOIN node a ON a.id = e.src JOIN node b ON b.id = e.dst \
             WHERE a.kind != ?2 AND b.kind != ?2 AND (e.src, e.dst, e.kind) IN (SELECT src, dst, kind FROM edge_site \
             WHERE file = (SELECT id FROM node WHERE hash = ?1))",
        )
        .map_err(db)?;
    let mut edges = st
        .query_map([f, i64::from(NodeKind::Resource.value())], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, u8>(2)?,
                r.get::<_, u8>(3)?,
                r.get::<_, u32>(4)?,
            ))
        })
        .map_err(db)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db)?;
    edges.sort_unstable_by_key(|&(s, d, k, _, _)| (s, d, k));
    let mut edges_out = Vec::with_capacity(edges.len());
    for (s, d, k, conf, count) in edges {
        let (Some(kind), Some(confidence)) = (
            atlas_core::EdgeKind::from_value(k),
            Confidence::from_value(conf),
        ) else {
            return Err(AtlasError::Store(format!(
                "unknown edge kind {k} or confidence {conf}"
            )));
        };
        edges_out.push(EdgeRow {
            src: NodeId::from_i64(s),
            dst: NodeId::from_i64(d),
            kind,
            confidence,
            count,
        });
    }
    let mut st = c
        .prepare_cached(
            "SELECT name FROM ref_name WHERE file = (SELECT id FROM node WHERE hash = ?1) \
             ORDER BY name",
        )
        .map_err(db)?;
    let names = st
        .query_map([f], |r| r.get::<_, i64>(0))
        .map_err(db)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db)?;
    let links = LinkRows {
        edges: edges_out,
        sites: sites_out,
        calls: store.file_calls(file)?,
    };
    Ok((links, names))
}

/// Whether `file` owns a site (and so an edge) with an end whose node
/// number is no longer stored: an edge into a deleted symbol or file.
pub(crate) fn has_dangling_rows(store: &Store, file: NodeId) -> Result<bool> {
    store
        .raw_connection()
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM edge_site s \
             WHERE s.file = (SELECT id FROM node WHERE hash = ?1) \
             AND (s.src NOT IN (SELECT id FROM node) OR s.dst NOT IN (SELECT id FROM node)))",
        )
        .and_then(|mut st| st.query_row([file.as_i64()], |r| r.get(0)))
        .map_err(db)
}

/// The name index keys of a file: each reference's name and each imported
/// name (not its alias), and under [`mention_key`] each mention (bug #395:
/// what the unused rule reads), distinct, ascending as `i64`.
pub(crate) fn ref_names(refs: &FileRefs) -> Vec<i64> {
    let mut v: Vec<i64> = refs
        .refs
        .iter()
        .map(|r| name_key(&r.name) as i64)
        .chain(
            refs.imports
                .iter()
                .flat_map(|i| i.names.iter().map(|n| name_key(&n.name) as i64)),
        )
        .chain(refs.mentions.iter().map(|m| mention_key(m) as i64))
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// One file's output of pass 2.
struct Resolved {
    links: LinkRows,
    names: Vec<i64>,
    stats: ResolveStats,
    hit: Option<bool>,
    imports: u64,
    /// The references could not be read again: treated as stale.
    lost: bool,
}

pub(crate) fn rows_of(fe: FileEdges, hash: Option<[u8; 32]>) -> (LinkRows, ResolveStats) {
    let edges = fe
        .edges
        .iter()
        .map(|e| EdgeRow {
            src: e.src,
            dst: e.dst,
            kind: e.kind,
            confidence: e.confidence,
            count: e.count,
        })
        .collect();
    let sites = fe
        .sites
        .iter()
        .map(|s| SiteRow {
            src: s.src,
            dst: s.dst,
            kind: s.kind,
            file: s.file,
            line: s.line,
        })
        .collect();
    let calls = FileCalls::new(fe.calls, hash);
    (
        LinkRows {
            edges,
            sites,
            calls,
        },
        fe.stats,
    )
}

fn run(
    opts: &LinkOptions,
    store: &mut Store,
    events: &dyn Fn(LinkEvent),
    cancel: &AtomicBool,
) -> Result<LinkSummary> {
    let started = Instant::now();
    let threads = atlas_parse::resolve_threads(opts.threads).map_err(AtlasError::Invalid)?;
    let batch = opts.batch_files.max(1);
    let mut sum = LinkSummary {
        threads,
        ..LinkSummary::default()
    };
    check(cancel)?;
    let root: PathBuf = store
        .meta(meta_key::ROOT)?
        .map(PathBuf::from)
        .ok_or_else(|| AtlasError::Invalid("the index has no root: run the index first".into()))?;
    let queries = Queries::new().map_err(AtlasError::Invalid)?;
    let (files, units) = load_rows(store)?;
    sum.files = files.len() as u64;
    events(LinkEvent::Started { files: sum.files });

    // A first link pass packs the file at the end (story #385).
    let had_no_links: bool = store
        .raw_connection()
        .query_row("SELECT NOT EXISTS (SELECT 1 FROM edge_site)", [], |r| {
            r.get(0)
        })
        .map_err(db)?;
    // Rows of files that are gone, deleted (numbers no longer stored) or
    // not files any more: before anything else.
    let orphans = store.write(|tx| tx.delete_orphans())?;
    let present: HashSet<NodeId> = files.iter().map(|f| f.id).collect();
    let mut gone: Vec<NodeId> = owners(store, "edge_site")?;
    gone.extend(owners(store, "ref_name")?);
    gone.sort_unstable();
    gone.dedup();
    gone.retain(|id| !present.contains(id));
    drop_rows_of(store, &gone)?;
    sum.deleted_files = gone.len() as u64 + orphans;
    check(cancel)?;

    let cache = opts.parse_cache.then(|| StoreCache::open(store));
    let reader = Reader {
        root: &root,
        queries: &queries,
        cache: cache.as_ref(),
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .stack_size(WORKER_STACK)
        .build()
        .map_err(|e| AtlasError::Invalid(format!("thread pool: {e}")))?;
    let new_ctx = || {
        let mut ctx = ThreadCtx::new(&queries);
        ctx.refs = true;
        ctx
    };

    // Pass 1: symbols, imports, Inherit references, and Field and Return
    // bindings of every file.
    let read_started = Instant::now();
    let mut held: Vec<Held> = Vec::with_capacity(files.len());
    let total = files.len() as u64;
    for (n, chunk) in files.chunks(batch).enumerate() {
        check(cancel)?;
        let mut stored = Vec::with_capacity(chunk.len());
        for f in chunk {
            stored.push(
                if f.hash.is_some() && f.flags.bits() & UNPARSED.bits() == 0 {
                    store.symbols_of(f.id)?
                } else {
                    Vec::new()
                },
            );
        }
        let part: Vec<(Held, Option<bool>)> = pool.install(|| {
            chunk
                .par_iter()
                .zip(stored)
                .map_init(new_ctx, |ctx, (f, mut stored)| {
                    if !has_refs(f, &queries) {
                        let symbols = symbols_from_rows(f.lang, stored);
                        return (
                            Held {
                                symbols,
                                ..Held::default()
                            },
                            None,
                        );
                    }
                    let loaded = reader.load(ctx, f).map(|(fp, hit)| {
                        let symbols = symbols_from_parse(f.lang, &fp, &mut stored);
                        (symbols, kept_for_prepare(fp.refs, f.lang), hit)
                    });
                    match loaded {
                        Some((None, _, hit)) => (
                            Held {
                                symbols: symbols_from_rows(f.lang, stored),
                                unmatched: true,
                                ..Held::default()
                            },
                            Some(hit),
                        ),
                        Some((Some(symbols), refs, hit)) => (
                            Held {
                                symbols,
                                refs,
                                resolve: true,
                                stale: false,
                                unmatched: false,
                                words: Default::default(),
                            },
                            Some(hit),
                        ),
                        None => (
                            Held {
                                symbols: symbols_from_rows(f.lang, stored),
                                stale: true,
                                ..Held::default()
                            },
                            None,
                        ),
                    }
                })
                .collect()
        });
        for (h, hit) in part {
            match hit {
                Some(true) => sum.cache_hits += 1,
                Some(false) => sum.cache_misses += 1,
                None => {}
            }
            held.push(h);
        }
        flush_cache(store, cache.as_ref())?;
        events(LinkEvent::Progress {
            pass: LinkPass::Read,
            done: ((n + 1) * batch).min(files.len()) as u64,
            total,
        });
    }
    sum.read_ms = ms(read_started);

    // The repository as the resolvers see it: every symbol, imports and
    // Inherit references, and Field and Return bindings only.
    let inputs: Vec<FileInput<'_>> = files
        .iter()
        .zip(&held)
        .map(|(f, h)| FileInput {
            file: f.id,
            path: &f.path,
            lang: f.lang,
            unit: f.unit,
            flags: f.flags,
            symbols: &h.symbols,
            refs: &h.refs,
        })
        .collect();
    let unit_inputs = units.as_input();
    let repo = Repo::new(inputs, unit_inputs)?;
    debug_assert!(repo.files().iter().zip(&files).all(|(a, b)| a.file == b.id));
    let table = SymbolTable::build(&repo);
    let manifests = Arc::new(read_manifests(&root, &files, cancel)?);
    sum.manifests = manifests.len() as u64;
    let mut registry = Registry::baseline();
    for r in (opts.resolvers)(manifests) {
        registry.register(r);
    }
    // On the stage's pool: the Python types are built in parallel there.
    let prepared: PreparedSet<'_> = pool.install(|| registry.prepare(&repo));
    let scip = match &opts.scip {
        Some(path) => Some(plan_scip(path, &pool, &root, &files, &held)?),
        None => None,
    };

    // Pass 2: references per batch, resolved and written in file order.
    let mut stats = ResolveStats::default();
    for (n, chunk) in files.chunks(batch).enumerate() {
        check(cancel)?;
        let first = n * batch;
        let t = Instant::now();
        let part: Vec<Resolved> = pool.install(|| {
            chunk
                .par_iter()
                .enumerate()
                .map_init(new_ctx, |ctx, (k, f)| {
                    let idx = first + k;
                    let h = &held[idx];
                    let mut out = Resolved {
                        links: LinkRows::default(),
                        names: Vec::new(),
                        stats: ResolveStats::default(),
                        hit: None,
                        imports: 0,
                        lost: false,
                    };
                    if !h.resolve {
                        return out;
                    }
                    let Some((fp, hit)) = reader.load(ctx, f) else {
                        out.lost = true;
                        return out;
                    };
                    out.hit = Some(hit);
                    if fp.symbols.len() != h.symbols.len() || fp.refs.imports != h.refs.imports {
                        out.lost = true;
                        return out;
                    }
                    out.imports = fp.refs.imports.len() as u64;
                    out.names = ref_names(&fp.refs);
                    let mut fe = resolve_file_with(&repo, &table, &prepared, idx as u32, &fp.refs);
                    if let Some(p) = &scip
                        && let Some(sf) = &p.by_file[idx]
                    {
                        fe = merge_file_edges(fe, sf.edges.clone());
                    }
                    (out.links, out.stats) = rows_of(fe, f.hash);
                    out
                })
                .collect()
        });
        sum.resolve_ms += ms(t);
        let t = Instant::now();
        let mut writes = Vec::new();
        for (f, r) in chunk.iter().zip(part) {
            match r.hit {
                Some(true) => sum.cache_hits += 1,
                Some(false) => sum.cache_misses += 1,
                None => {}
            }
            if r.lost {
                sum.stale += 1;
            } else if r.hit.is_some() {
                sum.files_resolved += 1;
            }
            sum.imports += r.imports;
            stats.merge(&r.stats);
            sum.edges += r.links.edges.len() as u64;
            sum.sites += r.links.sites.len() as u64;
            sum.ref_names += r.names.len() as u64;
            let (old_links, old_names) = stored_rows(store, f.id)?;
            let same_edges = old_links == r.links && !has_dangling_rows(store, f.id)?;
            let same_names = old_names == r.names;
            if !(same_edges && same_names) {
                writes.push((f.id, r, same_edges, same_names, old_names));
            }
        }
        sum.files_written += writes.len() as u64;
        let (new_entries, hit_keys) = cache.as_ref().map(StoreCache::drain).unwrap_or_default();
        let now = now_secs();
        store.write(|tx| {
            flush(tx, &new_entries, &hit_keys, now)?;
            for (id, r, same_edges, same_names, old_names) in &writes {
                if !same_edges {
                    r.links.write(tx, *id)?;
                }
                if !same_names {
                    let old: Vec<u64> = old_names.iter().map(|&n| n as u64).collect();
                    let new: Vec<u64> = r.names.iter().map(|&n| n as u64).collect();
                    tx.replace_ref_names_from(*id, &old, &new)?;
                }
            }
            Ok(())
        })?;
        sum.write_ms += ms(t);
        events(LinkEvent::Progress {
            pass: LinkPass::Resolve,
            done: ((n + 1) * batch).min(files.len()) as u64,
            total,
        });
    }
    sum.stale += held.iter().filter(|h| h.stale).count() as u64;
    sum.unmatched = held.iter().filter(|h| h.unmatched).count() as u64;
    let totals = stats.ref_totals();
    sum.references = totals.seen;
    sum.by_confidence = totals.by_confidence;
    sum.unresolved = totals.unresolved;
    sum.stats = stats;
    set_scip_meta(store, scip.as_ref().map(|p| &p.summary))?;
    sum.scip = scip.map(|p| Box::new(p.summary));
    // Packed, as at the end of a cold index (story #385), when this run
    // wrote the links of a store that had none or freed many pages; a
    // failure leaves a correct, larger file. Counted in `total_ms` only.
    if !cancel.load(Ordering::Relaxed) && crate::cold::worth_vacuum(store, had_no_links) {
        let _ = store.vacuum();
    }
    sum.total_ms = ms(started);
    Ok(sum)
}

/// Reads the SCIP index and plans its Exact edges over the files held.
pub(crate) fn plan_scip<H: std::borrow::Borrow<Held>>(
    path: &Path,
    pool: &rayon::ThreadPool,
    root: &Path,
    files: &[FileRow],
    held: &[H],
) -> Result<scip_import::Plan> {
    let t = Instant::now();
    let index = ScipIndex::read(path, scip::DEFAULT_MAX_BYTES)
        .map_err(|e| AtlasError::Invalid(format!("{e}")))?;
    let blake3 = scip_import::hash_file(path)?;
    let read_ms = ms(t);
    let cover: Vec<CoverFile<'_>> = files
        .iter()
        .zip(held)
        .map(|(f, h)| (f, h.borrow()))
        .map(|(f, h)| CoverFile {
            id: f.id,
            path: String::from_utf8_lossy(f.path.as_bytes()).into_owned(),
            lang: f.lang,
            symbols: &h.symbols,
            import_lines: h
                .resolve
                .then(|| h.refs.imports.iter().map(|i| i.line).collect()),
            hash: f.hash,
        })
        .collect();
    let mut plan = scip_import::plan(pool, &index, &cover, &|i| {
        read_file(&files[i].path.to_os(root))
    })?;
    plan.summary.blake3 = blake3;
    plan.summary.read_ms = read_ms;
    Ok(plan)
}

/// Records the imported index in `meta`, or clears the record.
pub(crate) fn set_scip_meta(store: &mut Store, s: Option<&ScipSummary>) -> Result<()> {
    use scip_import::meta::{SCIP_BLAKE3, SCIP_DOCUMENTS, SCIP_TOOL};
    let keys = [SCIP_BLAKE3, SCIP_TOOL, SCIP_DOCUMENTS];
    let vals: Option<[String; 3]> = s.map(|s| {
        [
            s.blake3.clone(),
            format!("{} {}", s.tool, s.tool_version),
            s.used.to_string(),
        ]
    });
    let stored: Vec<Option<String>> = keys.iter().map(|k| store.meta(k)).collect::<Result<_>>()?;
    let same = match &vals {
        Some(v) => stored.iter().zip(v).all(|(a, b)| a.as_deref() == Some(b)),
        None => stored.iter().all(Option::is_none),
    };
    if same {
        return Ok(());
    }
    match vals {
        Some(v) => store.write(|tx| {
            for (k, v) in keys.iter().zip(&v) {
                tx.set_meta(k, v)?;
            }
            Ok(())
        }),
        None => delete_scip_meta(store),
    }
}

/// Removes the record of an imported SCIP index.
pub(crate) fn delete_scip_meta(store: &Store) -> Result<()> {
    use scip_import::meta::{SCIP_BLAKE3, SCIP_DOCUMENTS, SCIP_TOOL};
    store
        .raw_connection()
        .execute(
            "DELETE FROM meta WHERE key IN (?1, ?2, ?3)",
            [SCIP_BLAKE3, SCIP_TOOL, SCIP_DOCUMENTS],
        )
        .map_err(db)?;
    Ok(())
}

/// What pass 1 keeps of a file's references for the whole run: every
/// import, every `Inherit` reference (`impl Trait for T`, base classes)
/// every `Field` type binding (field types for calls on values), every
/// `Return` and `ReturnTry` binding (return types for chained calls) and
/// every binding with no scope (Python module-level names, story #405),
/// which language resolvers read for all files in `prepare`, and every
/// `self` parameter (whether a Rust method takes `self`, bug #537), which
/// the unique-name step reads of the target's file. Calls, type
/// uses and the other bindings are read again per batch.
pub(crate) fn kept_for_prepare(mut refs: FileRefs, lang: atlas_core::Lang) -> FileRefs {
    refs.refs.retain(|r| prepare_reads_ref(r.kind));
    refs.refs.shrink_to_fit();
    // Only Rust reads a method's `self` parameter (bug #537).
    refs.bindings
        .retain(|b| prepare_binding(b) && (lang == atlas_core::Lang::Rust || !is_self_param(b)));
    refs.bindings.shrink_to_fit();
    refs.mentions = Vec::new();
    refs
}

/// Whether `b` is a method's `self` parameter.
fn is_self_param(b: &atlas_core::TypeBinding) -> bool {
    b.kind == atlas_core::BindingKind::Param && b.name == "self" && b.scope.is_some()
}

/// Whether the resolvers read binding `b` for every file in `prepare` (see
/// [`kept_for_prepare`]).
pub(crate) fn prepare_binding(b: &atlas_core::TypeBinding) -> bool {
    use atlas_core::BindingKind as K;
    // No wildcard arm (story #410): a new kind must be placed here, since
    // the kept resolver state is only compared on what this keeps.
    match b.kind {
        // Field types, and return types for chained calls (stories #305,
        // bug #386), are read for every file.
        K::Field | K::Return | K::ReturnTry => true,
        // A `self` parameter: whether a Rust method takes `self`, which
        // decides whether a method call can reach it (bug #537). Kept for
        // Rust files only ([`kept_for_prepare`]).
        K::Param if is_self_param(b) => true,
        // Module-level names are read for every file; inside a function
        // they matter to that file's own references only.
        K::Param | K::Local | K::Constructed => b.scope.is_none(),
    }
}

/// Whether the resolvers read references of this kind for every file in
/// `prepare` (see [`kept_for_prepare`]). No wildcard arm (story #410): a
/// new kind must be placed here, since the kept resolver state is only
/// compared on what this keeps.
pub(crate) fn prepare_reads_ref(k: atlas_core::RefKind) -> bool {
    use atlas_core::RefKind as K;
    match k {
        // Supertypes: the type graphs.
        K::Inherit => true,
        // Resolved per file, from the file's own references.
        K::Call | K::TypeUse => false,
    }
}

/// Manifest files the language resolvers read, by name.
/// Add a name here when a language resolver needs another manifest.
const MANIFEST_NAMES: [&[u8]; 3] = [b"Cargo.toml", b"package.json", b"pyproject.toml"];

/// Whether the language resolvers read a file of this name: one of
/// [`MANIFEST_NAMES`], or a TypeScript or JavaScript project file
/// (`tsconfig*.json`, `jsconfig*.json`: `tsconfig.json`, `tsconfig.base.json`).
pub(crate) fn is_manifest_name(name: &[u8]) -> bool {
    MANIFEST_NAMES.contains(&name)
        || ((name.starts_with(b"tsconfig") || name.starts_with(b"jsconfig"))
            && name.ends_with(b".json"))
}

/// Manifests larger than this are left out.
const MAX_MANIFEST_BYTES: u64 = 1 << 20;

/// The text of every stored manifest file the language resolvers read
/// ([`Manifests`]); files that cannot be read or are not UTF-8 are left out.
pub(crate) fn read_manifests(
    root: &Path,
    files: &[FileRow],
    cancel: &AtomicBool,
) -> Result<Manifests> {
    let manifests = files
        .iter()
        .take_while(|_| !cancel.load(Ordering::Relaxed))
        .filter(|f| {
            f.flags.bits() & NodeFlags::SYMLINK.bits() == 0
                && f.path.file_name().is_some_and(is_manifest_name)
        })
        .filter_map(|f| {
            let path = f.path.to_os(root);
            let meta = std::fs::symlink_metadata(&path).ok()?;
            if !meta.file_type().is_file() || meta.len() > MAX_MANIFEST_BYTES {
                return None;
            }
            let text = String::from_utf8(std::fs::read(&path).ok()?).ok()?;
            Some((f.path.clone(), text))
        })
        .collect();
    check(cancel)?;
    Ok(manifests)
}

/// Write the cache entries pass 1 parsed, so pass 2 reads them back.
fn flush_cache(store: &mut Store, cache: Option<&StoreCache>) -> Result<()> {
    let Some(c) = cache else {
        return Ok(());
    };
    let (new_entries, hit_keys) = c.drain();
    if new_entries.is_empty() && hit_keys.is_empty() {
        return Ok(());
    }
    let now = now_secs();
    store.write(|tx| flush(tx, &new_entries, &hit_keys, now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::{Import, ImportForm, ImportedName, RefKind, Reference};

    #[test]
    fn prepare_keeps_field_return_and_module_level_bindings_only() {
        use atlas_core::{BindingKind, TypeBinding};
        let mut refs = FileRefs::default();
        for kind in BindingKind::ALL {
            refs.bindings.push(TypeBinding {
                scope: Some(0),
                name: format!("{kind:?}"),
                type_name: "Foo".into(),
                type_qualifier: String::new(),
                line: 1,
                kind,
            });
        }
        let kept: Vec<BindingKind> = kept_for_prepare(refs, Lang::Rust)
            .bindings
            .iter()
            .map(|b| b.kind)
            .collect();
        assert_eq!(
            kept,
            [
                BindingKind::Field,
                BindingKind::Return,
                BindingKind::ReturnTry
            ]
        );
        // A binding with no scope (a Python module-level name) is kept
        // whatever its kind.
        let mut refs = FileRefs::default();
        refs.bindings.push(TypeBinding {
            scope: None,
            name: "registry".into(),
            type_name: "Registry".into(),
            type_qualifier: String::new(),
            line: 3,
            kind: BindingKind::Constructed,
        });
        assert_eq!(kept_for_prepare(refs, Lang::Rust).bindings.len(), 1);
        // A Rust method's `self` parameter is kept (bug #537); another
        // parameter in a function is not.
        let mut refs = FileRefs::default();
        for name in ["self", "other"] {
            refs.bindings.push(TypeBinding {
                scope: Some(2),
                name: name.into(),
                type_name: "Foo".into(),
                type_qualifier: String::new(),
                line: 4,
                kind: BindingKind::Param,
            });
        }
        let kept = kept_for_prepare(refs.clone(), Lang::Rust);
        assert_eq!(kept.bindings.len(), 1);
        assert_eq!(kept.bindings[0].name, "self");
        // Only for Rust files.
        assert!(kept_for_prepare(refs, Lang::Python).bindings.is_empty());
    }

    fn row(id: u64, parent: Option<u64>, subkind: u16, name: &str, line: u32) -> NodeRow {
        NodeRow {
            id: NodeId(id),
            parent: parent.map(NodeId),
            kind: NodeKind::Symbol,
            subkind: atlas_core::Subkind(subkind),
            name: name.into(),
            path: RepoPath::from_bytes(b"a.rs".to_vec()).unwrap(),
            file: Some(NodeId(1)),
            start_line: line,
            end_line: line + 5,
            lang: Lang::Rust,
            flags: NodeFlags::EMPTY,
            content_hash: None,
        }
    }

    #[test]
    fn rows_of_unknown_kind_do_not_shift_parents() {
        let s: atlas_core::Subkind = SymbolKind::Struct.into();
        let m: atlas_core::Subkind = SymbolKind::Method.into();
        let rows = vec![
            row(10, Some(1), u16::MAX, "Odd", 1),
            row(11, Some(1), s.0, "Foo", 2),
            row(12, Some(11), m.0, "Foo::bar", 3),
        ];
        let got = symbols_from_rows(Lang::Rust, rows);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].qualified, "Foo");
        assert_eq!(got[1].parent, Some(0));
        assert_eq!(got[1].name, "bar");
    }

    #[test]
    fn manifest_names_for_the_resolvers() {
        for n in [
            "Cargo.toml",
            "package.json",
            "pyproject.toml",
            "tsconfig.json",
            "jsconfig.json",
            "tsconfig.base.json",
            "tsconfig.app.json",
        ] {
            assert!(is_manifest_name(n.as_bytes()), "{n}");
        }
        for n in [
            "tsconfig.ts",
            "my-tsconfig.json",
            "Cargo.lock",
            "package-lock.json",
        ] {
            assert!(!is_manifest_name(n.as_bytes()), "{n}");
        }
    }

    #[test]
    fn manifests_rank_as_the_walk_prefers_them() {
        let order = [
            "package.json",
            "Cargo.toml",
            "go.mod",
            "App.csproj",
            "pom.xml",
            "build.gradle",
            "pyproject.toml",
            "setup.py",
            "CMakeLists.txt",
            "project.godot",
            "Game.uproject",
        ];
        let ranks: Vec<u8> = order
            .iter()
            .map(|n| manifest_rank(n.as_bytes()).unwrap())
            .collect();
        assert!(ranks.windows(2).all(|w| w[0] < w[1]), "{ranks:?}");
        assert_eq!(manifest_rank(b"build.gradle.kts"), Some(5));
        assert_eq!(manifest_rank(b"README.md"), None);
        assert_eq!(manifest_rank(b".csproj"), None);
    }

    #[test]
    fn ref_names_are_reference_and_imported_names_once_each() {
        let r = |name: &str| Reference {
            kind: RefKind::Call,
            name: name.into(),
            qualifier: String::new(),
            scope: None,
            line: 1,
            col: 0,
        };
        let refs = FileRefs {
            imports: vec![Import {
                module: "crate::store".into(),
                form: ImportForm::Named,
                level: 0,
                names: vec![ImportedName {
                    name: "Store".into(),
                    alias: Some("S".into()),
                }],
                scope: None,
                line: 1,
            }],
            refs: vec![r("get"), r("Store"), r("get")],
            mentions: vec!["parse".into()],
            ..FileRefs::default()
        };
        let mut want = vec![
            name_key("get") as i64,
            name_key("Store") as i64,
            mention_key("parse") as i64,
        ];
        want.sort_unstable();
        assert_eq!(ref_names(&refs), want);
        assert!(ref_names(&FileRefs::default()).is_empty());
    }
}
