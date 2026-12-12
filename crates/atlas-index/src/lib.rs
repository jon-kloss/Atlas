//! The index pipeline driver (SDD 18.2, 18.6): one call turns a folder into
//! a stored code graph, reporting each stage as it lands.
//!
//! Desktop only (decision 0028): it reads files and git and writes SQLite,
//! so it is not part of the WebAssembly build. `atlas index` and opening a
//! repository in the app both call [`index_cold`]. Project code is never
//! executed and no process is started.

mod cold;
mod dump;
mod events;
mod nodes;

pub use cold::{
    BATCH_FILES, CANCELLED, IndexOptions, IndexSummary, VERY_LARGE_FILES, index_cold, is_cancelled,
};
pub use dump::{DUMP_HEADER, dump_graph, dump_string};
pub use events::{IndexEvent, Stage};
pub use nodes::should_parse;
