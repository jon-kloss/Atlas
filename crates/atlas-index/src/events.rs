//! What the driver reports while it runs (SDD 17.3 "Indexing": each stage is
//! usable as it lands, a status line names the stage and a count).

use atlas_core::AtlasError;

use crate::{GraphChange, IndexSummary};

/// A stage of the cold index, in the order they start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    /// Listing, classifying and hashing files (SDD 18.2 stage 1).
    Walk,
    /// Writing units, modules and files to the store.
    Write,
    /// First-commit times from git (the data for stage 2, Place).
    History,
    /// Parsing files for symbols and line counts (stage 3).
    Parse,
}

/// One event. Delivered on the thread that called [`crate::index_cold`], in
/// order. `FilesReady` comes before any `SymbolsReady`; `OrderReady` may come
/// before, between or after the `SymbolsReady` events; the last event is
/// exactly one `Finished` or `Failed`.
// `Finished` is sent once per run; boxing it would change every consumer.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum IndexEvent {
    StageStarted(Stage),
    /// `done` of `total` items: files for walk, write and parse, commits for
    /// history (whose total is not known).
    Progress {
        stage: Stage,
        done: u64,
        total: Option<u64>,
    },
    /// Units, modules and files are stored: enough for ground and plots.
    FilesReady {
        files: u64,
        units: u64,
    },
    /// First-commit times are stored (`complete` false for a shallow history,
    /// a failed walk, or no git at all, in which case nothing was stored).
    OrderReady {
        complete: bool,
    },
    /// One write batch of parse results is stored; counts are running totals.
    SymbolsReady {
        files: u64,
        symbols: u64,
    },
    Finished(IndexSummary),
    Failed(AtlasError),
    /// An [`crate::IndexSession`] started an update for a watcher batch
    /// naming `files` paths (story #82).
    Updating {
        files: u64,
    },
    /// An update is stored and applied to the session's in-memory graph.
    /// Only sent when something changed.
    Changed(GraphChange),
    /// The update an `Updating` started is done, whether or not it changed
    /// anything (after its `Changed`, if any). A watcher batch that failed
    /// sends `Failed` and then `Updated`; a failed history walk sends
    /// `Failed` alone (story #141).
    Updated,
}
