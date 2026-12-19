//! The language-independent resolver (SDD 18.3): input types, the symbol
//! table, the [`LangResolver`] trait, the same-file, unique-name and
//! candidates steps, and deterministic edge rows.
//!
//! Each reference goes through these steps in order; the first that
//! answers sets the confidence:
//!
//! 1. the file language's [`Prepared::resolve_ref`], when one is registered
//!    (Resolved, or Possible for several; a call through a trait or
//!    interface is Resolved to its method and Possible to each
//!    implementation, see [`receiver`]);
//! 2. same file, innermost scope outward (Resolved);
//! 3. unique name: exactly one compatible definition visible to the file
//!    (Likely). With no language resolver, every definition of the
//!    repository is visible (the baseline). A call on a value whose type
//!    the language did not find ([`Prepared::value_receiver`]) that
//!    matches only a method of the type the call sits in is Possible, not
//!    Likely: the name alone says nothing about the receiver's type
//!    (`builder.threads()` inside `impl Args` is not `Args::threads`).
//!    So is a match the language marks weak ([`Prepared::weak_name_match`]:
//!    in Rust, `x.len()` on a value of unknown type is most likely the
//!    std method), or weak when only the unit makes the target visible
//!    ([`Prepared::weak_unit_match`]);
//! 4. candidates: 2 to [`CANDIDATE_CAP`] compatible visible definitions,
//!    each Possible; more records nothing and is counted.
//!
//! In steps 3 and 4 the target's language may rule out definitions its
//! scoping never lets a reference reach by name
//! ([`Prepared::fallback_target`]): such a definition is never a target,
//! but it still counts, so no other match becomes unique by its removal
//! (it stays Possible) and the cap counts it.
//! The reference's language may also rule out definitions the form of the
//! reference cannot reach ([`Prepared::call_form_target`]: a Rust method
//! call `x.f()` is never a free function): those are not counted at all.
//!
//! SCIP (step 0 in the SDD) is applied by the caller, outside this module.
//!
//! Grain (open question Q10): `Imports` is file to file; calls, type uses
//! and bases go from the enclosing symbol, or the file for top-level code,
//! to the target symbol. A symbol's reference to itself gives no edge.
//!
//! Parallelism: [`resolve_all`] takes a thread count and uses scoped
//! standard threads; no thread pool crate. Output never depends on it.

mod edges;
mod fallback;
mod input;
pub mod receiver;
mod resolver;
mod stats;
mod table;

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use atlas_core::{Confidence, EdgeKind, FileRefs, NodeId, RefKind};

pub use edges::{EdgeOut, FileEdges, SiteOut};
pub use fallback::{CANDIDATE_CAP, compatible};
pub use input::{FileIdx, FileInput, FileMap, Repo, SymRef, SymbolIn, UnitIn};
pub use receiver::{ReceiverHooks, TypeGraph, resolve_chain, resolve_receiver};
pub use resolver::{
    Binding, Bindings, LangResolver, LangState, Owned, Prepared, PreparedSet, Registry, Resolution,
    StateSet, StateUpdate, Target,
};
pub use stats::{ImportCounts, RefCounts, ResolveStats};
pub use table::SymbolTable;

pub(crate) use edges::Collector;
use fallback::{FileScope, NameMatch};

/// The edge kind a reference kind gives.
pub fn edge_kind(k: RefKind) -> EdgeKind {
    match k {
        RefKind::Call => EdgeKind::Calls,
        RefKind::TypeUse => EdgeKind::UsesType,
        RefKind::Inherit => EdgeKind::Inherits,
    }
}

fn node_of(repo: &Repo, t: Target) -> Option<NodeId> {
    match t {
        Target::File(f) => repo.files().get(f as usize).map(|f| f.file),
        Target::Symbol(s) => repo
            .files()
            .get(s.file as usize)
            .and_then(|f| f.symbols.get(s.sym as usize))
            .map(|s| s.id),
    }
}

/// Several targets as candidates: ids deduplicated; over the cap, none.
fn candidates(repo: &Repo, ts: impl IntoIterator<Item = Target>) -> Result<Vec<NodeId>, ()> {
    let mut ids: Vec<NodeId> = ts.into_iter().filter_map(|t| node_of(repo, t)).collect();
    ids.sort_unstable_by_key(|n| n.as_i64());
    ids.dedup();
    if ids.len() > CANDIDATE_CAP {
        Err(())
    } else {
        Ok(ids)
    }
}

/// Resolve file `file` of `repo` against the whole repository: its imports
/// and references, through the steps of this module. The result is the
/// file's part of [`resolve_all`] exactly, so it serves for re-resolving a
/// changed file (SDD 18.2) once `table` and `prepared` are current.
pub fn resolve_file(
    repo: &Repo,
    table: &SymbolTable,
    prepared: &PreparedSet,
    file: FileIdx,
) -> FileEdges {
    resolve_file_with(repo, table, prepared, file, repo.file(file).refs)
}

/// [`resolve_file`] with the file's imports and references given by the
/// caller instead of read from `repo`. For a caller that builds the
/// [`Repo`] with imports only, to hold every file's references at once
/// never, and passes each file's full [`FileRefs`] when it resolves it
/// (story #301). `refs.imports` should equal what `repo` holds for the
/// file, which [`Registry::prepare`] saw.
///
/// The index's resolve stage builds `repo` with each file's imports and its
/// `Inherit` references only (calls and type uses are passed here per
/// batch), so [`LangResolver::prepare`] may read imports and `Inherit`
/// references of every file, and nothing else of [`FileInput::refs`].
pub fn resolve_file_with(
    repo: &Repo,
    table: &SymbolTable,
    prepared: &PreparedSet,
    file: FileIdx,
    refs: &FileRefs,
) -> FileEdges {
    let f = FileInput {
        refs,
        ..*repo.file(file)
    };
    resolve_file_as(repo, table, prepared, file, &f)
}

/// [`resolve_file`] with the whole file given by the caller: its symbols
/// as well as its references (story #410). For a caller that keeps `repo`,
/// `table` and `prepared` between edits of a file whose new inputs differ
/// from what [`Registry::prepare`] saw only in line numbers that keep their
/// order: the resolvers compare lines of one file with each other only, so
/// they answer for the new lines as they would after a rebuild. `f.file`,
/// `f.path`, `f.lang`, `f.unit` and `f.flags` must equal what `repo` holds
/// at `file`.
pub fn resolve_file_as(
    repo: &Repo,
    table: &SymbolTable,
    prepared: &PreparedSet,
    file: FileIdx,
    f: &FileInput,
) -> FileEdges {
    debug_assert_eq!(f.file, repo.file(file).file);
    let lang = prepared.for_lang(f.lang);
    let mut stats = ResolveStats::default();
    let mut out = Collector::new(f.file);

    let mut bindings = Bindings::default();
    let seen = f.refs.imports.len() as u64;
    let mut ic = ImportCounts {
        seen,
        ..Default::default()
    };
    match lang {
        Some(p) => {
            p.resolve_imports(f, &mut bindings);
            ic.outside = bindings.outside;
            ic.unresolved = bindings.unresolved;
            ic.assets = bindings.assets;
            let mut targets = Vec::new();
            for &(t, line, conf) in &bindings.imports {
                if t != file
                    && let Some(dst) = node_of(repo, Target::File(t))
                {
                    out.push(f.file, dst, EdgeKind::Imports, line, conf, None);
                    targets.push(t);
                }
            }
            targets.sort_unstable();
            targets.dedup();
            ic.edges = targets.len() as u64;
        }
        None => ic.unresolved = seen,
    }
    if ic != ImportCounts::default() {
        stats.imports.insert(f.lang, ic);
    }

    let scope = FileScope::new(f);
    // Each symbol's first variant (same qualified name and kind), so a
    // recursive call in a later `cfg` variant counts as a self reference.
    let canon: Vec<NodeId> = {
        let mut first: std::collections::HashMap<(&str, u8), NodeId> = Default::default();
        f.symbols
            .iter()
            .map(|s| {
                *first
                    .entry((s.qualified.as_str(), s.kind.value()))
                    .or_insert(s.id)
            })
            .collect()
    };
    for r in &f.refs.refs {
        let c = stats.refs.entry((f.lang, r.kind)).or_default();
        c.seen += 1;
        let (src, src_canon) = match r.scope.filter(|&s| (s as usize) < f.symbols.len()) {
            Some(s) => (f.symbols[s as usize].id, canon[s as usize]),
            None => (f.file, f.file),
        };

        let mut answer: Option<Result<(Confidence, Vec<NodeId>), ()>> = None;
        // Implementations of a trait or interface method: Possible edges
        // beside the Resolved one in `answer`.
        let mut dispatch: Vec<NodeId> = Vec::new();
        if let Some(p) = lang {
            match p.resolve_ref(f, r, &bindings) {
                Resolution::Dispatch(t, impls) => {
                    let primary = node_of(repo, t);
                    answer = Some(Ok((Confidence::Resolved, primary.into_iter().collect())));
                    if let Ok(v) = candidates(repo, impls) {
                        dispatch = v.into_iter().filter(|&d| Some(d) != primary).collect();
                    }
                }
                Resolution::One(t) => {
                    answer = Some(Ok((
                        Confidence::Resolved,
                        node_of(repo, t).into_iter().collect(),
                    )))
                }
                Resolution::Many(ts) => {
                    answer = Some(candidates(repo, ts).map(|v| (Confidence::Possible, v)))
                }
                Resolution::Outside => {
                    c.outside += 1;
                    continue;
                }
                Resolution::None => {}
            }
            // An answer with no usable target falls through to the next step.
            if let Some(Ok((_, ids))) = &answer
                && ids.is_empty()
            {
                answer = None;
                dispatch.clear();
            }
        }
        if answer.is_none() {
            let local = scope.resolve(r);
            let local = local
                .into_iter()
                .map(|i| Target::Symbol(SymRef { file, sym: i }));
            let local: Vec<Target> = local.collect();
            answer = match local.len() {
                0 => None,
                1 => Some(Ok((
                    Confidence::Resolved,
                    node_of(repo, local[0]).into_iter().collect(),
                ))),
                _ => Some(candidates(repo, local).map(|v| (Confidence::Possible, v))),
            };
        }
        if answer.is_none() {
            let seen = lang.map(|_| &bindings);
            answer = match fallback::by_name(repo, table, (file, f), r, seen, lang, |d| {
                // The target's language decides: its scoping is what hides
                // the definition, whatever file the reference is in.
                prepared
                    .for_lang(repo.file(d.file).lang)
                    .is_none_or(|p| p.fallback_target(f, r, d))
            }) {
                NameMatch::Nothing => None,
                NameMatch::Unique(s) => {
                    let own_method = lang.is_some_and(|p| p.value_receiver(f, r))
                        && fallback::method_of_enclosing_type(repo, f, r, s);
                    let weak = lang.is_some_and(|p| {
                        p.weak_name_match(f, r)
                            || (s.file != file
                                && !bindings.is_visible(s.file)
                                && p.weak_unit_match(r, s))
                    });
                    let conf = if own_method || weak {
                        Confidence::Possible
                    } else {
                        Confidence::Likely
                    };
                    Some(Ok((
                        conf,
                        node_of(repo, Target::Symbol(s)).into_iter().collect(),
                    )))
                }
                NameMatch::Candidates(v) => Some(
                    candidates(repo, v.into_iter().map(Target::Symbol))
                        .map(|v| (Confidence::Possible, v)),
                ),
                NameMatch::TooMany => Some(Err(())),
            };
        }
        match answer {
            None => c.unresolved += 1,
            Some(Err(())) => c.capped += 1,
            Some(Ok((_, ids))) if ids.is_empty() => c.unresolved += 1,
            Some(Ok((conf, ids))) => {
                let kind = edge_kind(r.kind);
                let mut any = false;
                for dst in ids.into_iter().filter(|&d| d != src && d != src_canon) {
                    out.push(src, dst, kind, r.line, conf, Some(r.col));
                    any = true;
                }
                if conf == Confidence::Resolved {
                    for &dst in dispatch.iter().filter(|&&d| d != src && d != src_canon) {
                        out.push(src, dst, kind, r.line, Confidence::Possible, Some(r.col));
                        any = true;
                    }
                }
                if any {
                    c.by_confidence[conf.value() as usize] += 1;
                } else {
                    c.self_refs += 1;
                }
            }
        }
    }
    out.finish(stats)
}

/// Resolve every file of `repo` with `registry`'s language resolvers, on
/// `threads` threads (0 counts as 1). One [`FileEdges`] per file, in
/// [`Repo::files`] order; the same for any thread count and input order.
pub fn resolve_all(repo: &Repo, registry: &Registry, threads: usize) -> Vec<FileEdges> {
    let table = SymbolTable::build(repo);
    let prepared = registry.prepare(repo);
    resolve_files(repo, &table, &prepared, threads)
}

/// [`resolve_file`] for every file, with a table and resolvers already
/// built.
pub fn resolve_files(
    repo: &Repo,
    table: &SymbolTable,
    prepared: &PreparedSet,
    threads: usize,
) -> Vec<FileEdges> {
    let n = repo.files().len();
    let threads = threads.clamp(1, n.max(1));
    if threads == 1 {
        return (0..n)
            .map(|i| resolve_file(repo, table, prepared, i as FileIdx))
            .collect();
    }
    const CHUNK: usize = 32;
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, Vec<FileEdges>)>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let start = next.fetch_add(CHUNK, Ordering::Relaxed);
                    if start >= n {
                        break;
                    }
                    let end = (start + CHUNK).min(n);
                    let part: Vec<FileEdges> = (start..end)
                        .map(|i| resolve_file(repo, table, prepared, i as FileIdx))
                        .collect();
                    done.lock().expect("no worker panicked").push((start, part));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no worker panicked");
    done.sort_unstable_by_key(|(start, _)| *start);
    done.into_iter().flat_map(|(_, part)| part).collect()
}

/// The stats of several files summed.
pub fn total_stats(files: &[FileEdges]) -> ResolveStats {
    let mut s = ResolveStats::default();
    files.iter().for_each(|f| s.merge(&f.stats));
    s
}
