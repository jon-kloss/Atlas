//! The SQLite graph store (SDD 18.4): one database file per repository in the
//! OS cache folder, with a typed, batched API to write and read nodes,
//! metrics, aliases and meta values.
//!
//! Node ids go to SQLite as `i64` bit casts ([`atlas_core::NodeId::as_i64`]),
//! so an id above `i64::MAX` is negative in SQL: never order or range-query
//! by id and expect numeric meaning. Every "ordered by id" read uses the
//! signed SQL order, which differs from `NodeId`'s unsigned order for ids
//! of 2^63 and above.
//!
//! The text index of decision 0029 (a contentless FTS5 table keyed by node
//! id) is created with the schema; [`text`] writes and queries it.

pub mod blobcache;
pub mod edges;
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
pub use history::{AuthorRow, HistoryRow};
pub use memory::{EdgeDelta, FileEdge, Graph, GraphChange, Ix, Load};
pub use read::{Counts, KnownFile, ProblemRow};
pub use store::Store;
pub use text::{Columns, TextHit, TextQuery};
pub use write::{EdgeRow, NodeRow, WriteTx};

pub(crate) fn db_err(e: rusqlite::Error) -> atlas_core::AtlasError {
    atlas_core::AtlasError::Store(e.to_string())
}
