//! Incremental re-resolution after a save (SDD 18.2, story #306): "A
//! changed file is re-parsed, its symbols are diffed against the old set,
//! and only references into and out of that file are re-resolved. A reverse
//! index from name to referrers makes that lookup direct."
//!
//! [`LinkState`] holds what the resolve stage's first pass reads
//! ([`crate::index_links`]): every file's row, symbols, imports and
//! `Inherit` references, the units and the manifests. Per update it is
//! patched with the files the update wrote. The symbol table and the
//! language resolvers' states built from it are kept between updates
//! (story #410, [`crate::links_kept`]) while every file an update wrote
//! reads the same to them once line numbers are ranked (a save inside a
//! body). A file whose symbols, imports or flags changed (only the flags
//! links read, [`crate::links::link_flags`]), with the file
//! list, paths, languages and units as they were, is patched into them
//! (story #416, [`LinkUpdateStats::patched`]): the table per file, each
//! language's state in place where it can ([`atlas_resolve::core::LangState::update`])
//! or built again alone. Any other change builds them all again
//! ([`LinkUpdateStats::rebuilt`]). With
//! [`crate::SessionOptions::link_check`] (tests) a kept or patched state is
//! compared with one built afresh, and so is every resolve on it; a
//! difference fails the update.
//!
//! The rule that keeps this honest is the incremental update's own: after
//! every update and every background step has run, the store holds what
//! [`crate::index_cold`] then [`crate::index_links`] would write on the same
//! tree. The files re-resolved for an update are:
//!
//! - every file the update wrote (its references are in the update's parse);
//! - **referrers by name**: files whose name index rows (`ref_name`) hold a
//!   name a touched file gained or lost. A symbol counts by its short name,
//!   qualified name, kind, exported flag, parent and id, so a symbol whose id
//!   changed is lost and gained. Names imported or re-exported by a touched
//!   file whose imports changed count too;
//! - **referrers by edge**: files with an edge into a touched file, or into
//!   one of its symbols, when the file's imports, `Inherit` references, path,
//!   language, unit or link flags changed, or it is gone; and files with an edge
//!   into a symbol that is gone (the store's `edge_dst` index);
//! - **referrers by path**: for a file added, removed or moved, and for a
//!   module symbol gained or lost, files whose imports name one of its path
//!   segments (file stem and folders) or the module, read from the inputs
//!   held in memory.
//!
//! A body-only save changes none of these signatures: that file alone is
//! re-resolved.
//!
//! **Wide changes** (open question Q25): when the referrers are more than
//! [`REFERRERS_NOW`], the touched files are re-resolved in the update and
//! the referrers are queued for the background pass ([`LinkState::step`]),
//! which takes [`STEP_FILES`] at a time, each step its own transaction. Edges
//! into a node that is gone never wait for it: the update rewrites the rows
//! of every file holding one, without them.
//!
//! **Full relink**: a manifest (`Cargo.toml`, `package.json`,
//! `pyproject.toml`, `tsconfig*.json`, ...) touched, a unit or module added,
//! removed or moved, a file that roots a module tree (`lib.rs`, `main.rs`,
//! `mod.rs`, `__init__.py`) added, removed or moved, or more than
//! [`FULL_RELINK_FILES`] files touched: the update only removes edges into
//! nodes that are gone, and the background pass reads the inputs again from
//! the store and re-resolves every file. Opening a session does the same,
//! except on a store whose links came with a SCIP index.
//!
//! **Measures** (story #312): an update or background step that writes
//! link rows bumps `links_version` in the same transaction, so measures
//! computed from the old links read as stale (`measure::is_current` is
//! false) until the next full run measures again. The session does not
//! measure.
//!
//! **SCIP** (story #309): without [`crate::SessionOptions::scip`] the
//! session never reads a SCIP index. A file it re-resolves (an edited file,
//! a referrer, every file after a full relink) gets the resolver's edges in
//! place of its Exact ones; other files keep theirs. The `scip_*` meta keys
//! still describe the import that was run. With it (story #457), see
//! [`crate::scip_live`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use atlas_core::refs::name_key;
use atlas_core::{
    AtlasError, EdgeKind, FileRefs, Import, ImportForm, Lang, NodeId, NodeKind, RefKind, RepoPath,
    Result,
};
use atlas_graph::{EdgeRow, NodeRow, SiteRow, Store, WriteTx};
use atlas_parse::{FileParse, Queries, ThreadCtx};
use atlas_resolve::core::{
    FileIdx, FileInput, FileMap, LangResolver, PreparedSet, Registry, Repo, SymbolIn, SymbolTable,
    resolve_file_as,
};
use atlas_resolve::lang::Manifests;
use rayon::prelude::*;

use crate::cache::{StoreCache, flush, now_secs};
use crate::cold::WORKER_STACK;
use crate::links::{
    FileRow, Held, Reader, Units, has_dangling_rows, has_refs, is_manifest_name, kept_for_prepare,
    link_flags, load_rows, manifest_rank, owners, prepare_binding, read_manifests, ref_names,
    rows_of, stored_rows, symbols_from_parse, symbols_from_rows,
};
use crate::links_kept::{Kept, repo_of, repo_of_refs, same_for_prepare};
use crate::scip_live::{ScipLive, ScipShared};
use atlas_resolve::scip::import::merge_file_edges;

/// Referrers re-resolved inside the update; more are queued for the
/// background pass (open question Q25: 200).
pub const REFERRERS_NOW: usize = 200;

/// Files touched by one update above which the update queues a full relink
/// instead of working per file.
pub const FULL_RELINK_FILES: usize = 2_000;

/// Files changed since the last build of the resolver state above which it
/// is built again rather than patched (story #416): a patch costs about
/// the same per file as the build does, plus a pass over each language's
/// whole-repository parts.
pub const PATCH_FILES: usize = 256;

/// Files the background pass re-resolves per chunk (one transaction each);
/// a waiting update gets the store between chunks.
pub const STEP_FILES: usize = 500;

/// Files one background step re-resolves with one build of the symbol
/// table and resolvers, in chunks, unless an update is waiting.
pub const STEP_MAX_FILES: usize = 50_000;

/// What a listener learns after each link update and each step of the
/// background pass.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkChange {
    /// The files whose outgoing or incoming edges changed, sorted, each
    /// once; empty when no edge changed.
    pub files: Vec<NodeId>,
    /// What the update or step did.
    pub stats: LinkUpdateStats,
}

/// What one link update, or one step of the background pass, did. Times
/// are milliseconds on the update's thread; never stored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkUpdateStats {
    /// A step of the background pass, not part of an update.
    pub background: bool,
    /// The inputs were read again from the store in this step.
    pub reloaded: bool,
    /// The update queued a full relink (see the module notes).
    pub full: bool,
    /// Files the update wrote or removed.
    pub touched: u64,
    /// Names gained or lost.
    pub names: u64,
    /// Other files whose edges may change: by name, by edge and by path.
    pub referrers: u64,
    /// Files re-resolved now, sorted.
    pub resolved: Vec<NodeId>,
    /// Referrers queued for the background pass by this update.
    pub deferred: u64,
    /// Files waiting for the background pass after this update.
    pub pending: u64,
    /// Files whose edges, sites or names were written.
    pub files_written: u64,
    /// Edges into or out of a node that is gone, removed from files not
    /// re-resolved.
    pub killed: u64,
    /// Files re-resolved as referrers whose references in the parse cache
    /// no longer match their stored symbols or imports: their stored rows
    /// are kept until their own update.
    pub skipped: u64,
    /// Parse cache reads of referrers.
    pub cache_hits: u64,
    pub cache_misses: u64,
    /// Patching the inputs and finding referrers.
    pub plan_ms: f64,
    /// Building or patching the symbol table and the resolvers' states (0
    /// when the kept ones were used as they were).
    pub prepare_ms: f64,
    /// The symbol table and the prepared resolvers were built in this
    /// update or step, not kept from an earlier one (story #410).
    pub rebuilt: bool,
    /// Files whose changes were patched into the kept symbol table and
    /// resolver states in this update or step (story #416); 0 when they
    /// were kept as they were or built again.
    pub patched: u64,
    /// Of the language resolvers' states, those built again by a patch
    /// (a change one could not take in place).
    pub states_rebuilt: u32,
    /// The first language of each state updated in place by a patch, and
    /// of each built again (story #418).
    pub states_updated_langs: Vec<Lang>,
    pub states_rebuilt_langs: Vec<Lang>,
    /// Resolves on the kept state compared with a fresh build
    /// ([`crate::SessionOptions::link_check`]); a difference fails the
    /// update.
    pub checked: u64,
    pub resolve_ms: f64,
    /// Writing rows (inside the update's transaction).
    pub write_ms: f64,
    /// All of the above.
    pub ms: f64,
    /// Heap bytes of the resolver state: inputs held between updates, the
    /// old inputs of files not yet patched in and the symbol table (0 when
    /// nothing was resolved). The language resolvers' states are not
    /// counted.
    pub state_bytes: u64,
}

/// One file the update wrote.
pub(crate) struct WrittenFile<'a> {
    pub row: &'a NodeRow,
    /// The new symbol rows when they changed.
    pub symbols: Option<&'a [NodeRow]>,
    /// The file's symbols are gone (with `symbols` `None`).
    pub drop_symbols: bool,
    /// The update's parse, with references, when the file was parsed.
    pub parse: Option<&'a FileParse>,
}

/// What an update touched.
pub(crate) struct Touched<'a> {
    pub written: Vec<WrittenFile<'a>>,
    pub removed: &'a [NodeId],
    /// A unit or module row was added, removed or changed.
    pub containers_changed: bool,
}

/// New rows of one file.
struct FileRows {
    file: NodeId,
    edges: Option<(Vec<EdgeRow>, Vec<SiteRow>)>,
    /// (old, new) name index keys.
    names: Option<(Vec<u64>, Vec<u64>)>,
}

/// Rows to write in the update's transaction.
pub(crate) struct LinkPlan {
    rows: Vec<FileRows>,
    /// Files gone: every row they own goes.
    drop: Vec<NodeId>,
    cache: Option<Cached>,
    stats: LinkUpdateStats,
    /// The store's `links_version` before the plan: bumped by the write
    /// when it changes any row, so measures computed from the old links
    /// read as stale (story #312) until the next full run measures again.
    version: u64,
}

/// What a written plan leaves for the in-memory graph and listeners.
#[derive(Clone, Debug, Default)]
pub(crate) struct LinkOutcome {
    /// Files whose rows were written, gone files included, sorted.
    pub written: Vec<NodeId>,
    pub stats: LinkUpdateStats,
    /// More files wait for the background pass.
    pub pending: bool,
}

impl LinkPlan {
    /// Write the plan's rows into `tx`.
    pub(crate) fn write(&mut self, tx: &mut WriteTx<'_>) -> Result<()> {
        let t = Instant::now();
        if let Some((entries, hits)) = &self.cache {
            flush(tx, entries, hits, now_secs())?;
        }
        if !self.rows.is_empty() || !self.drop.is_empty() {
            tx.set_meta(
                crate::measure::LINKS_VERSION,
                &(self.version + 1).to_string(),
            )?;
        }
        for &f in &self.drop {
            tx.replace_file_edges(f, &[], &[])?;
            tx.replace_ref_names(f, &[])?;
        }
        for r in &self.rows {
            if let Some((e, s)) = &r.edges {
                tx.replace_file_edges(r.file, e, s)?;
            }
            if let Some((old, new)) = &r.names {
                tx.replace_ref_names_from(r.file, old, new)?;
            }
        }
        self.stats.write_ms = ms(t);
        self.stats.ms += self.stats.write_ms;
        Ok(())
    }

    /// The outcome once the transaction is committed.
    pub(crate) fn outcome(self, pending: usize) -> LinkOutcome {
        let mut written: Vec<NodeId> = self
            .rows
            .iter()
            .map(|r| r.file)
            .chain(self.drop.iter().copied())
            .collect();
        written.sort_unstable();
        written.dedup();
        let mut stats = self.stats;
        stats.pending = pending as u64;
        stats.files_written = written.len() as u64;
        LinkOutcome {
            written,
            stats,
            pending: pending > 0,
        }
    }
}

/// Parse cache entries to write and hits to record.
type Cached = (crate::cache::Queued, crate::cache::HitKeys);

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

fn db(e: impl std::fmt::Display) -> AtlasError {
    AtlasError::Store(e.to_string())
}

/// The language resolvers of a run, given the manifests.
pub(crate) type Resolvers = fn(Arc<Manifests>) -> Vec<Box<dyn LangResolver>>;

/// The resolve stage's inputs, kept between updates (see the module notes).
pub(crate) struct LinkState {
    cancel: Arc<AtomicBool>,
    root: PathBuf,
    queries: Queries,
    resolvers: Resolvers,
    parse_cache: bool,
    pool: rayon::ThreadPool,
    /// The inputs below match the store. False until the background pass
    /// has read them, and after a full relink was queued.
    loaded: bool,
    /// Sorted by path; `held` parallel.
    files: Vec<FileRow>,
    held: Vec<Arc<Held>>,
    /// The symbol table and the language resolvers' states built from
    /// inputs that read the same to them as `files` and `held` (see the
    /// module notes), in the same order, except for the files in `dirty`;
    /// `None` when they must be built again.
    kept: Option<Kept>,
    /// Files whose inputs changed since `kept` was built or patched, by
    /// index, with the inputs `kept` holds for them: patched in before the
    /// next resolve (story #416).
    dirty: BTreeMap<usize, Arc<Held>>,
    /// Files `kept` has that are gone, and files it lacks, since it was
    /// built or patched (story #418): patched in with `dirty`.
    reshape: Option<Reshape>,
    /// Compare resolves on a kept state with a fresh build.
    check: bool,
    /// [`held_bytes`] of every file, kept as files change.
    held_sum: u64,
    /// Bytes of the kept symbol table.
    kept_sum: u64,
    by_id: HashMap<NodeId, usize>,
    units: Units,
    /// The unit of every unit and module row.
    unit_of: HashMap<NodeId, Option<NodeId>>,
    manifests: Arc<Manifests>,
    /// Files the background pass still has to re-resolve.
    pending: BTreeSet<NodeId>,
    /// The inputs have been read once (the session's open).
    opened: bool,
    /// The session's SCIP index (story #457).
    scip: Option<ScipLive>,
}

/// How the file list moved away from the one the kept state was built or
/// last patched with (story #418).
#[derive(Default)]
struct Reshape {
    /// The rows of the files it had that are gone (or moved), with the
    /// inputs it holds for them.
    removed: Vec<(FileRow, Arc<Held>)>,
    /// Files there now that it lacks (added or moved).
    added: HashSet<NodeId>,
}

/// File names that root a module tree or a source root: adding, removing
/// or moving one changes how other files' paths resolve.
fn roots_a_tree(name: &[u8]) -> bool {
    matches!(
        name,
        b"lib.rs" | b"main.rs" | b"mod.rs" | b"__init__.py" | b"__init__.pyi"
    )
}

/// Whether touching a file at `path` in any way changes the units or the
/// manifests the language resolvers read.
fn is_manifest(path: &RepoPath) -> bool {
    path.file_name().is_some_and(|n| {
        is_manifest_name(n) || manifest_rank(n).is_some() || n == b"ProjectVersion.txt"
    })
}

/// The segments a path can be named by in an import: each folder and the
/// file name without its extension.
fn path_tokens(path: &RepoPath, out: &mut HashSet<String>) {
    for part in path.as_bytes().split(|&b| b == b'/') {
        let stem = match part.iter().rposition(|&b| b == b'.') {
            Some(0) | None => part,
            Some(i) => &part[..i],
        };
        if !stem.is_empty() {
            out.insert(String::from_utf8_lossy(stem).into_owned());
        }
    }
}

/// Files that may hold the module declaring a file at `path`: `lib.rs`,
/// `main.rs`, `mod.rs` and `__init__.py` in each folder above it, and
/// `<folder>.rs` beside each such folder. The Rust resolver gives a module
/// inferred from its path a Likely edge from the nearest of these.
fn declaring_candidates(path: &RepoPath, out: &mut Vec<RepoPath>) {
    let mut dir = path.parent();
    while let Some(d) = dir {
        for name in ["lib.rs", "main.rs", "mod.rs", "__init__.py", "__init__.pyi"] {
            if let Ok(p) = RepoPath::from_bytes(if d.is_root() {
                name.as_bytes().to_vec()
            } else {
                [d.as_bytes(), b"/", name.as_bytes()].concat()
            }) {
                out.push(p);
            }
        }
        if let (Some(up), Some(n)) = (d.parent(), d.file_name()) {
            let file = [n, b".rs"].concat();
            let bytes = if up.is_root() {
                file
            } else {
                [up.as_bytes(), b"/", &file].concat()
            };
            if let Ok(p) = RepoPath::from_bytes(bytes) {
                out.push(p);
            }
        }
        dir = d.parent();
    }
}

/// The two bits of a word in an import filter ([`import_words`]): FNV-1a,
/// fixed, so the filter does not depend on the process.
fn word_bits(w: &str) -> [u8; 2] {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in w.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    [(h & 255) as u8, ((h >> 8) & 255) as u8]
}

fn has_word(filter: &[u64; 4], w: &[u8; 2]) -> bool {
    w.iter()
        .all(|&b| filter[usize::from(b >> 6)] & (1 << (b & 63)) != 0)
}

/// Every word the path scan matches in `h`'s imports (module segments,
/// names, aliases) as a 256-bit filter, made once per held input: a file
/// whose filter lacks every word looked for is passed over unread.
fn import_words(h: &Held) -> &[u64; 4] {
    h.words.get_or_init(|| {
        let mut f = [0u64; 4];
        let mut put = |w: &str| {
            for b in word_bits(w) {
                f[usize::from(b >> 6)] |= 1 << (b & 63);
            }
        };
        for i in &h.refs.imports {
            module_segments(&i.module).for_each(&mut put);
            for n in &i.names {
                put(&n.name);
                if let Some(a) = &n.alias {
                    put(a);
                }
            }
        }
        f
    })
}

/// Identifier-like segments of an import's module text (`crate::a::b`,
/// `a.b`, `./a/b`).
fn module_segments(module: &str) -> impl Iterator<Item = &str> {
    module
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '$'))
        .filter(|s| !s.is_empty())
}

/// What other files can see of a file's symbols: one entry per symbol, in
/// a canonical order (lines left out).
type SymSig = Vec<(String, String, u8, bool, NodeId, Option<NodeId>)>;

fn sym_sig(symbols: &[SymbolIn]) -> SymSig {
    let mut v: SymSig = symbols
        .iter()
        .map(|s| {
            let parent = s.parent.and_then(|p| symbols.get(p as usize)).map(|p| p.id);
            (
                s.name.clone(),
                s.qualified.clone(),
                s.kind.value(),
                s.exported,
                s.id,
                parent,
            )
        })
        .collect();
    v.sort();
    v
}

/// Imports, `Inherit` references, and the type bindings `prepare` reads
/// (`Field`, `Return`, `ReturnTry`, and module-level names), lines left out; then where the inline modules and the
/// imports sit: each inline module's path, then the inline module path
/// holding each import outside a function (bug #395).
type ImportSig = (
    Vec<(String, u8, u8, Vec<(String, Option<String>)>, Option<u32>)>,
    Vec<(String, String, Option<u32>)>,
    Vec<(u8, Option<u32>, String, String, String)>,
    Vec<String>,
);

fn import_sig(refs: &FileRefs) -> ImportSig {
    let imports = refs
        .imports
        .iter()
        .map(|i| {
            (
                i.module.clone(),
                i.form.value(),
                i.level,
                i.names
                    .iter()
                    .map(|n| (n.name.clone(), n.alias.clone()))
                    .collect(),
                i.scope,
            )
        })
        .collect();
    let inherits = refs
        .refs
        .iter()
        .filter(|r| r.kind == RefKind::Inherit)
        .map(|r| (r.name.clone(), r.qualifier.clone(), r.scope))
        .collect();
    let fields = refs
        .bindings
        .iter()
        .filter(|b| prepare_binding(b))
        .map(|b| {
            (
                b.kind.value(),
                b.scope,
                b.name.clone(),
                b.type_name.clone(),
                b.type_qualifier.clone(),
            )
        })
        .collect();
    let at = |line| atlas_core::refs::module_path_at(&refs.modules, line);
    let places = refs
        .modules
        .iter()
        .map(|m| at(m.line))
        .chain(refs.imports.iter().map(|i| {
            if i.scope.is_some() {
                String::new()
            } else {
                at(i.line)
            }
        }))
        .collect();
    (imports, inherits, fields, places)
}

/// Names a change of the bindings `prepare` reads can matter to: the field or function, its type and the symbol holding it (story
/// #305: calls on a field resolve through its declared type; bug #386: the
/// next link of a chain through the function's return type).
fn field_names(refs: &FileRefs, symbols: &[SymbolIn], out: &mut BTreeSet<String>) {
    for b in refs.bindings.iter().filter(|b| prepare_binding(b)) {
        out.insert(b.name.clone());
        if !b.type_name.is_empty() {
            out.insert(b.type_name.clone());
        }
        if let Some(s) = b.scope.and_then(|i| symbols.get(i as usize)) {
            out.insert(s.name.clone());
        }
    }
}

/// Names an import binds or re-exports.
fn import_names(i: &Import, out: &mut BTreeSet<String>) {
    for n in &i.names {
        out.insert(n.name.clone());
        if let Some(a) = &n.alias {
            out.insert(a.clone());
        }
    }
    if let Some(last) = module_segments(&i.module).last() {
        out.insert(last.to_owned());
    }
}

/// Approximate heap bytes of one file's held inputs.
fn held_bytes(f: &FileRow, h: &Held) -> u64 {
    let syms: usize = h
        .symbols
        .iter()
        .map(|s| std::mem::size_of::<SymbolIn>() + s.name.capacity() + s.qualified.capacity())
        .sum();
    let imports: usize = h
        .refs
        .imports
        .iter()
        .map(|i| {
            std::mem::size_of::<Import>()
                + i.module.capacity()
                + i.names
                    .iter()
                    .map(|n| {
                        std::mem::size_of::<atlas_core::ImportedName>()
                            + n.name.capacity()
                            + n.alias.as_ref().map_or(0, String::capacity)
                    })
                    .sum::<usize>()
        })
        .sum();
    let refs: usize = h
        .refs
        .refs
        .iter()
        .map(|r| {
            std::mem::size_of::<atlas_core::Reference>()
                + r.name.capacity()
                + r.qualifier.capacity()
        })
        .sum();
    (std::mem::size_of::<FileRow>()
        + std::mem::size_of::<Held>()
        + f.path.as_bytes().len()
        + syms
        + imports
        + refs) as u64
}

/// The files owning an edge into `dst` (the file of its source), not
/// counting edges with no sites (`ChangesWith`).
fn owners_of_edges_into(store: &Store, dst: NodeId, out: &mut BTreeSet<NodeId>) -> Result<()> {
    let mut st = store
        .raw_connection()
        .prepare_cached(
            "SELECT DISTINCT coalesce(f.hash, n.hash) FROM edge e \
             JOIN node n ON n.id = e.src LEFT JOIN node f ON f.id = n.file \
             WHERE e.dst = (SELECT id FROM node WHERE hash = ?1) AND e.kind != ?2",
        )
        .map_err(db)?;
    let rows = st
        .query_map(
            [dst.as_i64(), i64::from(EdgeKind::ChangesWith.value())],
            |r| r.get::<_, i64>(0),
        )
        .map_err(db)?;
    for r in rows {
        out.insert(NodeId::from_i64(r.map_err(db)?));
    }
    Ok(())
}

impl LinkState {
    /// A state with nothing read yet: the first background step reads the
    /// inputs from the store and re-resolves every file.
    pub(crate) fn new(
        root: &Path,
        threads: usize,
        parse_cache: bool,
        resolvers: Resolvers,
        check: bool,
        cancel: Arc<AtomicBool>,
    ) -> Result<LinkState> {
        let queries = Queries::new().map_err(AtlasError::Parse)?;
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.max(1))
            .stack_size(WORKER_STACK)
            .build()
            .map_err(|e| AtlasError::Invalid(format!("thread pool: {e}")))?;
        Ok(LinkState {
            cancel,
            root: root.to_path_buf(),
            queries,
            resolvers,
            parse_cache,
            pool,
            loaded: false,
            files: Vec::new(),
            held: Vec::new(),
            kept: None,
            dirty: BTreeMap::new(),
            reshape: None,
            check,
            held_sum: 0,
            kept_sum: 0,
            by_id: HashMap::new(),
            units: Units { rows: Vec::new() },
            unit_of: HashMap::new(),
            manifests: Arc::new(Manifests::new()),
            pending: BTreeSet::new(),
            opened: false,
            scip: None,
        })
    }

    /// Use the SCIP index at `path` (story #457): read at the first load,
    /// its report written to `shared`.
    pub(crate) fn with_scip(mut self, path: PathBuf, shared: ScipShared) -> LinkState {
        self.scip = Some(ScipLive::new(path, shared));
        self
    }

    /// Whether the background pass has work.
    pub(crate) fn has_work(&self) -> bool {
        !self.loaded || !self.pending.is_empty() || self.scip_due()
    }

    /// The SCIP import's record is still to be written (story #457): an
    /// update may have re-resolved the last queued files itself.
    fn scip_due(&self) -> bool {
        self.scip.as_ref().is_some_and(ScipLive::due)
    }

    /// Forget the inputs: the next background step reads them again and
    /// re-resolves every file. For an update that failed after this state
    /// changed.
    pub(crate) fn invalidate(&mut self) {
        self.loaded = false;
        self.pending.clear();
        self.drop_kept();
    }

    /// The kept state no longer holds: build it again before the next
    /// resolve.
    fn drop_kept(&mut self) {
        self.kept = None;
        self.dirty.clear();
        self.reshape = None;
    }

    /// Approximate heap bytes of the inputs held between updates.
    pub(crate) fn held_bytes(&self) -> u64 {
        let manifests: usize = self
            .manifests
            .iter()
            .map(|(p, t)| p.as_bytes().len() + t.capacity())
            .sum();
        self.held_sum
            + (self.files.capacity() * std::mem::size_of::<FileRow>()
                + self.held.capacity() * std::mem::size_of::<Arc<Held>>()) as u64
            + self.kept.as_ref().map_or(0, |_| self.kept_sum)
            + self
                .dirty
                .iter()
                .map(|(&i, h)| held_bytes(&self.files[i], h))
                .sum::<u64>()
            + self.reshape.as_ref().map_or(0, |r| {
                r.removed.iter().map(|(f, h)| held_bytes(f, h)).sum::<u64>()
                    + (r.added.capacity() * 16) as u64
            })
            + (self.by_id.capacity() * 24) as u64
            + (self.unit_of.capacity() * 32) as u64
            + manifests as u64
            + self.scip.as_ref().map_or(0, ScipLive::bytes)
    }

    fn new_ctx(&self) -> ThreadCtx<'_> {
        let mut ctx = ThreadCtx::new(&self.queries);
        ctx.refs = true;
        ctx
    }

    /// Read the inputs from the store: the resolve stage's first pass.
    /// Returns the files that own rows but are no longer in the store.
    fn load(&mut self, store: &mut Store, stats: &mut LinkUpdateStats) -> Result<Vec<NodeId>> {
        let cancel = &self.cancel;
        let (files, units) = load_rows(store)?;
        let mut parent: HashMap<NodeId, (Option<NodeId>, NodeKind)> = HashMap::new();
        store.for_each_node(&[NodeKind::Unit, NodeKind::Module], |n| {
            parent.insert(n.id, (n.parent, n.kind));
        })?;
        let unit_of = parent
            .keys()
            .map(|&id| {
                let mut p = Some(id);
                let mut unit = None;
                for _ in 0..4096 {
                    match p.and_then(|x| parent.get(&x).map(|v| (x, *v))) {
                        Some((x, (_, NodeKind::Unit))) => {
                            unit = Some(x);
                            break;
                        }
                        Some((_, (up, _))) => p = up,
                        None => break,
                    }
                }
                (id, unit)
            })
            .collect();
        let mut stored = Vec::with_capacity(files.len());
        for f in &files {
            crate::cold::check(cancel)?;
            stored.push(
                if f.hash.is_some() && f.flags.bits() & crate::links::UNPARSED.bits() == 0 {
                    store.symbols_of(f.id)?
                } else {
                    Vec::new()
                },
            );
        }
        let cache = self.parse_cache.then(|| StoreCache::live(store, cancel));
        let reader = Reader {
            root: &self.root,
            queries: &self.queries,
            cache: cache.as_ref(),
        };
        let queries = &self.queries;
        let part: Vec<(Held, Option<bool>)> = self.pool.install(|| {
            files
                .par_iter()
                .zip(stored)
                .take_any_while(|_| !cancel.load(Ordering::Relaxed))
                .map_init(
                    || self.new_ctx(),
                    |ctx, (f, mut stored)| {
                        if !has_refs(f, queries) {
                            return (
                                Held {
                                    symbols: symbols_from_rows(f.lang, stored),
                                    ..Held::default()
                                },
                                None,
                            );
                        }
                        match reader.load(ctx, f) {
                            Some((fp, hit)) => match symbols_from_parse(f.lang, &fp, &mut stored) {
                                Some(symbols) => (
                                    Held {
                                        symbols,
                                        refs: kept_for_prepare(fp.refs, f.lang),
                                        resolve: true,
                                        ..Held::default()
                                    },
                                    Some(hit),
                                ),
                                None => (
                                    Held {
                                        symbols: symbols_from_rows(f.lang, stored),
                                        unmatched: true,
                                        ..Held::default()
                                    },
                                    Some(hit),
                                ),
                            },
                            None => (
                                Held {
                                    symbols: symbols_from_rows(f.lang, stored),
                                    stale: true,
                                    ..Held::default()
                                },
                                None,
                            ),
                        }
                    },
                )
                .collect()
        });
        crate::cold::check(cancel)?;
        let mut held = Vec::with_capacity(part.len());
        for (h, hit) in part {
            match hit {
                Some(true) => stats.cache_hits += 1,
                Some(false) => stats.cache_misses += 1,
                None => {}
            }
            held.push(Arc::new(h));
        }
        if let Some(c) = &cache {
            let (entries, hits) = c.drain();
            if !entries.is_empty() || !hits.is_empty() {
                store.write(|tx| flush(tx, &entries, &hits, now_secs()))?;
            }
        }
        // Rows of deleted nodes (a cancelled cold run can leave them) cannot
        // be named by id: swept here (story #385).
        store.write(|tx| tx.delete_orphans())?;
        let present: HashSet<NodeId> = files.iter().map(|f| f.id).collect();
        let mut gone = owners(store, "edge_site")?;
        gone.extend(owners(store, "ref_name")?);
        gone.sort_unstable();
        gone.dedup();
        gone.retain(|id| !present.contains(id));
        self.manifests = Arc::new(read_manifests(&self.root, &files, cancel)?);
        self.held_sum = files.iter().zip(&held).map(|(f, h)| held_bytes(f, h)).sum();
        self.files = files;
        self.held = held;
        self.drop_kept();
        self.units = units;
        self.unit_of = unit_of;
        self.reindex();
        crate::cold::check(&self.cancel)?;
        // At open, a store whose links came with a SCIP index (story #309)
        // keeps them: re-resolving every file would turn each Exact edge
        // into a resolver edge. Later reloads (a manifest or container
        // change) re-resolve everything.
        let scip = store
            .meta(crate::scip_import::meta::SCIP_BLAKE3)?
            .is_some_and(|v| !v.is_empty());
        // The session's own SCIP index (story #457) is planned now, at the
        // first load: every file is re-resolved with its Exact edges.
        let planned = match self.scip.as_mut() {
            Some(s) => s.plan_once(&self.pool, &self.root, &self.files, &self.held),
            None => false,
        };
        self.pending = if !self.opened && scip && !planned {
            BTreeSet::new()
        } else {
            self.files.iter().map(|f| f.id).collect()
        };
        self.opened = true;
        self.loaded = true;
        Ok(gone)
    }

    fn reindex(&mut self) {
        self.by_id = self
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.id, i))
            .collect();
    }

    /// Plan the link rows of one update (called by the update before its
    /// transaction, with the store as it was before the update). The inputs
    /// are patched here: if the transaction then fails, call
    /// [`LinkState::invalidate`].
    pub(crate) fn plan(&mut self, store: &Store, t: Touched<'_>) -> Result<LinkPlan> {
        let started = Instant::now();
        let mut stats = LinkUpdateStats {
            touched: (t.written.len() + t.removed.len()) as u64,
            ..LinkUpdateStats::default()
        };
        let structural = |id: NodeId, new: Option<&RepoPath>| -> bool {
            let old = self.by_id.get(&id).map(|&i| &self.files[i].path);
            let moved = old != new;
            let check =
                |p: &RepoPath| is_manifest(p) || (moved && p.file_name().is_some_and(roots_a_tree));
            old.is_some_and(check) || new.is_some_and(check)
        };
        let full = !self.loaded
            || t.containers_changed
            || t.written.len() + t.removed.len() > FULL_RELINK_FILES
            || t.written
                .iter()
                .any(|w| structural(w.row.id, Some(&w.row.path)))
            || t.removed.iter().any(|&r| structural(r, None))
            || t.written
                .iter()
                .any(|w| w.row.parent.is_some_and(|p| !self.unit_of.contains_key(&p)));
        if full {
            return self.plan_full(store, t, stats, started);
        }

        // Patch the inputs, collecting what other files may see change.
        let mut names: BTreeSet<String> = BTreeSet::new();
        let mut segs: HashSet<String> = HashSet::new();
        // Modules a `mod` line gained or lost declares (bug #496).
        let mut mods: HashSet<String> = HashSet::new();
        let mut into: BTreeSet<NodeId> = BTreeSet::new();
        let mut gone: BTreeSet<NodeId> = BTreeSet::new();
        let mut now_refs: HashMap<NodeId, FileRefs> = HashMap::new();
        let mut remove: HashSet<usize> = HashSet::new();
        let mut declaring: Vec<RepoPath> = Vec::new();
        let mut reorder = false;
        // A file moved: the rows are sorted again.
        let mut moved = false;
        for &r in t.removed {
            let Some(&i) = self.by_id.get(&r) else {
                continue;
            };
            let h = &self.held[i];
            names.extend(h.symbols.iter().map(|s| s.name.clone()));
            into.insert(r);
            into.extend(h.symbols.iter().map(|s| s.id));
            gone.insert(r);
            gone.extend(h.symbols.iter().map(|s| s.id));
            path_tokens(&self.files[i].path, &mut segs);
            declaring_candidates(&self.files[i].path, &mut declaring);
            self.held_sum -= held_bytes(&self.files[i], h);
            remove.insert(i);
            reorder = true;
        }
        let mut added: Vec<(FileRow, Arc<Held>)> = Vec::new();
        for w in &t.written {
            let id = w.row.id;
            let file = FileRow {
                id,
                path: w.row.path.clone(),
                lang: w.row.lang,
                flags: w.row.flags,
                unit: w
                    .row
                    .parent
                    .and_then(|p| self.unit_of.get(&p).copied().flatten()),
                hash: w.row.content_hash,
            };
            let mut rows: Vec<NodeRow> = match w.symbols {
                Some(s) => s.to_vec(),
                None if w.drop_symbols => Vec::new(),
                None => store.symbols_of(id)?,
            };
            let mut held = Held::default();
            match w.parse.filter(|_| has_refs(&file, &self.queries)) {
                Some(fp) => match symbols_from_parse(file.lang, fp, &mut rows) {
                    Some(symbols) => {
                        held.symbols = symbols;
                        held.refs = kept_for_prepare(fp.refs.clone(), file.lang);
                        held.resolve = true;
                        now_refs.insert(id, fp.refs.clone());
                    }
                    None => {
                        held.symbols = symbols_from_rows(file.lang, rows);
                        held.unmatched = true;
                    }
                },
                None => held.symbols = symbols_from_rows(file.lang, rows),
            }
            match self.by_id.get(&id).copied() {
                None => {
                    names.extend(held.symbols.iter().map(|s| s.name.clone()));
                    path_tokens(&file.path, &mut segs);
                    declaring_candidates(&file.path, &mut declaring);
                    self.held_sum += held_bytes(&file, &held);
                    added.push((file, Arc::new(held)));
                    reorder = true;
                }
                Some(i) => {
                    let (of, oh) = (&self.files[i], &self.held[i]);
                    if of.lang != file.lang || of.unit != file.unit {
                        self.kept = None;
                        self.dirty.clear();
                        self.reshape = None;
                    } else if of.path != file.path {
                        // A move is a removal and an addition (story #418).
                        if self.kept.is_some() {
                            let h = self.dirty.remove(&i).unwrap_or_else(|| Arc::clone(oh));
                            let rs = self.reshape.get_or_insert_default();
                            if !rs.added.contains(&id) {
                                rs.removed.push((of.clone(), h));
                                rs.added.insert(id);
                            }
                        }
                    } else if self.kept.is_some()
                        && (link_flags(of.flags) != link_flags(file.flags)
                            || !same_for_prepare(oh, &held))
                    {
                        // Patched in before the next resolve; the kept
                        // state holds the inputs of its last build or
                        // patch, so an earlier entry stays.
                        self.dirty.entry(i).or_insert_with(|| Arc::clone(oh));
                    }
                    if of.path != file.path {
                        moved = true;
                        path_tokens(&of.path, &mut segs);
                        path_tokens(&file.path, &mut segs);
                        declaring_candidates(&of.path, &mut declaring);
                        declaring_candidates(&file.path, &mut declaring);
                        names.extend(oh.symbols.iter().map(|s| s.name.clone()));
                        names.extend(held.symbols.iter().map(|s| s.name.clone()));
                        reorder = true;
                    }
                    let (a, b) = (sym_sig(&oh.symbols), sym_sig(&held.symbols));
                    if a != b {
                        let (sa, sb): (HashSet<_>, HashSet<_>) =
                            (a.iter().collect(), b.iter().collect());
                        for s in sa.symmetric_difference(&sb) {
                            names.insert(s.0.clone());
                        }
                        let keep: HashSet<NodeId> = held.symbols.iter().map(|s| s.id).collect();
                        for s in &oh.symbols {
                            if !keep.contains(&s.id) {
                                gone.insert(s.id);
                                into.insert(s.id);
                            }
                        }
                    }
                    let signature_moved = of.path != file.path
                        || of.lang != file.lang
                        || of.unit != file.unit
                        || link_flags(of.flags) != link_flags(file.flags)
                        || oh.resolve != held.resolve;
                    let (sig_a, sig_b) = (import_sig(&oh.refs), import_sig(&held.refs));
                    if sig_a.2 != sig_b.2 {
                        field_names(&oh.refs, &oh.symbols, &mut names);
                        field_names(&held.refs, &held.symbols, &mut names);
                    }
                    if sig_a != sig_b {
                        let (ia, ib) = (&oh.refs.imports, &held.refs.imports);
                        let diff = ia
                            .iter()
                            .filter(|x| !ib.contains(x))
                            .chain(ib.iter().filter(|x| !ia.contains(x)));
                        for imp in diff {
                            import_names(imp, &mut names);
                            // `mod a;` declares the module other files name
                            // in their paths.
                            if imp.form == ImportForm::ModDecl {
                                segs.extend(module_segments(&imp.module).map(str::to_owned));
                                mods.extend(module_segments(&imp.module).map(str::to_owned));
                            }
                        }
                        // An inline module or a `use` moved: what other
                        // files reach through the file's modules changed.
                        if sig_a.3 != sig_b.3 {
                            for imp in ia.iter().chain(ib) {
                                import_names(imp, &mut names);
                            }
                            for m in oh.refs.modules.iter().chain(&held.refs.modules) {
                                segs.insert(m.name.clone());
                            }
                        }
                        into.insert(id);
                        into.extend(oh.symbols.iter().map(|s| s.id));
                    } else if signature_moved {
                        into.insert(id);
                        into.extend(oh.symbols.iter().map(|s| s.id));
                    }
                    self.held_sum -= held_bytes(&self.files[i], &self.held[i]);
                    self.held_sum += held_bytes(&file, &held);
                    self.files[i] = file;
                    self.held[i] = Arc::new(held);
                }
            }
        }
        if reorder {
            // The kept state stays (story #418): the files it had that are
            // gone, and those it lacks, are patched in before the next
            // resolve ([`LinkState::ensure_kept`]).
            let mut dirty: Vec<(NodeId, Arc<Held>)> = Vec::new();
            if self.kept.is_some() {
                let rs = self.reshape.get_or_insert_default();
                for &i in &remove {
                    let id = self.files[i].id;
                    let h = self
                        .dirty
                        .remove(&i)
                        .unwrap_or_else(|| Arc::clone(&self.held[i]));
                    if !rs.added.remove(&id) {
                        rs.removed.push((self.files[i].clone(), h));
                    }
                }
                rs.added.extend(added.iter().map(|(f, _)| f.id));
                dirty = std::mem::take(&mut self.dirty)
                    .into_iter()
                    .map(|(i, h)| (self.files[i].id, h))
                    .collect();
            }
            // The rows stay sorted unless a file moved: a few rows taken
            // out and put in where they belong, else the list rebuilt.
            added.sort_by(|a, b| a.0.path.cmp(&b.0.path));
            let mut first = 0;
            if !moved && remove.len() + added.len() <= 64 {
                first = self.files.len();
                let mut rm: Vec<usize> = remove.iter().copied().collect();
                rm.sort_unstable();
                for &i in rm.iter().rev() {
                    self.files.remove(i);
                    self.held.remove(i);
                    first = first.min(i);
                }
                for (f, h) in added {
                    let at = self.files.partition_point(|x| x.path < f.path);
                    self.files.insert(at, f);
                    self.held.insert(at, h);
                    first = first.min(at);
                }
            } else {
                let mut rows: Vec<(FileRow, Arc<Held>)> = std::mem::take(&mut self.files)
                    .into_iter()
                    .zip(std::mem::take(&mut self.held))
                    .enumerate()
                    .filter(|(i, _)| !remove.contains(i))
                    .map(|(_, x)| x)
                    .collect();
                rows.extend(added);
                rows.sort_by(|a, b| a.0.path.cmp(&b.0.path));
                (self.files, self.held) = rows.into_iter().unzip();
            }
            // Indexes from `first` on moved; the map keeps its table.
            for &r in t.removed {
                self.by_id.remove(&r);
            }
            for (i, f) in self.files.iter().enumerate().skip(first) {
                self.by_id.insert(f.id, i);
            }
            debug_assert_eq!(self.by_id.len(), self.files.len());
            // Past what a patch takes, drop the state now rather than hold
            // the removed files' inputs until the next resolve.
            let reshaped = self
                .reshape
                .as_ref()
                .map_or(0, |r| r.removed.len() + r.added.len());
            if self.kept.is_some() && dirty.len() + reshaped > PATCH_FILES {
                self.drop_kept();
                dirty.clear();
            }
            self.dirty = dirty
                .into_iter()
                .map(|(id, h)| (self.by_id[&id], h))
                .collect();
        }
        for &r in t.removed {
            self.pending.remove(&r);
        }

        // A `mod` line gained or lost can move a module's files to another
        // crate of the package, which changes which files see their
        // definitions by name (bug #496): those names count as gained and
        // lost. Files named after the module, or under its folder.
        if !mods.is_empty() {
            for (f, h) in self.files.iter().zip(&self.held) {
                if f.lang != Lang::Rust {
                    continue;
                }
                let p = String::from_utf8_lossy(f.path.as_bytes());
                let p = p.strip_suffix(".rs").unwrap_or(&p);
                if p.split('/').any(|seg| mods.contains(seg)) {
                    names.extend(h.symbols.iter().map(|s| s.name.clone()));
                }
            }
        }

        // Referrers.
        let touched: HashSet<NodeId> = t
            .written
            .iter()
            .map(|w| w.row.id)
            .chain(t.removed.iter().copied())
            .collect();
        let mut by_edge: BTreeSet<NodeId> = BTreeSet::new();
        let mut referrers: BTreeSet<NodeId> = BTreeSet::new();
        for n in &names {
            referrers.extend(store.files_referring(name_key(n))?);
        }
        for &x in &into {
            owners_of_edges_into(store, x, &mut by_edge)?;
        }
        let mut into_gone: BTreeSet<NodeId> = BTreeSet::new();
        for &x in &gone {
            owners_of_edges_into(store, x, &mut into_gone)?;
        }
        referrers.extend(by_edge.iter().copied());
        referrers.extend(into_gone.iter().copied());
        if !segs.is_empty() {
            // A handful of segments, compared one by one; a file whose
            // import filter has none of them is passed over unread.
            let segs: Vec<&str> = segs.iter().map(String::as_str).collect();
            let bits: Vec<[u8; 2]> = segs.iter().map(|s| word_bits(s)).collect();
            let has = |s: &str| segs.contains(&s);
            let (files, held) = (&self.files, &self.held);
            let hits: Vec<NodeId> = self.pool.install(|| {
                files
                    .par_iter()
                    .zip(held.par_iter())
                    .with_min_len(1024)
                    .filter(|(_, h)| {
                        let words = import_words(h);
                        bits.iter().any(|b| has_word(words, b))
                            && h.refs.imports.iter().any(|i| {
                                module_segments(&i.module).any(has)
                                    || i.names.iter().any(|n| {
                                        has(&n.name) || n.alias.as_deref().is_some_and(has)
                                    })
                            })
                    })
                    .map(|(f, _)| f.id)
                    .collect()
            });
            referrers.extend(hits);
        }
        declaring.sort();
        declaring.dedup();
        for p in &declaring {
            if let Ok(i) = self.files.binary_search_by(|f| f.path.cmp(p)) {
                referrers.insert(self.files[i].id);
            }
        }
        referrers.retain(|f| !touched.contains(f) && self.by_id.contains_key(f));
        stats.names = names.len() as u64;
        stats.referrers = referrers.len() as u64;

        let mut now: BTreeSet<NodeId> = t
            .written
            .iter()
            .map(|w| w.row.id)
            .filter(|id| self.by_id.contains_key(id))
            .collect();
        let mut kill: Vec<NodeId> = Vec::new();
        if referrers.len() <= REFERRERS_NOW {
            now.extend(referrers.iter().copied());
        } else {
            stats.deferred = referrers.len() as u64;
            kill = into_gone
                .iter()
                .copied()
                .filter(|f| !touched.contains(f) && self.by_id.contains_key(f))
                .collect();
            self.pending.extend(referrers.iter().copied());
        }
        for f in &now {
            self.pending.remove(f);
        }
        if let Some(scip) = self.scip.as_mut() {
            let touched: Vec<NodeId> = touched.iter().copied().collect();
            scip.touched(&touched, &gone);
        }
        stats.plan_ms = ms(started);

        let (mut rows, cache) = self.resolve(store, &now, &now_refs, &mut stats)?;
        for f in kill {
            if let Some(r) = kill_rows(store, f, &gone, &mut stats)? {
                rows.push(r);
            }
        }
        let mut drop: Vec<NodeId> = t.removed.to_vec();
        drop.sort_unstable();
        stats.ms = ms(started);
        Ok(LinkPlan {
            version: crate::measure::links_version(store)?,
            rows,
            drop,
            cache,
            stats,
        })
    }

    /// The update's part of a full relink: rows of files that are gone, and
    /// edges into nodes that are gone, go now; the background pass does the
    /// rest.
    fn plan_full(
        &mut self,
        store: &Store,
        t: Touched<'_>,
        mut stats: LinkUpdateStats,
        started: Instant,
    ) -> Result<LinkPlan> {
        stats.full = true;
        let mut gone: BTreeSet<NodeId> = BTreeSet::new();
        for &r in t.removed {
            gone.insert(r);
            gone.extend(store.symbols_of(r)?.into_iter().map(|s| s.id));
        }
        // A written file that loses symbols can own edges out of them
        // (bug #393): its rows are rewritten too.
        let mut owners: BTreeSet<NodeId> = BTreeSet::new();
        for w in &t.written {
            if w.symbols.is_none() && !w.drop_symbols {
                continue;
            }
            let keep: HashSet<NodeId> = w.symbols.unwrap_or(&[]).iter().map(|s| s.id).collect();
            let before = gone.len();
            gone.extend(
                store
                    .symbols_of(w.row.id)?
                    .into_iter()
                    .map(|s| s.id)
                    .filter(|id| !keep.contains(id)),
            );
            if gone.len() > before {
                owners.insert(w.row.id);
            }
        }
        for &x in &gone {
            owners_of_edges_into(store, x, &mut owners)?;
        }
        let removed: HashSet<NodeId> = t.removed.iter().copied().collect();
        let mut rows = Vec::new();
        for f in owners.into_iter().filter(|f| !removed.contains(f)) {
            if let Some(r) = kill_rows(store, f, &gone, &mut stats)? {
                rows.push(r);
            }
        }
        self.invalidate();
        if self.opened
            && let Some(scip) = self.scip.as_mut()
        {
            scip.drop_all(store)?;
        }
        let mut drop: Vec<NodeId> = t.removed.to_vec();
        drop.sort_unstable();
        stats.plan_ms = ms(started);
        stats.ms = stats.plan_ms;
        Ok(LinkPlan {
            version: crate::measure::links_version(store)?,
            rows,
            drop,
            cache: None,
            stats,
        })
    }

    /// Re-resolve `files` against the inputs as they are now, and return
    /// the rows that differ from the store's. `given` holds the full
    /// references of files the update parsed; the others are read from the
    /// parse cache by their stored hash (parsed again on a miss).
    fn resolve(
        &mut self,
        store: &Store,
        files: &BTreeSet<NodeId>,
        given: &HashMap<NodeId, FileRefs>,
        stats: &mut LinkUpdateStats,
    ) -> Result<(Vec<FileRows>, Option<Cached>)> {
        stats.resolved = files.iter().copied().collect();
        if files.is_empty() {
            return Ok((Vec::new(), None));
        }
        let mut out = None;
        self.ensure_kept(stats)?;
        self.with_resolvers(stats, |r, stats| {
            out = Some(r.rows(store, files, given, stats)?);
            Ok(false)
        })?;
        Ok(out.unwrap_or_default())
    }

    /// The language resolvers of the run.
    fn registry(&self) -> Registry {
        let mut registry = Registry::baseline();
        for r in (self.resolvers)(Arc::clone(&self.manifests)) {
            registry.register(r);
        }
        registry
    }

    /// Bring the symbol table and the resolvers' states up to the inputs as
    /// they are now: build them when there are none (or too many files
    /// changed for a patch), patch in the files changed since (story #416),
    /// or keep them.
    fn ensure_kept(&mut self, stats: &mut LinkUpdateStats) -> Result<()> {
        let r = self.ensure_kept_inner(stats);
        // A patch that failed part-way leaves no state to trust.
        if r.is_err() {
            self.drop_kept();
        }
        r
    }

    fn ensure_kept_inner(&mut self, stats: &mut LinkUpdateStats) -> Result<()> {
        crate::cold::check(&self.cancel)?;
        let reshaped = self
            .reshape
            .as_ref()
            .map_or(0, |r| r.removed.len() + r.added.len());
        if self.kept.is_some() && self.dirty.len() + reshaped > PATCH_FILES {
            self.drop_kept();
        }
        let t = Instant::now();
        let registry = self.registry();
        match &mut self.kept {
            None => {
                let repo = repo_of(&self.files, &self.held, &self.units)?;
                let build = || Kept::build(&repo, &registry, &self.cancel);
                let kept = self.pool.install(build)?;
                crate::cold::check(&self.cancel)?;
                self.kept_sum = kept.table_bytes();
                self.kept = Some(kept);
                stats.rebuilt = true;
            }
            Some(kept) if self.reshape.is_some() => {
                // The file list changed (story #418): the old view is the
                // files there now that the state has, with the inputs it
                // holds, and the rows of those gone.
                let rs = self.reshape.take().expect("checked");
                let mut is_added = vec![false; self.files.len()];
                for id in &rs.added {
                    if let Some(&i) = self.by_id.get(id) {
                        is_added[i] = true;
                    }
                }
                // Both sorted by path: merged, not sorted again; each old
                // row's new index noted on the way.
                let mut gone_rows: Vec<(&FileRow, &Held)> =
                    rs.removed.iter().map(|(f, h)| (f, &**h)).collect();
                gone_rows.sort_by(|a, b| a.0.path.cmp(&b.0.path));
                let mut g = gone_rows.into_iter().peekable();
                let n_old = (self.files.len() + rs.removed.len()).saturating_sub(rs.added.len());
                let mut old_files: Vec<&FileRow> = Vec::with_capacity(n_old);
                let mut old_held: Vec<&Held> = Vec::with_capacity(n_old);
                let mut old_to_new: Vec<Option<FileIdx>> = Vec::with_capacity(n_old);
                for (i, (f, h)) in self.files.iter().zip(&self.held).enumerate() {
                    if is_added[i] {
                        continue;
                    }
                    while g.peek().is_some_and(|x| x.0.path < f.path) {
                        let (gf, gh) = g.next().expect("peeked");
                        old_files.push(gf);
                        old_held.push(gh);
                        old_to_new.push(None);
                    }
                    old_files.push(f);
                    old_held.push(self.dirty.get(&i).map_or(&**h, |d| &**d));
                    old_to_new.push(Some(i as FileIdx));
                }
                for (gf, gh) in g {
                    old_files.push(gf);
                    old_held.push(gh);
                    old_to_new.push(None);
                }
                let old = repo_of_refs(&old_files, &old_held, &self.units)?;
                let new = repo_of(&self.files, &self.held, &self.units)?;
                let map = FileMap::new(old_to_new, self.files.len())?;
                let changed: Vec<FileIdx> = self
                    .dirty
                    .keys()
                    .filter(|&&i| !is_added[i])
                    .map(|&i| i as FileIdx)
                    .collect();
                let up = self
                    .pool
                    .install(|| kept.patch_files(&registry, &old, &new, &map, &changed));
                self.kept_sum = kept.table_bytes();
                stats.patched = (changed.len() + rs.added.len() + rs.removed.len()) as u64;
                stats.states_rebuilt = up.rebuilt;
                stats.states_updated_langs = up.updated_langs;
                stats.states_rebuilt_langs = up.rebuilt_langs;
                self.dirty.clear();
            }
            Some(kept) if !self.dirty.is_empty() => {
                let changed: Vec<FileIdx> = self.dirty.keys().map(|&i| i as FileIdx).collect();
                let mut old_held: Vec<&Held> = self.held.iter().map(|h| &**h).collect();
                for (&i, h) in &self.dirty {
                    old_held[i] = h;
                }
                let old = repo_of(&self.files, &old_held, &self.units)?;
                let new = repo_of(&self.files, &self.held, &self.units)?;
                let up = self
                    .pool
                    .install(|| kept.patch(&registry, &old, &new, &changed));
                self.kept_sum = kept.table_bytes();
                stats.patched = changed.len() as u64;
                stats.states_rebuilt = up.rebuilt;
                stats.states_updated_langs = up.updated_langs;
                stats.states_rebuilt_langs = up.rebuilt_langs;
                self.dirty.clear();
            }
            Some(_) => return Ok(()),
        }
        stats.prepare_ms += ms(t);
        Ok(())
    }

    /// Call `f` with the kept resolvers ([`LinkState::ensure_kept`] first)
    /// until it returns false. With the check on and a state that was not
    /// built in this update, a fresh state is built to compare with: the
    /// kept one must equal it, and so must every resolve on it.
    fn with_resolvers(
        &self,
        stats: &mut LinkUpdateStats,
        mut f: impl FnMut(&Resolving<'_>, &mut LinkUpdateStats) -> Result<bool>,
    ) -> Result<()> {
        let kept = self
            .kept
            .as_ref()
            .ok_or_else(|| AtlasError::Invalid("link state not built".into()))?;
        debug_assert!(self.dirty.is_empty() && self.reshape.is_none());
        let registry = self.registry();
        let repo = repo_of(&self.files, &self.held, &self.units)?;
        let fresh = if self.check && !stats.rebuilt {
            let build = || Kept::build(&repo, &registry, &self.cancel);
            let fresh = self.pool.install(build)?;
            if !kept.same(&fresh) {
                return Err(AtlasError::Invalid(
                    "link state check: the kept resolver state differs from a fresh build".into(),
                ));
            }
            Some(fresh)
        } else {
            None
        };
        stats.state_bytes = self.held_bytes();
        let r = Resolving {
            state: self,
            repo: &repo,
            kept: kept.view(&registry, &repo),
            fresh: fresh.as_ref().map(|k| k.view(&registry, &repo)),
        };
        while f(&r, stats)? {}
        Ok(())
    }

    /// One step of the background pass: read the inputs if needed, then
    /// re-resolve queued files in chunks of [`STEP_FILES`], each written in
    /// its own transaction, until `max_files` are done, the queue is empty,
    /// or `stop` says an update is waiting. `None` when there was nothing
    /// to do.
    pub(crate) fn step(
        &mut self,
        store: &mut Store,
        max_files: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<LinkOutcome>> {
        let r = self.step_inner(store, max_files, stop);
        if r.is_err() {
            self.invalidate();
        }
        r
    }

    fn step_inner(
        &mut self,
        store: &mut Store,
        max_files: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<LinkOutcome>> {
        let started = Instant::now();
        let mut stats = LinkUpdateStats {
            background: true,
            ..LinkUpdateStats::default()
        };
        let mut drop = Vec::new();
        if !self.loaded {
            let t = Instant::now();
            drop = self.load(store, &mut stats)?;
            stats.reloaded = true;
            stats.plan_ms = ms(t);
        }
        if self.pending.is_empty() && drop.is_empty() {
            if !self.scip_due() {
                return Ok(None);
            }
            // Only the SCIP import's record was left: written, and told.
            if let Some(scip) = self.scip.as_mut() {
                scip.pass_done(store)?;
            }
            stats.ms = ms(started);
            return Ok(Some(LinkOutcome {
                written: Vec::new(),
                stats,
                pending: self.pending_work() > 0,
            }));
        }
        if !drop.is_empty() {
            let mut plan = LinkPlan {
                version: crate::measure::links_version(store)?,
                rows: Vec::new(),
                drop: std::mem::take(&mut drop),
                cache: None,
                stats: LinkUpdateStats::default(),
            };
            store.write(|tx| plan.write(tx))?;
            drop = plan.drop;
        }
        crate::cold::check(&self.cancel)?;
        let mut pending = std::mem::take(&mut self.pending);
        let mut written: Vec<NodeId> = drop;
        let mut resolved: Vec<NodeId> = Vec::new();
        let mut write_ms = 0.0;
        if let Err(e) = self.ensure_kept(&mut stats) {
            self.pending.append(&mut pending);
            return Err(e);
        }
        let result = self.with_resolvers(&mut stats, |r, stats| {
            crate::cold::check(&r.state.cancel)?;
            let mut chunk = BTreeSet::new();
            while chunk.len() < STEP_FILES {
                match pending.pop_first() {
                    Some(f) => {
                        chunk.insert(f);
                    }
                    None => break,
                }
            }
            if chunk.is_empty() {
                return Ok(false);
            }
            let (rows, cache) = r.rows(store, &chunk, &HashMap::new(), stats)?;
            let mut plan = LinkPlan {
                version: crate::measure::links_version(store)?,
                rows,
                drop: Vec::new(),
                cache,
                stats: LinkUpdateStats::default(),
            };
            store.write(|tx| plan.write(tx))?;
            write_ms += plan.stats.write_ms;
            written.extend(plan.rows.iter().map(|x| x.file));
            resolved.extend(chunk);
            Ok(!pending.is_empty() && resolved.len() < max_files && !stop())
        });
        self.pending.append(&mut pending);
        result?;
        if self.pending.is_empty()
            && let Some(scip) = self.scip.as_mut()
        {
            scip.pass_done(store)?;
        }
        resolved.sort_unstable();
        written.sort_unstable();
        written.dedup();
        stats.resolved = resolved;
        stats.write_ms = write_ms;
        stats.ms = ms(started);
        stats.pending = self.pending_work() as u64;
        stats.files_written = written.len() as u64;
        Ok(Some(LinkOutcome {
            written,
            stats,
            pending: self.pending_work() > 0,
        }))
    }

    /// Files waiting for the background pass, plus one while the inputs
    /// are still to be read.
    pub(crate) fn pending_work(&self) -> usize {
        self.pending.len() + usize::from(!self.loaded) + usize::from(self.scip_due())
    }
}

/// The resolvers for the inputs as they are now.
struct Resolving<'s> {
    state: &'s LinkState,
    repo: &'s Repo<'s>,
    kept: (&'s SymbolTable, PreparedSet<'s>),
    /// A state built afresh, to compare with (`ATLAS_LINK_CHECK`).
    fresh: Option<(&'s SymbolTable, PreparedSet<'s>)>,
}

/// One file's resolved rows.
type Resolved = (Vec<EdgeRow>, Vec<SiteRow>);

impl Resolving<'_> {
    /// Resolve file `idx` with its own inputs on `state`.
    fn resolve_on(
        &self,
        state: &(&SymbolTable, PreparedSet<'_>),
        f: &FileRow,
        h: &Held,
        idx: usize,
        refs: &FileRefs,
    ) -> Resolved {
        let input = FileInput {
            file: f.id,
            path: &f.path,
            lang: f.lang,
            unit: f.unit,
            flags: f.flags,
            symbols: &h.symbols,
            refs,
        };
        let mut fe = resolve_file_as(self.repo, state.0, &state.1, idx as u32, &input);
        if let Some(exact) = self.state.scip.as_ref().and_then(|s| s.edges(f.id)) {
            fe = merge_file_edges(fe, exact.clone());
        }
        let (edges, sites, _) = rows_of(fe);
        (edges, sites)
    }

    /// Re-resolve `files` and return the rows that differ from the store's
    /// (see [`LinkState::resolve`]).
    fn rows(
        &self,
        store: &Store,
        files: &BTreeSet<NodeId>,
        given: &HashMap<NodeId, FileRefs>,
        stats: &mut LinkUpdateStats,
    ) -> Result<(Vec<FileRows>, Option<Cached>)> {
        let st = self.state;
        let t = Instant::now();
        let cache = st.parse_cache.then(|| StoreCache::live(store, &st.cancel));
        let reader = Reader {
            root: &st.root,
            queries: &st.queries,
            cache: cache.as_ref(),
        };
        let todo: Vec<usize> = files
            .iter()
            .filter_map(|f| st.by_id.get(f).copied())
            .collect();
        type Out = (Vec<EdgeRow>, Vec<SiteRow>, Vec<i64>, Option<bool>, bool);
        let part: Vec<Option<Out>> = st.pool.install(|| {
            todo.par_iter()
                .take_any_while(|_| !st.cancel.load(Ordering::Relaxed))
                .map_init(
                    || st.new_ctx(),
                    |ctx, &idx| {
                        let (f, h) = (&st.files[idx], &st.held[idx]);
                        if !h.resolve {
                            return Some((Vec::new(), Vec::new(), Vec::new(), None, true));
                        }
                        let loaded;
                        let (refs, hit): (&FileRefs, Option<bool>) = match given.get(&f.id) {
                            Some(r) => (r, None),
                            // References that no longer match the held
                            // inputs (the file changed on disk and its own
                            // update has not run yet): keep the stored rows;
                            // that update re-resolves the file.
                            None => match reader.load(ctx, f) {
                                Some((fp, hit)) => {
                                    if fp.symbols.len() != h.symbols.len()
                                        || fp.refs.imports != h.refs.imports
                                    {
                                        return None;
                                    }
                                    loaded = fp.refs;
                                    (&loaded, Some(hit))
                                }
                                None => return None,
                            },
                        };
                        let names = ref_names(refs);
                        let (edges, sites) = self.resolve_on(&self.kept, f, h, idx, refs);
                        let same = self.fresh.as_ref().is_none_or(|fresh| {
                            let (e, s) = self.resolve_on(fresh, f, h, idx, refs);
                            e == edges && s == sites
                        });
                        Some((edges, sites, names, hit, same))
                    },
                )
                .collect()
        });
        crate::cold::check(&st.cancel)?;
        let mut out = Vec::new();
        for (&idx, row) in todo.iter().zip(part) {
            let Some((edges, sites, names, hit, same)) = row else {
                stats.skipped += 1;
                continue;
            };
            if self.fresh.is_some() {
                stats.checked += 1;
            }
            if !same {
                return Err(AtlasError::Invalid(format!(
                    "link state check: {} resolves differently on the kept resolver state",
                    st.files[idx].path.display()
                )));
            }
            match hit {
                Some(true) => stats.cache_hits += 1,
                Some(false) => stats.cache_misses += 1,
                None => {}
            }
            let id = st.files[idx].id;
            let (old_edges, old_sites, old_names) = stored_rows(store, id)?;
            let same_edges =
                old_edges == edges && old_sites == sites && !has_dangling_rows(store, id)?;
            let same_names = old_names == names;
            if same_edges && same_names {
                continue;
            }
            out.push(FileRows {
                file: id,
                edges: (!same_edges).then_some((edges, sites)),
                names: (!same_names).then(|| {
                    (
                        old_names.iter().map(|&n| n as u64).collect(),
                        names.iter().map(|&n| n as u64).collect(),
                    )
                }),
            });
        }
        stats.resolve_ms += ms(t);
        Ok((out, cache.as_ref().map(StoreCache::drain)))
    }
}

/// The rows of `file` without its edges (and sites) into or out of `gone`;
/// `None` when it has none. A file the update changed can own edges out of
/// its own lost symbols, which the update deletes before these rows are
/// written (bug #393).
fn kill_rows(
    store: &Store,
    file: NodeId,
    gone: &BTreeSet<NodeId>,
    stats: &mut LinkUpdateStats,
) -> Result<Option<FileRows>> {
    let (edges, sites, _) = stored_rows(store, file)?;
    let n = edges.len();
    let edges: Vec<EdgeRow> = edges
        .into_iter()
        .filter(|e| !gone.contains(&e.src) && !gone.contains(&e.dst))
        .collect();
    if edges.len() == n && !has_dangling_rows(store, file)? {
        return Ok(None);
    }
    stats.killed += (n - edges.len()) as u64;
    let sites = sites
        .into_iter()
        .filter(|s| !gone.contains(&s.src) && !gone.contains(&s.dst))
        .collect();
    Ok(Some(FileRows {
        file,
        edges: Some((edges, sites)),
        names: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::{ImportedName, Reference, SymbolKind};

    fn rp(s: &str) -> RepoPath {
        RepoPath::from_bytes(s.as_bytes().to_vec()).unwrap()
    }

    fn sym(id: u64, name: &str, line: u32, parent: Option<u32>) -> SymbolIn {
        SymbolIn {
            id: NodeId(id),
            name: name.rsplit("::").next().unwrap().into(),
            qualified: name.into(),
            kind: SymbolKind::Function,
            parent,
            exported: true,
            start_line: line,
            end_line: line + 3,
        }
    }

    #[test]
    fn a_body_edit_keeps_the_symbol_signature() {
        let old = vec![sym(1, "S", 1, None), sym(2, "S::m", 2, Some(0))];
        let moved = vec![sym(1, "S", 10, None), sym(2, "S::m", 14, Some(0))];
        assert_eq!(sym_sig(&old), sym_sig(&moved));
        // A rename, a new id and a new parent each differ.
        let renamed = vec![sym(1, "S", 1, None), sym(2, "S::n", 2, Some(0))];
        assert_ne!(sym_sig(&old), sym_sig(&renamed));
        let new_id = vec![sym(1, "S", 1, None), sym(3, "S::m", 2, Some(0))];
        assert_ne!(sym_sig(&old), sym_sig(&new_id));
        let top = vec![sym(1, "S", 1, None), sym(2, "S::m", 2, None)];
        assert_ne!(sym_sig(&old), sym_sig(&top));
    }

    fn import(module: &str, names: &[&str], line: u32) -> Import {
        Import {
            module: module.into(),
            form: ImportForm::Named,
            level: 0,
            names: names
                .iter()
                .map(|n| ImportedName {
                    name: (*n).into(),
                    alias: None,
                })
                .collect(),
            scope: None,
            line,
        }
    }

    #[test]
    fn imports_and_bases_compare_without_lines() {
        let r = |kind, name: &str, line| Reference {
            kind,
            name: name.into(),
            qualifier: String::new(),
            scope: None,
            line,
            col: 4,
        };
        let a = FileRefs {
            imports: vec![import("crate::util", &["helper"], 1)],
            refs: vec![r(RefKind::Inherit, "Base", 3), r(RefKind::Call, "f", 5)],
            ..FileRefs::default()
        };
        let b = FileRefs {
            imports: vec![import("crate::util", &["helper"], 2)],
            refs: vec![r(RefKind::Inherit, "Base", 9), r(RefKind::Call, "g", 1)],
            ..FileRefs::default()
        };
        assert_eq!(import_sig(&a), import_sig(&b));
        let c = FileRefs {
            imports: vec![import("crate::util", &["other"], 1)],
            ..FileRefs::default()
        };
        assert_ne!(import_sig(&a), import_sig(&c));
        // Bug #395: the same import moved into an inline module, or the
        // module renamed, changes the signature; lines alone do not.
        let span = |name: &str, line, end_line| atlas_core::ModuleSpan {
            name: name.into(),
            line,
            end_line,
        };
        let inside = FileRefs {
            modules: vec![span("sync", 1, 3)],
            ..a.clone()
        };
        let shifted = FileRefs {
            imports: vec![import("crate::util", &["helper"], 5)],
            modules: vec![span("sync", 4, 6)],
            ..a.clone()
        };
        let renamed = FileRefs {
            modules: vec![span("other", 1, 3)],
            ..a.clone()
        };
        assert_ne!(import_sig(&a), import_sig(&inside));
        assert_eq!(import_sig(&inside), import_sig(&shifted));
        assert_ne!(import_sig(&inside), import_sig(&renamed));
        let mut names = BTreeSet::new();
        import_names(&c.imports[0], &mut names);
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            vec!["other".to_string(), "util".to_string()]
        );
    }

    #[test]
    fn path_tokens_are_folders_and_the_stem() {
        let mut t = HashSet::new();
        path_tokens(&rp("pkg/sub/mod_a.py"), &mut t);
        path_tokens(&rp(".hidden"), &mut t);
        let mut v: Vec<String> = t.into_iter().collect();
        v.sort();
        assert_eq!(v, [".hidden", "mod_a", "pkg", "sub"]);
        let segs: Vec<&str> = module_segments("crate::a::b").collect();
        assert_eq!(segs, ["crate", "a", "b"]);
        let segs: Vec<&str> = module_segments("../x/y-z").collect();
        assert_eq!(segs, ["x", "y-z"]);
    }

    #[test]
    fn declaring_candidates_walk_up_the_folders() {
        let mut v = Vec::new();
        declaring_candidates(&rp("src/a/b.rs"), &mut v);
        let v: Vec<String> = v.iter().map(|p| p.display().to_string()).collect();
        for want in [
            "src/a/mod.rs",
            "src/a/lib.rs",
            "src/a.rs",
            "src/lib.rs",
            "src/main.rs",
            "src/__init__.py",
            "src.rs",
            "lib.rs",
        ] {
            assert!(v.iter().any(|p| p == want), "{want} in {v:?}");
        }
        assert!(!v.iter().any(|p| p == "src/a/b.rs"));
    }

    #[test]
    fn manifests_and_tree_roots_are_recognised() {
        for p in [
            "Cargo.toml",
            "web/package.json",
            "x/tsconfig.base.json",
            "a/pyproject.toml",
        ] {
            assert!(is_manifest(&rp(p)), "{p}");
        }
        assert!(!is_manifest(&rp("src/lib.rs")));
        assert!(roots_a_tree(b"__init__.py") && roots_a_tree(b"mod.rs"));
        assert!(!roots_a_tree(b"util.rs"));
    }
}
