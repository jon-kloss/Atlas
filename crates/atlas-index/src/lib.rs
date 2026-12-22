//! The index pipeline driver (SDD 18.2, 18.6): one call turns a folder into
//! a stored code graph, reporting each stage as it lands.
//!
//! Desktop only (decision 0028): it reads files and git and writes SQLite,
//! so it is not part of the WebAssembly build. `atlas index` and opening a
//! repository in the app both call [`index_cold`]. Project code is never
//! executed and no process is started.
//!
//! [`IndexSession`] keeps an open repository current after that: it watches
//! the folder and turns each batch of changes into an incremental update
//! that stores what the cold index would store, then publishes a small
//! [`GraphChange`] (story #82).
//!
//! What the stored rows mean:
//!
//! - A symbol's `node.name` is its **qualified** name (`Shape::area`,
//!   `Runner.run`), the key its id is kept by across runs. The short name
//!   for display is `Lang::short_name(lang, name)` in `atlas-core`: the part
//!   after the language's last separator outside angle brackets.
//! - `MetricKey::Loc` changes meaning between stages. At `FilesReady` it is
//!   the walk's non-blank line count (comments included) for every text
//!   file. For a file the parse stage reads, it is then overwritten with the
//!   code lines (comments excluded). Files that are never parsed keep the
//!   non-blank count, as `atlas_parse::count_lines_unparsed` defines.
//! - Symbol rows carry no content hash; their file row has it, computed
//!   from the bytes actually parsed.

pub mod briefing;
mod cache;
mod change;
mod cold;
mod dump;
mod entries;
mod events;
mod golden;
mod history;
mod links;
mod links_kept;
mod links_update;
pub mod measure;
mod nodes;
pub mod owners;
mod resources;
mod scip_import;
mod scip_live;
mod session;
pub mod tests_edges;
pub mod text;
pub mod topic;
mod update;

pub use cache::MAX_IDLE_SECS;
pub use change::{GraphChange, Moved};
pub use cold::{
    BATCH_FILES, CANCELLED, IndexOptions, IndexSummary, VERY_LARGE_FILES, index_cold, is_cancelled,
};
pub use dump::{DUMP_HEADER, dump_graph, dump_string};
pub use events::{IndexEvent, Stage};
pub use golden::{Committed, Diff, GOLDEN_FORMAT, Golden, SAMPLE_FILES, compare, snapshot};
pub use history::{
    BLAME_BATCH, BlameMode, HistoryEvent, HistoryOptions, HistoryRun, HistorySummary, index_history,
};
pub use links::{
    LinkEvent, LinkOptions, LinkPass, LinkSummary, clear_links, index_links, no_resolvers,
};
pub use links_update::{
    FULL_RELINK_FILES, LinkChange, LinkUpdateStats, REFERRERS_NOW, STEP_FILES, STEP_MAX_FILES,
};
pub use nodes::should_parse;
pub use scip_import::ScipSummary;
pub use scip_live::ScipReport;
pub use session::{HistoryListener, IndexSession, LinkListener, SessionOptions, StopTimes};
pub use update::{FULL_WALK_PATHS, UpdateStats};
