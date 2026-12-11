//! The parallel parse driver (SDD 18.2 stage 3, 18.6).

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use atlas_walk::{FileEntry, Lang};
use rayon::prelude::*;

use crate::{Queries, ThreadCtx, parse_file};

/// Counts for one language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LangStats {
    pub files_parsed: u64,
    pub bytes: u64,
    pub symbols: u64,
    pub files_with_errors: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParseStats {
    pub files_parsed: u64,
    /// Entries not parsed: no grammar in M0, over the size limit, or a symlink.
    pub files_skipped: u64,
    /// Files that could not be read (counted, never fatal).
    pub read_errors: u64,
    /// Files abandoned at the per-file time limit.
    pub timeouts: u64,
    /// Files with a grammar that produced no tree for another reason.
    pub parse_failures: u64,
    /// Bytes of the files parsed.
    pub bytes: u64,
    pub symbols: u64,
    pub files_with_errors: u64,
    /// Wall-clock time of the parse phase.
    pub parse_ms: f64,
    pub threads: usize,
    /// Keyed by the language's `Debug` name, only for languages seen.
    pub per_lang: BTreeMap<String, LangStats>,
}

/// SDD 18.6: index pool is the core count minus one, at least one.
pub fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .saturating_sub(1)
        .max(1)
}

/// Largest accepted worker count. Each worker owns a parser and a query
/// cursor, and rayon one stack per thread, so an absurd count only exhausts
/// memory (issue #30).
pub const MAX_THREADS: usize = 256;

/// Turn a requested worker count into the one used: 0 means
/// [`default_threads`]; more than [`MAX_THREADS`] is an error, never clamped
/// silently.
pub fn resolve_threads(requested: usize) -> Result<usize, String> {
    match requested {
        0 => Ok(default_threads().min(MAX_THREADS)),
        n if n > MAX_THREADS => Err(format!(
            "thread count {n} is above the maximum of {MAX_THREADS}; 0 means the default ({})",
            default_threads().min(MAX_THREADS)
        )),
        n => Ok(n),
    }
}

#[derive(Default)]
struct Partial {
    parsed: u64,
    skipped: u64,
    read_errors: u64,
    timeouts: u64,
    failures: u64,
    bytes: u64,
    symbols: u64,
    with_errors: u64,
    per_lang: [LangStats; Lang::ALL.len()],
}

impl Partial {
    fn merge(mut self, o: Partial) -> Partial {
        self.parsed += o.parsed;
        self.skipped += o.skipped;
        self.read_errors += o.read_errors;
        self.timeouts += o.timeouts;
        self.failures += o.failures;
        self.bytes += o.bytes;
        self.symbols += o.symbols;
        self.with_errors += o.with_errors;
        for (a, b) in self.per_lang.iter_mut().zip(o.per_lang) {
            a.files_parsed += b.files_parsed;
            a.bytes += b.bytes;
            a.symbols += b.symbols;
            a.files_with_errors += b.files_with_errors;
        }
        self
    }
}

/// Stack per worker. tree-sitter recurses natively on nested input; the
/// nesting cap ([`crate::MAX_NESTING`]) is the guard, this is extra margin.
const WORKER_STACK: usize = 8 << 20;

/// Files per work unit (and per `ThreadCtx`).
const CHUNK: usize = 64;

fn one_file(ctx: &mut ThreadCtx<'_>, queries: &Queries, root: &Path, f: &FileEntry) -> Partial {
    let mut p = Partial::default();
    if !f.parse || f.is_symlink || !queries.languages().any(|l| l == f.lang) {
        p.skipped = 1;
        return p;
    }
    let Ok(bytes) = std::fs::read(root.join(&f.rel_path)) else {
        p.read_errors = 1;
        return p;
    };
    let out = parse_file(ctx, f.lang, &bytes);
    if out.timed_out {
        p.timeouts = 1;
        return p;
    }
    if !out.parsed {
        p.failures = 1;
        return p;
    }
    let l = &mut p.per_lang[lang_index(f.lang)];
    l.files_parsed = 1;
    l.bytes = out.bytes;
    l.symbols = u64::from(out.symbols);
    l.files_with_errors = u64::from(out.error_nodes);
    p.parsed = 1;
    p.bytes = out.bytes;
    p.symbols = u64::from(out.symbols);
    p.with_errors = u64::from(out.error_nodes);
    p
}

fn lang_index(lang: Lang) -> usize {
    Lang::ALL.iter().position(|l| *l == lang).unwrap_or(0)
}

/// Parse every eligible file under `root` on a pool of `threads` workers
/// (0 means [`default_threads`]). Each file is read, parsed, queried and
/// counted. Nothing from the files is kept.
pub fn parse_all(
    files: &[FileEntry],
    root: &Path,
    threads: usize,
    queries: &Queries,
) -> Result<ParseStats, String> {
    let threads = resolve_threads(threads)?;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .stack_size(WORKER_STACK)
        .build()
        .map_err(|e| format!("thread pool: {e}"))?;

    let started = Instant::now();
    let total = pool.install(|| {
        // One context per chunk of files: a `map_init` would build one per
        // rayon split, which is not one per thread either.
        files
            .par_chunks(CHUNK)
            .map(|chunk| {
                let mut ctx = ThreadCtx::new(queries);
                chunk
                    .iter()
                    .map(|f| one_file(&mut ctx, queries, root, f))
                    .fold(Partial::default(), Partial::merge)
            })
            .reduce(Partial::default, Partial::merge)
    });

    let mut per_lang = BTreeMap::new();
    for (lang, s) in Lang::ALL.iter().zip(total.per_lang) {
        if s.files_parsed > 0 {
            per_lang.insert(format!("{lang:?}"), s);
        }
    }
    Ok(ParseStats {
        files_parsed: total.parsed,
        files_skipped: total.skipped,
        read_errors: total.read_errors,
        timeouts: total.timeouts,
        parse_failures: total.failures,
        bytes: total.bytes,
        symbols: total.symbols,
        files_with_errors: total.with_errors,
        parse_ms: started.elapsed().as_secs_f64() * 1e3,
        threads,
        per_lang,
    })
}
