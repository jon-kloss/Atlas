//! Opens a repository in process with gitoxide and reports its state
//! (SDD 2, 5.1, 21).
//!
//! Nothing here starts a process or runs anything a repository configures:
//! the repository is opened isolated (no system, user or environment
//! configuration), and checkout, status and fetch are never called, so
//! filter drivers, `textconv`, `core.fsmonitor`, hooks and `ssh` never run.

mod changes;
mod first_commit;
mod info;
mod open;
mod repo_id;
mod tree;

pub use changes::{
    FileChange, changes_between, changes_between_with_similarity, first_parent_chain, renames_since,
};
pub use first_commit::{
    CANCELLED, FirstCommits, MAX_THREADS, NO_COMMIT_TIME, clamp_threads, first_commit_times,
    first_commit_times_threads,
};
pub use info::RepoInfo;
pub use open::{GitRepo, Opened, open, open_detailed};
pub use repo_id::repo_id;
pub use tree::{FileMode, TreeFile, list_tree, read_blob};
