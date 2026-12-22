//! The SQLite graph store (SDD 18.4): one database file per repository in the
//! OS cache folder, with a typed, batched API to write and read nodes,
//! metrics, aliases and meta values.
//!
//! Inside the store a node is named by its number, 1..N in insertion order
//! (story #385, see [`schema`]); its 64-bit id is kept once, in `node.hash`,
//! as an `i64` bit cast ([`atlas_core::NodeId::as_i64`]). The typed API
//! takes and gives `NodeId`s only. An id above `i64::MAX` is negative in
//! SQL, and every "ordered by id" read uses that signed order, which
//! differs from `NodeId`'s unsigned order for ids of 2^63 and above. A row
//! that names a node (an edge, a metric, a text row) can only be written
//! once the node is stored.
//!
//! The text index of decision 0029 (a contentless FTS5 table whose rowid is
//! the node number) is created with the schema; [`text`] writes and queries
//! it.

pub mod blobcache;
pub mod calls;
pub mod edges;
mod failure;
pub mod history;
pub mod memory;
pub mod query;
pub mod read;
pub mod schema;
pub mod search;
pub mod store;
pub mod synth;
pub mod text;
mod text_shadow;
pub mod topic;
pub mod write;

#[cfg(not(target_arch = "wasm32"))]
pub mod location;

#[cfg(not(target_arch = "wasm32"))]
pub mod session;

pub use edges::SiteRow;
pub use history::{AuthorRow, AuthorTotals, FileHistory, HistoryRow};
pub use memory::{EdgeDelta, FileEdge, Graph, GraphChange, Ix, Load};
pub use read::{Counts, KnownFile, ProblemRow};
pub use store::Store;
pub use text::{Columns, TextHit, TextQuery};
pub use write::{EdgeRow, NodeRow, WriteTx};

pub(crate) fn db_err(e: rusqlite::Error) -> atlas_core::AtlasError {
    atlas_core::AtlasError::Store(e.to_string())
}
