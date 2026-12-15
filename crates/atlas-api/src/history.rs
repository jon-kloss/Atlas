//! The History tab's answer (#503, SDD 17.1): what git history says about a
//! file, or in total about a module, a district or a region.
//!
//! A file: commits, first commit, last change, authors by lines, and the
//! files that usually change with it, each with a share. A container: the
//! same totals over every file below it and the files changed most. No
//! commit messages in M2.
//!
//! **Privacy.** Author names are personal data. The answer carries a name and
//! numbers and never an e-mail address. The interface shows names on the
//! screen of the person who opened the repository and puts them in no
//! fixture, screenshot or log.
//!
//! **Size.** At most [`MAX_AUTHORS`] authors, [`MAX_TOGETHER`] files that
//! change together and [`MAX_BUSIEST`] busiest files, so an answer stays
//! under the JSON rule of this crate (200 rows, 8 KB).

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::NodeId;

/// Authors listed at most.
pub const MAX_AUTHORS: usize = 8;
/// Files that change together with a file, listed at most.
pub const MAX_TOGETHER: usize = 8;
/// The files of a container changed most, listed at most.
pub const MAX_BUSIEST: usize = 5;

/// What the answer is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum HistoryScope {
    /// One file (a symbol answers for its file).
    File,
    /// A module, unit or region: totals over the files below it.
    Container,
}

/// What an author's share counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AuthorBasis {
    /// Lines that survive today, from blame.
    Lines,
    /// Commits, while blame is not stored.
    Commits,
}

/// One author of the selection. Name only, never an e-mail address.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryAuthor {
    pub name: String,
    pub commits: u32,
    /// Lines that survive today; 0 while `basis` is `commits`.
    pub lines: u32,
    /// Share of the basis, 0 to 1.
    pub share: f64,
}

/// A file listed in the tab: one that changes together with the selection,
/// or one of the busiest of a container.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryFile {
    pub id: NodeId,
    pub name: String,
    pub path: String,
    /// Commits that changed both (together), or that changed this file
    /// (busiest).
    pub commits: u32,
    /// Together: share of the selection's commits that also changed this
    /// file, 0 to 1. Busiest: its share of the container's changes.
    pub share: f64,
}

/// The History tab's data for one selection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryInfo {
    /// The node asked about.
    pub node: NodeId,
    pub scope: HistoryScope,
    /// The file a symbol's answer is about; `None` for any other node.
    pub of_file: Option<NodeId>,
    /// Commits that changed the file; for a container, file changes (a commit
    /// that touched three files counts three times).
    pub commits: u32,
    /// Files with history below the container; 1 or 0 for a file.
    pub files: u32,
    /// Seconds since 1970 of the first commit and the last change.
    pub first_commit: Option<f64>,
    pub last_change: Option<f64>,
    /// Authors in all, of whom the first [`MAX_AUTHORS`] are listed.
    pub authors_total: u32,
    pub basis: AuthorBasis,
    pub authors: Vec<HistoryAuthor>,
    /// Files that usually change with this file (file scope), most first.
    pub together: Vec<HistoryFile>,
    pub together_total: u32,
    /// The files of a container changed most (container scope).
    pub busiest: Vec<HistoryFile>,
}

impl HistoryInfo {
    /// Whether git history has anything on the selection.
    #[must_use]
    pub fn known(&self) -> bool {
        self.commits > 0
    }
}
