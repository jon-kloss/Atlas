//! The cold index: walk, identity, history and parse into the store
//! (SDD 18.2 stages 1 to 3, 18.6).
//!
//! Threads: the caller's thread owns the [`Store`] and does every write
//! (SQLite has one writer). A parse thread drives a rayon pool of
//! `threads` workers over batches of files and hands each finished batch,
//! in file order, over a channel that holds one batch: that is the
//! back-pressure, so at most about three batches of parse results are in
//! memory. A history thread reads first-commit times from git at the same
//! time. Nothing here starts a process.
//!
//! Determinism: files are sorted by path, ids come from the identity rules
//! (`atlas_core::identity`), and parse results are collected per batch in
//! file order before any id is given out, so thread timing never changes
//! the stored graph.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use atlas_core::identity::{
    Known, KnownContainer, Seen, SeenContainer, assign_containers, assign_files, assign_symbols,
};
use atlas_core::{
    AtlasError, MetricKey, NodeFlags, NodeId, NodeKind, ProblemKind, RepoPath, Result, Subkind,
};
use atlas_git::{FirstCommits, GitRepo, NO_COMMIT_TIME};
use atlas_graph::schema::meta_key;
use atlas_graph::{NodeRow, Store};
use atlas_parse::{
    CacheKey, FileParse, ParseCache, ParseProblem, Queries, ThreadCtx, extract_file,
};
use atlas_walk::{FileEntry, WalkOptions, build_tree, discover_units, units::disk_reader, walk};
use rayon::prelude::*;

use crate::cache::{StoreCache, flush, now_secs, prune};
use crate::events::{IndexEvent, Stage};
use crate::nodes::{
    apply_parse, base_name, container_row, file_row, known_keys, parent_id, parse_metrics,
    parsed_keys, problem_metrics, should_parse, skipped_problem, symbol_rows, walk_metrics,
};
use crate::{resources, text};

/// Files per parse write batch: one transaction and one `SymbolsReady`.
pub const BATCH_FILES: usize = 2_000;

/// A repository above this many files counts as very large (SDD 18.2) unless
/// `index.on_demand_files` in `atlas.toml` says otherwise. M1 still parses
/// everything and only reports the crossing.
pub const VERY_LARGE_FILES: u64 = 200_000;

/// Flags only the parse stage sets.
pub(crate) const PARSE_FLAGS: NodeFlags = NodeFlags(
    NodeFlags::TEST.0
        | NodeFlags::ENTRY_POINT.0
        | NodeFlags::PARSE_ERRORS.0
        | NodeFlags::VERY_LARGE.0
        | NodeFlags::NOT_PARSED.0,
);

/// The metrics a parse sets only when it has them: a parse problem, or the
/// file's complexity. Cleared before each write so a file that was fixed
/// (or broken) loses the old values.
pub(crate) const PROBLEM_METRICS: &[MetricKey] = &[
    MetricKey::ParseErrorCount,
    MetricKey::FirstErrorLine,
    MetricKey::FileComplexity,
    MetricKey::MaxComplexity,
];

/// The message of the error returned when `cancel` was set.
pub const CANCELLED: &str = "cancelled";

/// Stack per parse worker, as in `atlas-parse`: tree-sitter recurses
/// natively on nested input.
pub(crate) const WORKER_STACK: usize = 8 << 20;

/// How often a blocked wait looks at the cancel flag.
const POLL: Duration = Duration::from_millis(20);

/// What to index.
#[derive(Clone, Debug)]
pub struct IndexOptions {
    /// The folder to index.
    pub root: PathBuf,
    /// Parse and history workers; 0 means the core count minus one
    /// (SDD 18.6).
    pub threads: usize,
    /// Unused: the parse cache lives in the graph store's own file (SDD 2).
    pub cache_root: Option<PathBuf>,
    /// Look files up in the parse cache by content hash and store new
    /// parses there (SDD 18.2). Off only to measure a cold parse.
    pub parse_cache: bool,
    /// Files per parse write batch; [`BATCH_FILES`] unless a test needs
    /// small batches. 0 is taken as 1.
    pub batch_files: usize,
    /// Fill the full-text index (story #315): the words of every parsed
    /// file, by symbol. Off by default, so opening a repository does not
    /// pay for it; `atlas index` turns it on. A run with it off empties
    /// the table.
    pub text: bool,
    /// Also extract imports and references ([`ThreadCtx::refs`]) and cache
    /// them under [`Queries::fingerprint_with_refs`], so a resolve stage
    /// run after this one (`crate::index_links`) reads them from the cache
    /// instead of parsing every file again. Off by default: the app's open
    /// path does not pay for references (story #301).
    pub refs: bool,
}

impl IndexOptions {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        IndexOptions {
            root: root.into(),
            threads: 0,
            cache_root: None,
            parse_cache: true,
            batch_files: BATCH_FILES,
            text: false,
            refs: false,
        }
    }
}

/// What a finished run did. Timings are milliseconds from the start of the
/// call; they are for reports and never part of the stored graph.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IndexSummary {
    pub files: u64,
    pub units: u64,
    pub modules: u64,
    /// Symbols stored by this run.
    pub symbols: u64,
    /// Files read and given a parse result: `cache_hits` plus `cache_misses`.
    pub files_parsed: u64,
    /// Of those, files whose result came from the parse cache.
    pub cache_hits: u64,
    /// Of those, files run through tree-sitter.
    pub cache_misses: u64,
    /// Files listed but not parsed (no grammar, too large, generated,
    /// vendored, minified, symlink).
    pub files_not_parsed: u64,
    /// Parsed files whose tree has syntax errors.
    pub files_with_errors: u64,
    /// Files that could not be read for parsing.
    pub read_errors: u64,
    /// Files with a parse problem (SDD 17.3): the sum of the six counts
    /// below, and the length of `Store::parse_problems`. `files_with_errors`
    /// is the syntax error count.
    pub problem_files: u64,
    pub files_timed_out: u64,
    pub files_too_deep: u64,
    pub files_unreadable: u64,
    pub files_too_large: u64,
    pub files_no_grammar: u64,
    /// Files the walk could not list as a repository path, plus walk errors.
    pub walk_errors: u64,
    /// Problems and notes from `atlas.toml`.
    pub config_problems: u64,
    /// Sum of file sizes from the walk.
    pub source_bytes: u64,
    /// Rows written to the full-text index by this run.
    pub text_rows: u64,
    /// Identity: files and containers that got a new id, kept their id at a
    /// new path, or were removed.
    pub added: u64,
    pub moved: u64,
    pub removed: u64,
    /// `None` without git history; else whether it was complete.
    pub history: Option<bool>,
    /// Why first-commit times are missing, when git was there but failed.
    pub history_error: Option<String>,
    /// More files than the very large threshold (SDD 18.2).
    pub very_large: bool,
    pub threads: usize,
    pub walk_ms: f64,
    pub files_ready_ms: f64,
    pub history_ms: Option<f64>,
    pub parse_ms: f64,
    pub total_ms: f64,
}

impl IndexSummary {
    /// Count one file's problem into the per-kind totals.
    fn count_problem(&mut self, kind: ProblemKind) {
        self.problem_files += 1;
        let n = match kind {
            ProblemKind::SyntaxErrors => &mut self.files_with_errors,
            ProblemKind::TimedOut => &mut self.files_timed_out,
            ProblemKind::TooDeep => &mut self.files_too_deep,
            ProblemKind::Unreadable => &mut self.files_unreadable,
            ProblemKind::TooLarge => &mut self.files_too_large,
            ProblemKind::NoGrammar => &mut self.files_no_grammar,
        };
        *n += 1;
    }
}

/// Whether `err` is the error of a cancelled run.
pub fn is_cancelled(err: &AtlasError) -> bool {
    matches!(err, AtlasError::Invalid(m) if m == CANCELLED)
}

fn cancelled() -> AtlasError {
    AtlasError::Invalid(CANCELLED.into())
}

pub(crate) fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(cancelled())
    } else {
        Ok(())
    }
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn unhex20(s: &str) -> Option<[u8; 20]> {
    let s = s.trim().as_bytes();
    if s.len() != 40 {
        return None;
    }
    let mut out = [0u8; 20];
    for (i, pair) in s.chunks(2).enumerate() {
        let txt = std::str::from_utf8(pair).ok()?;
        out[i] = u8::from_str_radix(txt, 16).ok()?;
    }
    Some(out)
}

/// Index `opts.root` into `store` from scratch, or over what the store
/// already holds: identity keeps ids, files that vanished are deleted.
///
/// Every event goes to `events` on this thread, ending with exactly one
/// `Finished` or `Failed`. Setting `cancel` stops the run after the write
/// batch in progress and returns an error for which [`is_cancelled`] is
/// true; every batch is its own transaction, so the store stays valid.
pub fn index_cold(
    opts: &IndexOptions,
    store: &mut Store,
    events: &dyn Fn(IndexEvent),
    cancel: &AtomicBool,
) -> Result<IndexSummary> {
    match run(opts, store, events, cancel) {
        Ok(s) => {
            events(IndexEvent::Finished(s.clone()));
            Ok(s)
        }
        Err(e) => {
            events(IndexEvent::Failed(e.clone()));
            Err(e)
        }
    }
}

pub(crate) type ParseResult = std::result::Result<
    (
        FileParse,
        [u8; 32],
        u64,
        bool,
        Vec<atlas_adapt::Route>,
        Vec<atlas_adapt::resource::Site>,
    ),
    ParseProblem,
>;

/// Result of reading one file for the parse stage.
struct Parsed {
    index: usize,
    /// The problem when the file could not be read, changed into a link or
    /// grew past the size limit since the walk. The flag is true when the
    /// parse came from the cache.
    result: ParseResult,
}

/// Everything the writer knows about the files.
struct Listing {
    tree: atlas_walk::Tree,
    unit_ids: Vec<NodeId>,
    files: Vec<FileEntry>,
    paths: Vec<RepoPath>,
    ids: Vec<NodeId>,
    rows: Vec<NodeRow>,
    /// Ids the store held before this run.
    known: HashSet<NodeId>,
    entry_files: HashSet<NodeId>,
    /// File indexes sorted by repository path, for lookups by path.
    by_path: Vec<usize>,
}

impl Listing {
    fn find(&self, path: &RepoPath) -> Option<usize> {
        self.by_path
            .binary_search_by(|&i| self.paths[i].cmp(path))
            .ok()
            .map(|k| self.by_path[k])
    }
}

fn run(
    opts: &IndexOptions,
    store: &mut Store,
    events: &dyn Fn(IndexEvent),
    cancel: &AtomicBool,
) -> Result<IndexSummary> {
    let started = Instant::now();
    let fresh = store.counts()?.nodes == 0;
    let threads = atlas_parse::resolve_threads(opts.threads).map_err(AtlasError::Invalid)?;
    let root = opts
        .root
        .canonicalize()
        .map_err(|e| AtlasError::io_at(&opts.root, &e))?;
    if !root.is_dir() {
        return Err(AtlasError::Invalid(format!(
            "not a folder: {}",
            opts.root.display()
        )));
    }
    let mut sum = IndexSummary {
        threads,
        ..IndexSummary::default()
    };
    check(cancel)?;
    // Compiling every query takes about 0.1 s: do it while the walk runs.
    let compiling = std::thread::spawn(Queries::new);

    // Stage 1: walk, units, containment.
    events(IndexEvent::StageStarted(Stage::Walk));
    let mut wopts = WalkOptions::new(&root);
    wopts.threads = threads;
    let walked = walk(&wopts);
    sum.config_problems = walked.config_problems.len() as u64;
    sum.walk_errors = walked.errors.len() as u64;
    let max_parse = walked
        .config
        .index
        .max_parse_bytes
        .unwrap_or(wopts.max_parse_bytes);
    let mut files = Vec::with_capacity(walked.files.len());
    let mut paths = Vec::with_capacity(walked.files.len());
    for f in walked.files {
        match RepoPath::from_rel_os(&f.rel_path) {
            Ok(p) => {
                paths.push(p);
                files.push(f);
            }
            Err(_) => sum.walk_errors += 1,
        }
    }
    sum.files = files.len() as u64;
    sum.source_bytes = files.iter().map(|f| f.size).sum();
    sum.very_large = sum.files
        > walked
            .config
            .index
            .on_demand_files
            .unwrap_or(VERY_LARGE_FILES);
    sum.walk_ms = ms(started);
    events(IndexEvent::Progress {
        stage: Stage::Walk,
        done: sum.files,
        total: Some(sum.files),
    });
    check(cancel)?;

    let git = atlas_git::open(&root)?;
    let info = git.as_ref().and_then(|g| g.info().ok());
    let head = info.as_ref().and_then(|i| i.head);
    let repo_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "repository".into());
    let units = discover_units(&files, &repo_name, &disk_reader(&root));
    let tree = build_tree(&files, &units);
    let repo_id = atlas_git::repo_id(walked.config.id.as_deref(), info.as_ref(), &root);

    // Stage 1 written: identity, then one transaction.
    events(IndexEvent::StageStarted(Stage::Write));
    let known_files = store.known_files()?;
    let mut taken: HashSet<NodeId> = HashSet::new();
    let mut known_containers = Vec::new();
    // Parse-derived fields of stored files, kept by stage 1 for files the
    // parse stage will redo, so a cancelled rerun never leaves walk-only
    // values beside the previous run's symbols.
    let mut stored_files: HashMap<NodeId, (Subkind, NodeFlags)> = HashMap::new();
    store.for_each_node(&[], |n| {
        taken.insert(n.id);
        if n.kind == NodeKind::File {
            stored_files.insert(n.id, (n.subkind, n.flags));
        }
        if matches!(n.kind, NodeKind::Unit | NodeKind::Module) {
            known_containers.push(KnownContainer {
                id: n.id,
                path: n.path,
                kind: n.kind,
            });
        }
    })?;
    let known_set = taken.clone();
    let text_mode = text::cold_mode(store, opts.text)?;
    let text_before = store.text_rows()?;
    let renames = match (&git, head, store.meta(meta_key::LAST_INDEXED_COMMIT)?) {
        (Some(repo), Some(head), Some(last)) => match unhex20(&last) {
            // A failure here only loses rename detection; content hashes
            // still pair unchanged files.
            Some(last) => atlas_git::renames_since(repo, last, head).unwrap_or_default(),
            None => Vec::new(),
        },
        _ => Vec::new(),
    };
    let known: Vec<Known> = known_files
        .into_iter()
        .map(|(id, path, content_hash)| Known {
            id,
            path,
            content_hash,
        })
        .collect();
    let seen: Vec<Seen> = paths
        .iter()
        .zip(&files)
        .map(|(p, f)| Seen {
            path: p.clone(),
            content_hash: f.hash,
        })
        .collect();
    let fa = assign_files(&known, &seen, &renames, &|id| taken.contains(&id));
    let mut seen_c: Vec<SeenContainer> = tree
        .units
        .iter()
        .map(|u| SeenContainer {
            path: u.root.clone(),
            kind: NodeKind::Unit,
        })
        .collect();
    seen_c.extend(tree.modules.iter().map(|m| SeenContainer {
        path: m.path.clone(),
        kind: NodeKind::Module,
    }));
    let ca = assign_containers(&known_containers, &seen_c, &known, &fa, &|id| {
        taken.contains(&id)
    });
    taken.extend(fa.ids.iter().copied());
    taken.extend(ca.ids.iter().copied());
    let (unit_ids, module_ids) = ca.ids.split_at(tree.units.len());
    sum.units = tree.units.len() as u64;
    sum.modules = tree.modules.len() as u64;
    sum.added = (fa.added.len() + ca.added.len()) as u64;
    sum.moved = (fa.moved.len() + ca.moved.len()) as u64;
    sum.removed = (fa.removed.len() + ca.removed.len()) as u64;

    let queries = compiling
        .join()
        .map_err(|_| AtlasError::Parse("compiling the queries panicked".into()))?
        .map_err(AtlasError::Parse)?;
    let mut container_rows = Vec::with_capacity(seen_c.len());
    for (i, u) in tree.units.iter().enumerate() {
        let parent = parent_id(tree.unit_parent[i], unit_ids, module_ids);
        container_rows.push(container_row(
            unit_ids[i],
            parent,
            NodeKind::Unit,
            &u.root,
            u.name.clone(),
        ));
    }
    for (i, m) in tree.modules.iter().enumerate() {
        let parent = parent_id(m.parent, unit_ids, module_ids);
        container_rows.push(container_row(
            module_ids[i],
            parent,
            NodeKind::Module,
            &m.path,
            base_name(&m.path),
        ));
    }
    let parse_flags: Vec<bool> = files.iter().map(|f| should_parse(f, &queries)).collect();
    let mut file_rows = Vec::with_capacity(files.len());
    let mut metrics = Vec::with_capacity(files.len() * 4);
    let mut stale_symbols = Vec::new();
    let mut stage1_rows = Vec::new();
    // Files whose parse problem metrics stage 1 settles (the others get
    // theirs from the parse stage), and the known ones among them.
    let mut clear_problems = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let id = fa.ids[i];
        let parent = parent_id(tree.file_parent[i], unit_ids, module_ids);
        let row = file_row(id, parent, &paths[i], f, parse_flags[i], &queries);
        match stored_files.get(&id) {
            Some(&(subkind, flags)) if parse_flags[i] => {
                // Parsed again below: keep what the last parse learned until
                // then, and its metrics.
                let mut kept = row.clone();
                kept.subkind = subkind;
                kept.flags = row
                    .flags
                    .union(NodeFlags(flags.bits() & PARSE_FLAGS.bits()));
                stage1_rows.push(kept);
            }
            _ => {
                stage1_rows.push(row.clone());
                walk_metrics(id, f, &mut metrics);
            }
        }
        if !parse_flags[i] {
            let problem = skipped_problem(f, &queries, max_parse);
            if known_set.contains(&id) {
                clear_problems.push(id);
            }
            problem_metrics(id, problem.as_ref(), &mut metrics);
            let kind = problem.map(|p| p.kind()).or_else(|| {
                row.flags
                    .contains(NodeFlags::STRUCTURE_ONLY)
                    .then_some(ProblemKind::NoGrammar)
            });
            if let Some(k) = kind {
                sum.count_problem(k);
            }
        }
        file_rows.push(row);
        if !parse_flags[i] && known_set.contains(&id) {
            stale_symbols.push(id);
        }
    }
    let mut aliases: Vec<(RepoPath, NodeId)> = fa
        .moved
        .iter()
        .chain(&ca.moved)
        .map(|m| (m.from.clone(), m.id))
        .collect();
    aliases.sort();
    let root_text = root.to_string_lossy().into_owned();
    let entry_files: HashSet<_> = stored_files
        .iter()
        .filter(|(_, (_, flags))| flags.contains(NodeFlags::ENTRY_POINT))
        .map(|(&id, _)| id)
        .collect();
    let mut stale_entries = crate::entries::Entries::default();
    for id in fa.removed.iter().chain(&stale_symbols) {
        if entry_files.contains(id) {
            stale_entries.forget(store, *id)?;
        }
    }
    let mut resource_state = resources::Resources::load(store)?;
    let mut removed = resources::Batch::default();
    for &id in &fa.removed {
        resource_state.replace(&mut removed, id, None, Vec::new(), &mut taken);
    }
    let mut unparsed = resources::Batch::default();
    let mut resources_complete = sum.walk_errors == 0;
    for (i, file) in files.iter().enumerate() {
        if !parse_flags[i] {
            let source = resources::Source::new(&tree, &paths, &fa.ids, i);
            let unit = tree.file_unit[i].map(|u| unit_ids[u]);
            resource_state.replace(
                &mut unparsed,
                fa.ids[i],
                unit,
                source.read(&root, file, &mut resources_complete),
                &mut taken,
            );
        }
    }
    store.write(|tx| {
        // Later batches commit separately. An interrupted pass must not
        // leave a previous run's completion marker in force.
        tx.set_meta(resources::COMPLETE, "")?;
        removed.write(tx)?;
        stale_entries.clear(tx)?;
        text::begin(tx, text_mode, text_before, &[&fa.removed, &stale_symbols])?;
        tx.delete_nodes(&fa.removed)?;
        tx.delete_nodes(&ca.removed)?;
        for id in &stale_symbols {
            tx.delete_symbols_of(*id)?;
        }
        tx.upsert_nodes(&container_rows)?;
        tx.upsert_nodes(&stage1_rows)?;
        unparsed.write(tx)?;
        tx.add_aliases(&aliases)?;
        tx.delete_metrics(&clear_problems, PROBLEM_METRICS)?;
        tx.set_metrics(&metrics)?;
        tx.set_meta(meta_key::REPO_ID, &repo_id)?;
        tx.set_meta(meta_key::ROOT, &root_text)?;
        tx.set_meta(meta_key::ATLAS_VERSION, atlas_core::VERSION)
    })?;
    drop((
        removed,
        unparsed,
        container_rows,
        metrics,
        stale_symbols,
        aliases,
        stage1_rows,
        stored_files,
        clear_problems,
    ));
    events(IndexEvent::Progress {
        stage: Stage::Write,
        done: sum.files,
        total: Some(sum.files),
    });
    events(IndexEvent::FilesReady {
        files: sum.files,
        units: sum.units,
    });
    sum.files_ready_ms = ms(started);
    check(cancel)?;

    let mut by_path: Vec<usize> = (0..paths.len()).collect();
    by_path.sort_by(|&a, &b| paths[a].cmp(&paths[b]));
    let listing = Listing {
        tree,
        unit_ids: unit_ids.to_vec(),
        files,
        paths,
        ids: fa.ids,
        rows: file_rows,
        known: known_set,
        entry_files,
        by_path,
    };
    let to_parse: Vec<usize> = (0..listing.files.len())
        .filter(|&i| parse_flags[i])
        .collect();
    sum.files_not_parsed = sum.files - to_parse.len() as u64;

    let cache = opts.parse_cache.then(|| StoreCache::open(store));
    // Stages 2 (its data) and 3, side by side.
    let stages = Stages {
        root: &root,
        listing: &listing,
        queries: &queries,
        cache: cache.as_ref(),
        threads,
        batch: opts.batch_files.max(1),
        max_parse,
        refs: opts.refs,
        started,
        text: text_mode,
    };
    stages.run(
        store,
        git.as_ref(),
        head.is_some(),
        &to_parse,
        &mut taken,
        &mut resource_state,
        &mut sum,
        events,
        cancel,
    )?;

    // Wait until every file has been seen: a later batch can still adopt
    // the last site removed by an earlier one.
    let mut orphans = resources::Batch::default();
    resource_state.finish(&mut orphans);
    if !orphans.removed.is_empty() {
        store.write(|tx| orphans.write(tx))?;
    }
    if let Some(head) = head {
        store.write(|tx| tx.set_meta(meta_key::LAST_INDEXED_COMMIT, &hex(&head)))?;
    }
    text::finish(store, text_mode)?;
    check(cancel)?;
    if resources_complete && sum.read_errors == 0 {
        store.write(|tx| tx.set_meta(resources::COMPLETE, "1"))?;
    }
    if opts.parse_cache {
        // Housekeeping: a failure here must not fail a finished index.
        let _ = prune(store, now_secs());
    }
    // Packed: 9 to 15% of source smaller on ripgrep, tokio and django
    // (docs/research/index-size.md, story #385). Like the prune, a failure
    // (no free disk for the copy) leaves a correct, larger file.
    if !cancel.load(Ordering::Relaxed) && worth_vacuum(store, fresh) {
        let _ = store.vacuum();
    }
    sum.total_ms = ms(started);
    Ok(sum)
}

/// Share of free pages past which a run that was not a first build packs
/// the file (story #385): a refresh that rewrote little leaves it alone,
/// since a vacuum rewrites the whole file.
pub(crate) const VACUUM_FREE_SHARE: f64 = 0.10;

/// Whether to `VACUUM` at the end of a run: always after a first build
/// into an empty store (rows written in arrival order leave pages part
/// full), else when free pages pass [`VACUUM_FREE_SHARE`].
pub(crate) fn worth_vacuum(store: &Store, fresh: bool) -> bool {
    if fresh {
        return true;
    }
    let pragma = |name: &str| -> i64 {
        store
            .raw_connection()
            .query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
            .unwrap_or(0)
    };
    let pages = pragma("page_count");
    pages > 0 && pragma("freelist_count") as f64 > pages as f64 * VACUUM_FREE_SHARE
}

struct Stages<'a> {
    root: &'a Path,
    listing: &'a Listing,
    queries: &'a Queries,
    cache: Option<&'a StoreCache>,
    threads: usize,
    batch: usize,
    max_parse: u64,
    refs: bool,
    started: Instant,
    text: text::Mode,
}

impl Stages<'_> {
    #[allow(clippy::too_many_arguments)]
    fn run(
        &self,
        store: &mut Store,
        git: Option<&GitRepo>,
        has_head: bool,
        to_parse: &[usize],
        taken: &mut HashSet<NodeId>,
        resource_state: &mut resources::Resources,
        sum: &mut IndexSummary,
        events: &dyn Fn(IndexEvent),
        cancel: &AtomicBool,
    ) -> Result<()> {
        // `abort` stops the helper threads: set on cancel and on any error.
        let abort = AtomicBool::new(false);
        let commits = AtomicU64::new(0);
        let total = to_parse.len() as u64;
        let (batch_tx, batch_rx) = mpsc::sync_channel::<Vec<Parsed>>(1);
        let (git_tx, git_rx) = mpsc::channel::<Result<FirstCommits>>();

        std::thread::scope(|s| {
            let mut git_pending = false;
            match git {
                Some(repo) if has_head => {
                    events(IndexEvent::StageStarted(Stage::History));
                    git_pending = true;
                    // Parsing runs at the same time: the history walk gets
                    // half the budget so both together stay near it (SDD 18.6).
                    let threads = (self.threads / 2).max(1);
                    let (abort, commits) = (&abort, &commits);
                    s.spawn(move || {
                        let r = atlas_git::first_commit_times_threads(
                            repo,
                            threads,
                            &|n| commits.store(n, Ordering::Relaxed),
                            abort,
                        );
                        let _ = git_tx.send(r);
                    });
                }
                _ => {
                    drop(git_tx);
                    events(IndexEvent::OrderReady { complete: false });
                }
            }
            events(IndexEvent::StageStarted(Stage::Parse));
            let parse = s.spawn(|| self.parse_batches(to_parse, &abort, batch_tx));

            let out = self.write_loop(
                store,
                batch_rx,
                &git_rx,
                &mut git_pending,
                &commits,
                total,
                taken,
                resource_state,
                sum,
                events,
                cancel,
                &abort,
            );
            if out.is_err() {
                abort.store(true, Ordering::Relaxed);
            }
            let parsed = parse.join();
            if !matches!(parsed, Ok(Ok(()))) {
                abort.store(true, Ordering::Relaxed);
            }
            out?;
            match parsed {
                Ok(r) => r.map_err(AtlasError::Parse)?,
                Err(_) => return Err(AtlasError::Parse("a parse worker panicked".into())),
            }
            sum.parse_ms = ms(self.started);
            // The history walk may still run: wait for it, watching cancel.
            while git_pending {
                match git_rx.recv_timeout(POLL) {
                    Ok(r) => {
                        git_pending = false;
                        self.store_history(store, r, sum, events)?;
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if cancel.load(Ordering::Relaxed) {
                            abort.store(true, Ordering::Relaxed);
                            return Err(cancelled());
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        git_pending = false;
                        events(IndexEvent::OrderReady { complete: false });
                    }
                }
            }
            Ok(())
        })
    }

    /// The parse thread: read and parse each batch on the pool, collected in
    /// file order, and hand it to the writer.
    fn parse_batches(
        &self,
        to_parse: &[usize],
        abort: &AtomicBool,
        out: mpsc::SyncSender<Vec<Parsed>>,
    ) -> std::result::Result<(), String> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(self.threads)
            .stack_size(WORKER_STACK)
            .build()
            .map_err(|e| format!("thread pool: {e}"))?;
        for chunk in to_parse.chunks(self.batch) {
            if abort.load(Ordering::Relaxed) {
                break;
            }
            let parsed: Vec<Parsed> = pool.install(|| {
                chunk
                    .par_iter()
                    .map_init(
                        || {
                            let mut ctx = ThreadCtx::new(self.queries);
                            ctx.text = self.text != text::Mode::Off;
                            ctx.refs = self.refs;
                            ctx
                        },
                        |ctx, &i| Parsed {
                            index: i,
                            result: self.parse_one(ctx, i),
                        },
                    )
                    .collect()
            });
            if out.send(parsed).is_err() {
                break;
            }
        }
        Ok(())
    }

    fn parse_one(&self, ctx: &mut ThreadCtx<'_>, i: usize) -> ParseResult {
        let l = self.listing;
        parse_one(
            self.root,
            self.max_parse,
            self.queries,
            self.cache,
            ctx,
            &l.files[i],
            (
                crate::entries::Location::new(&l.tree, &l.paths, i),
                resources::Source::new(&l.tree, &l.paths, &l.ids, i),
            ),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn write_loop(
        &self,
        store: &mut Store,
        batches: mpsc::Receiver<Vec<Parsed>>,
        git_rx: &mpsc::Receiver<Result<FirstCommits>>,
        git_pending: &mut bool,
        commits: &AtomicU64,
        total: u64,
        taken: &mut HashSet<NodeId>,
        resource_state: &mut resources::Resources,
        sum: &mut IndexSummary,
        events: &dyn Fn(IndexEvent),
        cancel: &AtomicBool,
        abort: &AtomicBool,
    ) -> Result<()> {
        let mut done = 0u64;
        let mut reported_commits = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                abort.store(true, Ordering::Relaxed);
                return Err(cancelled());
            }
            let batch = match batches.recv_timeout(POLL) {
                Ok(b) => b,
                Err(RecvTimeoutError::Timeout) => {
                    self.poll_history(
                        store,
                        git_rx,
                        git_pending,
                        commits,
                        &mut reported_commits,
                        sum,
                        events,
                    )?;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            };
            done += batch.len() as u64;
            self.write_batch(store, batch, taken, resource_state, sum)?;
            events(IndexEvent::Progress {
                stage: Stage::Parse,
                done,
                total: Some(total),
            });
            events(IndexEvent::SymbolsReady {
                files: done,
                symbols: sum.symbols,
            });
            self.poll_history(
                store,
                git_rx,
                git_pending,
                commits,
                &mut reported_commits,
                sum,
                events,
            )?;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn poll_history(
        &self,
        store: &mut Store,
        git_rx: &mpsc::Receiver<Result<FirstCommits>>,
        git_pending: &mut bool,
        commits: &AtomicU64,
        reported: &mut u64,
        sum: &mut IndexSummary,
        events: &dyn Fn(IndexEvent),
    ) -> Result<()> {
        if !*git_pending {
            return Ok(());
        }
        let n = commits.load(Ordering::Relaxed);
        if n != *reported {
            *reported = n;
            events(IndexEvent::Progress {
                stage: Stage::History,
                done: n,
                total: None,
            });
        }
        match git_rx.try_recv() {
            Ok(r) => {
                *git_pending = false;
                self.store_history(store, r, sum, events)
            }
            Err(mpsc::TryRecvError::Empty) => Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => {
                *git_pending = false;
                events(IndexEvent::OrderReady { complete: false });
                Ok(())
            }
        }
    }

    fn store_history(
        &self,
        store: &mut Store,
        r: Result<FirstCommits>,
        sum: &mut IndexSummary,
        events: &dyn Fn(IndexEvent),
    ) -> Result<()> {
        sum.history_ms = Some(ms(self.started));
        let fc = match r {
            Ok(fc) => fc,
            Err(AtlasError::Git(m)) if m == atlas_git::CANCELLED => return Err(cancelled()),
            Err(e) => {
                sum.history = Some(false);
                sum.history_error = Some(e.to_string());
                events(IndexEvent::OrderReady { complete: false });
                return Ok(());
            }
        };
        let mut rows = Vec::with_capacity(fc.times.len());
        for (path, t) in &fc.times {
            if *t == NO_COMMIT_TIME {
                continue;
            }
            if let Some(i) = self.listing.find(path) {
                rows.push((self.listing.ids[i], MetricKey::FirstCommitTime, *t as f64));
            }
        }
        store.write(|tx| tx.set_metrics(&rows))?;
        sum.history = Some(fc.complete);
        events(IndexEvent::OrderReady {
            complete: fc.complete,
        });
        Ok(())
    }

    /// Give symbols their ids, in file order, and write one batch in one
    /// transaction.
    fn write_batch(
        &self,
        store: &mut Store,
        batch: Vec<Parsed>,
        taken: &mut HashSet<NodeId>,
        resource_state: &mut resources::Resources,
        sum: &mut IndexSummary,
    ) -> Result<()> {
        let l = self.listing;
        let mut file_rows = Vec::with_capacity(batch.len());
        let mut entries = crate::entries::Entries::default();
        let mut resource_batch = resources::Batch::default();
        let mut symbols = Vec::new();
        let mut metrics = Vec::with_capacity(batch.len() * 4);
        let mut clear = Vec::new();
        let mut clear_problems = Vec::with_capacity(batch.len());
        let mut words = text::Batch::default();
        for p in batch {
            let i = p.index;
            let id = l.ids[i];
            let mut row = l.rows[i].clone();
            if l.known.contains(&id) {
                clear.push(id);
            }
            clear_problems.push(id);
            if l.entry_files.contains(&id) {
                entries.forget(store, id)?;
            }
            let (fp, hash, len, cached, routes, sites) = match p.result {
                Ok(r) => r,
                Err(problem) => {
                    resource_state.replace(&mut resource_batch, id, None, vec![], taken);
                    sum.read_errors += 1;
                    sum.count_problem(problem.kind());
                    row.flags.insert(atlas_core::NodeFlags::NOT_PARSED);
                    problem_metrics(id, Some(&problem), &mut metrics);
                    file_rows.push(row);
                    continue;
                }
            };
            sum.files_parsed += 1;
            if cached {
                sum.cache_hits += 1;
            } else {
                sum.cache_misses += 1;
            }
            if let Some(p) = &fp.problem {
                sum.count_problem(p.kind());
            }
            problem_metrics(id, fp.problem.as_ref(), &mut metrics);
            apply_parse(&mut row, &fp, hash);
            let mut stored = if l.known.contains(&id) {
                store.symbols_of(id)?
            } else {
                Vec::new()
            };
            let known = known_keys(&mut stored);
            let parsed = parsed_keys(&fp);
            let sa = assign_symbols(id, &l.paths[i], &known, &parsed, &|x| taken.contains(&x));
            taken.extend(sa.ids.iter().copied());
            words.add(id, &fp, &sa.ids);
            let first = symbols.len();
            symbol_rows(&row, &fp, &sa.ids, &mut symbols);
            entries.bind(&mut row, &mut symbols[first..], routes, taken);
            let unit = l.tree.file_unit[i].map(|u| l.unit_ids[u]);
            resource_state.replace(&mut resource_batch, id, unit, sites, taken);
            parse_metrics(id, &fp, &sa.ids, len, &mut metrics);
            sum.symbols += fp.symbols.len() as u64;
            file_rows.push(row);
        }
        if self.text == text::Mode::Keep {
            words.forget.clone_from(&clear);
        }
        sum.text_rows += words.len();
        let (new_entries, hit_keys) = self.cache.map(StoreCache::drain).unwrap_or_default();
        let now = now_secs();
        // Each known file's new symbols: kept with their numbers, the
        // file's other symbols deleted once the new ones are written.
        let mut kept: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        entries.finish();
        for s in symbols.iter().chain(&entries.nodes) {
            if let Some(f) = s.file {
                kept.entry(f).or_default().push(s.id);
            }
        }
        store.write(|tx| {
            entries.clear(tx)?;
            flush(tx, &new_entries, &hit_keys, now)?;
            text::forget(tx, &words)?;
            tx.delete_metrics(&clear_problems, PROBLEM_METRICS)?;
            tx.upsert_nodes(&file_rows)?;
            tx.upsert_nodes(&symbols)?;
            entries.insert(tx)?;
            resource_batch.write(tx)?;
            for id in &clear {
                tx.retain_symbols_of(*id, kept.get(id).map_or(&[], Vec::as_slice))?;
            }
            text::insert(tx, &words)?;
            tx.set_metrics(&metrics)
        })
    }
}

/// Read one file (never through a link, never past the size limit) and
/// extract it, through the parse cache when there is one. The hash is of
/// the bytes parsed; the flag is true for a cache hit. Shared with the
/// incremental update (#82) and the resolve stage (#301). With
/// `ctx.refs` on, the cache entry is the one with references.
pub(crate) fn parse_one(
    root: &Path,
    max_parse: u64,
    queries: &Queries,
    cache: Option<&StoreCache>,
    ctx: &mut ThreadCtx<'_>,
    f: &FileEntry,
    (location, source): (crate::entries::Location<'_>, resources::Source<'_>),
) -> ParseResult {
    let path = root.join(&f.rel_path);
    let unreadable = |_| ParseProblem::Unreadable;
    let meta = std::fs::symlink_metadata(&path).map_err(unreadable)?;
    if !meta.file_type().is_file() {
        return Err(ParseProblem::Unreadable);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .map_err(unreadable)?
        .take(max_parse + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 > max_parse {
        return Err(ParseProblem::TooLarge {
            bytes: bytes.len() as u64,
        });
    }
    let hash = *blake3::hash(&bytes).as_bytes();
    let len = bytes.len() as u64;
    let key = CacheKey {
        content_hash: hash,
        lang: f.lang,
        fingerprint: if ctx.refs {
            queries.fingerprint_with_refs(f.lang)
        } else {
            queries.fingerprint(f.lang)
        },
    };
    // Fingerprint 0: no grammar, nothing worth caching.
    let cache = cache.filter(|_| key.fingerprint != 0);
    let (fp, cached) = if let Some(mut fp) = cache.and_then(|c| c.get(&key)) {
        // The cache keeps no words (story #315): parse again for them.
        if ctx.text {
            fp.text = atlas_parse::extract_text(ctx, f.lang, &bytes, &fp.symbols);
        }
        (fp, true)
    } else {
        let fp = extract_file(ctx, f.lang, &bytes);
        if let Some(c) = cache {
            c.put(&key, &fp);
        }
        (fp, false)
    };
    let routes = location.routes(f.lang, &bytes, &fp);
    let sites = source.script(f, &bytes);
    Ok((fp, hash, len, cached, routes, sites))
}
