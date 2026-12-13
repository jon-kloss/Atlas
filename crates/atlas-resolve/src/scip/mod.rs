//! SCIP import (SDD 18.3): read an index, map its documents and symbols to
//! Atlas nodes, derive ground-truth edges and compare them with the edges
//! Atlas stored. This is the accuracy harness behind `atlas-bench accuracy`
//! (the M2 gate measurement, SDD 23.1, 23.3). [`import`] turns the same
//! mapping into Exact edges (story #309).
//!
//! The steps are pure functions over plain inputs ([`AtlasRepo`],
//! [`AtlasEdge`]) so this crate needs no store; the caller loads those.
//!
//! 1. [`ScipIndex::read`] decodes the file document by document.
//! 2. [`map_index`] matches documents to files by path and definitions to
//!    Atlas nodes by line and short name.
//! 3. [`check_root`], [`check_names`] and [`check_mapping`] refuse inputs
//!    whose numbers would mean nothing.
//! 4. [`derive`] builds the ground truth; [`compare`] scores Atlas's edges.

pub mod compare;
pub mod import;
pub mod map;
pub mod read;
pub mod truth;

pub use compare::{AtlasEdge, Comparison, LEVELS, Miss, Score, compare};
pub use map::{
    AtlasFile, AtlasRepo, AtlasSymbol, GroupMapStats, LangGroup, ScipMap, Target, is_module,
    map_index,
};
pub use read::{
    DEFAULT_MAX_BYTES, Doc, Encoding, IndexMeta, Occ, ReadError, ScipIndex, Suffix, SymId, SymInfo,
};
pub use truth::{GroupTruth, NameCheck, Site, check_doc_names, check_names, derive, import_spans};

/// The least share of documents that must match a file of the store.
pub const MIN_DOCS_MATCHED: f64 = 0.9;
/// The least share of SCIP function and method definitions that must map
/// to an Atlas node, per language scored.
pub const MIN_CALLABLE_MAPPED: f64 = 0.5;
/// The least share of definitions whose name is on their line of the file.
pub const MIN_NAMES_MATCHED: f64 = 0.9;

/// Why a comparison is refused: its numbers would mean nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The index has no documents (of the language asked for).
    NoDocuments,
    /// Too few documents match a file: the index root is not the
    /// repository root, or the index is of another repository.
    RootMismatch {
        docs: u64,
        matched: u64,
        /// A few unmatched document paths, for the message.
        sample: Vec<String>,
    },
    /// Definitions are not where the index says: another commit.
    StaleIndex { checked: u64, matched: u64 },
    /// Too few SCIP functions map to Atlas symbols: the store is of
    /// another repository or commit, or the language is not extracted.
    LowMapping {
        group: LangGroup,
        defs: u64,
        mapped: u64,
    },
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NoDocuments => write!(f, "the SCIP index has no documents to compare"),
            Refusal::RootMismatch {
                docs,
                matched,
                sample,
            } => write!(
                f,
                "root mismatch: only {matched} of {docs} SCIP documents match a file of the \
                 repository (need {:.0}%); the index root must be the repository root and the \
                 index must be of this repository; unmatched, for example: {}",
                MIN_DOCS_MATCHED * 100.0,
                sample.join(", ")
            ),
            Refusal::StaleIndex { checked, matched } => write!(
                f,
                "stale index: only {matched} of {checked} SCIP definitions have their name on \
                 their line in the files on disk (need {:.0}%); the index was made at another \
                 commit",
                MIN_NAMES_MATCHED * 100.0
            ),
            Refusal::LowMapping {
                group,
                defs,
                mapped,
            } => write!(
                f,
                "mapping too low: only {mapped} of {defs} SCIP {} function and method \
                 definitions map to an Atlas symbol (need {:.0}%); the store is of another \
                 repository or commit",
                group.label(),
                MIN_CALLABLE_MAPPED * 100.0
            ),
        }
    }
}

impl std::error::Error for Refusal {}

/// Refuses when the index has no documents in scope, or when under
/// [`MIN_DOCS_MATCHED`] of its documents in scope match a file.
pub fn check_root(map: &ScipMap, only: Option<LangGroup>) -> Result<(), Refusal> {
    let (docs, matched) = map
        .groups
        .iter()
        .filter(|(g, _)| only.is_none_or(|o| o == **g))
        .fold((0, 0), |a, (_, s)| (a.0 + s.docs, a.1 + s.docs_matched));
    if docs == 0 {
        return Err(Refusal::NoDocuments);
    }
    if (matched as f64) < MIN_DOCS_MATCHED * docs as f64 {
        let mut sample: Vec<String> = map
            .docs_unmatched
            .iter()
            .filter(|p| only.is_none_or(|o| LangGroup::of_path(p) == Some(o)))
            .take(3)
            .cloned()
            .collect();
        sample.sort();
        return Err(Refusal::RootMismatch {
            docs,
            matched,
            sample,
        });
    }
    Ok(())
}

/// Refuses under [`MIN_NAMES_MATCHED`]; passes when nothing was checked.
pub fn check_stale(c: NameCheck) -> Result<(), Refusal> {
    match c.rate() {
        Some(r) if r < MIN_NAMES_MATCHED => Err(Refusal::StaleIndex {
            checked: c.checked,
            matched: c.matched,
        }),
        _ => Ok(()),
    }
}

/// Refuses when a language in scope maps under [`MIN_CALLABLE_MAPPED`] of
/// its SCIP function and method definitions. A language with none passes.
pub fn check_mapping(map: &ScipMap, only: Option<LangGroup>) -> Result<(), Refusal> {
    for (&g, s) in &map.groups {
        if only.is_some_and(|o| o != g) {
            continue;
        }
        if let Some(r) = s.callable_rate()
            && r < MIN_CALLABLE_MAPPED
        {
            let (defs, mapped) = s.definitions[Suffix::Method.label()];
            return Err(Refusal::LowMapping {
                group: g,
                defs,
                mapped,
            });
        }
    }
    Ok(())
}
