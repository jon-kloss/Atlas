//! Opens a repository in process with gitoxide and reports its state
//! (SDD 2, 5.1, 21).
//!
//! Nothing here starts a process or runs anything a repository configures:
//! the repository is opened isolated (no system, user or environment
//! configuration), and checkout, status and fetch are never called, so
//! filter drivers, `textconv`, `core.fsmonitor`, hooks and `ssh` never run.

mod blame;
mod changes;
mod cochange;
mod first_commit;
mod history;
mod info;
mod open;
mod repo_id;
mod tree;

pub use blame::{BlameOptions, BlameResult, FileBlame, UNKNOWN_AUTHOR, blame_file, blame_files};
pub use changes::{
    FileChange, changes_between, changes_between_with_similarity, first_parent_chain, renames_since,
};
pub use cochange::{MAX_FILES_PER_COMMIT, MIN_SHARE, MIN_SHARED, Pair, cochange};
pub use first_commit::{
    CANCELLED, FirstCommits, MAX_THREADS, NO_COMMIT_TIME, clamp_threads, first_commit_times,
    first_commit_times_threads,
};
pub use history::{
    Author, CachedWalk, CommitInfo, DEFAULT_MAX_BLOB_BYTES, DEFAULT_MAX_FILES_PER_COMMIT,
    DiffCache, FileStat, History, HistoryOptions, walk_history, walk_history_cached,
};
pub use info::RepoInfo;
pub use open::{GitRepo, Opened, open, open_detailed};
pub use repo_id::repo_id;
pub use tree::{FileMode, TreeFile, list_tree, read_blob};
