//! What changed between two commits, with renames, and the renames since
//! the last indexed commit for the identity rules (SDD 5.1, 4.3 rule for
//! change 5, 21).
//!
//! Rename detection uses git's defaults, the same settings as the
//! first-commit walk: 50% similarity, at most 1,000 candidates, no copy
//! detection. A rename that also rewrites more than half of the file is a
//! deletion and an addition, as `git log -M` shows it. Git does no break
//! detection here either: two files that swap names in one commit are two
//! modifications.
//!
//! Paths are relative to the opened folder. A file that moves across its
//! edge is a deletion or an addition. Only files and symbolic links are
//! reported; folders arrive as one change per file and submodules are left
//! out.

use std::collections::BTreeMap;

use atlas_core::identity::Rename;
use atlas_core::{AtlasError, RepoPath, Result};
use gix::bstr::BString;

use crate::GitRepo;

/// A change to one file between two commits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileChange {
    /// `blob` is the new content.
    Added {
        path: RepoPath,
        blob: [u8; 20],
    },
    Deleted {
        path: RepoPath,
    },
    /// Content or mode changed; `blob` is the new content.
    Modified {
        path: RepoPath,
        blob: [u8; 20],
    },
    /// Git paired a deletion and an addition. `modified` is true when the
    /// content changed too.
    Renamed {
        from: RepoPath,
        to: RepoPath,
        blob: [u8; 20],
        modified: bool,
    },
}

impl FileChange {
    /// The path the change sorts by: the new path, or the deleted one.
    pub fn path(&self) -> &RepoPath {
        match self {
            FileChange::Added { path, .. }
            | FileChange::Deleted { path }
            | FileChange::Modified { path, .. } => path,
            FileChange::Renamed { to, .. } => to,
        }
    }
}

pub(crate) fn git_err(what: &str, e: impl std::fmt::Display) -> AtlasError {
    AtlasError::Git(format!("{what}: {e}"))
}

/// Git's default rename settings, shared by every diff in this crate so
/// they all agree with `git log -M`.
pub(crate) fn rename_settings() -> gix::diff::Rewrites {
    gix::diff::Rewrites {
        copies: None,
        percentage: Some(0.5),
        limit: 1000,
        track_empty: false,
    }
}

pub(crate) fn rename_options() -> gix::diff::Options {
    gix::diff::Options::default().with_rewrites(Some(rename_settings()))
}

pub(crate) fn oid_bytes(id: &gix::oid) -> Result<[u8; 20]> {
    id.as_bytes()
        .try_into()
        .map_err(|_| AtlasError::Git("not a SHA-1 object id".into()))
}

fn is_file(mode: gix::object::tree::EntryMode) -> bool {
    mode.is_blob_or_symlink()
}

/// A change in work-tree paths, before the opened folder is applied.
#[derive(Clone, Debug)]
enum Raw {
    Added(BString, [u8; 20]),
    Deleted(BString),
    Modified(BString, [u8; 20]),
    Renamed(BString, BString, [u8; 20], bool),
}

fn commit_tree<'r>(repo: &'r gix::Repository, id: [u8; 20]) -> Result<gix::Tree<'r>> {
    repo.find_commit(gix::ObjectId::from(id))
        .map_err(|e| git_err("reading a commit", e))?
        .tree()
        .map_err(|e| git_err("reading a commit tree", e))
}

/// The file changes from `old` (the empty tree when `None`) to `new`, in
/// work-tree paths.
fn raw_changes(
    repo: &gix::Repository,
    old: Option<[u8; 20]>,
    new: [u8; 20],
    options: gix::diff::Options,
) -> Result<Vec<Raw>> {
    let new_tree = commit_tree(repo, new)?;
    let old_tree = old.map(|o| commit_tree(repo, o)).transpose()?;
    let changes = repo
        .diff_tree_to_tree(old_tree.as_ref(), &new_tree, options)
        .map_err(|e| git_err("diffing two commits", e))?;
    let mut out = Vec::with_capacity(changes.len());
    for change in changes {
        use gix::object::tree::diff::ChangeDetached as C;
        match change {
            C::Addition {
                location,
                entry_mode,
                id,
                ..
            } if is_file(entry_mode) => out.push(Raw::Added(location, oid_bytes(&id)?)),
            C::Deletion {
                location,
                entry_mode,
                ..
            } if is_file(entry_mode) => out.push(Raw::Deleted(location)),
            C::Modification {
                location,
                previous_entry_mode,
                entry_mode,
                id,
                ..
            } => match (is_file(previous_entry_mode), is_file(entry_mode)) {
                (true, true) => out.push(Raw::Modified(location, oid_bytes(&id)?)),
                (true, false) => out.push(Raw::Deleted(location)),
                (false, true) => out.push(Raw::Added(location, oid_bytes(&id)?)),
                (false, false) => {}
            },
            C::Rewrite {
                source_location,
                source_entry_mode,
                source_id,
                location,
                entry_mode,
                id,
                copy,
                ..
            } => match (copy, is_file(source_entry_mode), is_file(entry_mode)) {
                (false, true, true) => out.push(Raw::Renamed(
                    source_location,
                    location,
                    oid_bytes(&id)?,
                    source_id != id || source_entry_mode != entry_mode,
                )),
                // Copies are never asked for; keep the new side if one comes.
                (true, _, true) => out.push(Raw::Added(location, oid_bytes(&id)?)),
                (false, true, false) => out.push(Raw::Deleted(source_location)),
                (false, false, true) => out.push(Raw::Added(location, oid_bytes(&id)?)),
                _ => {}
            },
            _ => {}
        }
    }
    Ok(out)
}

/// Apply the opened folder: paths outside it drop out, renames across its
/// edge become additions or deletions.
fn scoped(repo: &GitRepo, raw: Vec<Raw>) -> Result<Vec<FileChange>> {
    let mut out = Vec::with_capacity(raw.len());
    for r in raw {
        match r {
            Raw::Added(p, blob) => {
                if let Some(path) = repo.scoped(&p) {
                    out.push(FileChange::Added { path, blob });
                }
            }
            Raw::Deleted(p) => {
                if let Some(path) = repo.scoped(&p) {
                    out.push(FileChange::Deleted { path });
                }
            }
            Raw::Modified(p, blob) => {
                if let Some(path) = repo.scoped(&p) {
                    out.push(FileChange::Modified { path, blob });
                }
            }
            Raw::Renamed(from, to, blob, modified) => {
                match (repo.scoped(&from), repo.scoped(&to)) {
                    (Some(from), Some(to)) => out.push(FileChange::Renamed {
                        from,
                        to,
                        blob,
                        modified,
                    }),
                    (Some(path), None) => out.push(FileChange::Deleted { path }),
                    (None, Some(path)) => out.push(FileChange::Added { path, blob }),
                    (None, None) => {}
                }
            }
        }
    }
    out.sort_by(|a, b| a.path().cmp(b.path()).then_with(|| order(a).cmp(&order(b))));
    Ok(out)
}

/// Tie-break for one path that is both deleted and the target of a rename
/// or addition: the deletion first.
fn order(c: &FileChange) -> u8 {
    match c {
        FileChange::Deleted { .. } => 0,
        _ => 1,
    }
}

/// The changes from commit `old` to commit `new`, renames detected, sorted
/// by path (the new path for a rename). `old = None` compares with the
/// empty tree, so every file is an addition. Reads git objects only.
pub fn changes_between(
    repo: &GitRepo,
    old: Option<[u8; 20]>,
    new: [u8; 20],
) -> Result<Vec<FileChange>> {
    let local = local(repo);
    scoped(repo, raw_changes(&local, old, new, rename_options())?)
}

/// [`changes_between`] with another similarity threshold (0.0 to 1.0), for
/// measuring how many renames the default threshold misses. Not for
/// identity: Atlas uses git's default everywhere else. A value outside
/// 0.0 to 1.0, or not a number, is an error.
pub fn changes_between_with_similarity(
    repo: &GitRepo,
    old: Option<[u8; 20]>,
    new: [u8; 20],
    similarity: f32,
) -> Result<Vec<FileChange>> {
    if !(0.0..=1.0).contains(&similarity) {
        return Err(AtlasError::Invalid(format!(
            "similarity must be between 0 and 1, not {similarity}"
        )));
    }
    let local = local(repo);
    let rewrites = gix::diff::Rewrites {
        percentage: Some(similarity),
        ..rename_settings()
    };
    let options = gix::diff::Options::default().with_rewrites(Some(rewrites));
    scoped(repo, raw_changes(&local, old, new, options)?)
}

pub(crate) fn local(repo: &GitRepo) -> gix::Repository {
    let mut local = repo.inner.to_thread_local();
    local.object_cache_size_if_unset(16 * 1024 * 1024);
    local
}

/// Up to `max` commits of the first-parent chain from `tip`, newest first,
/// `tip` included.
pub fn first_parent_chain(repo: &GitRepo, tip: [u8; 20], max: usize) -> Result<Vec<[u8; 20]>> {
    let local = local(repo);
    first_parents(&local, tip, max, |_| false).map(|(chain, _)| chain)
}

/// The first-parent chain from `tip`, newest first, at most `max` long,
/// stopping after the first commit for which `stop` is true; the flag says
/// whether it stopped there.
fn first_parents(
    repo: &gix::Repository,
    tip: [u8; 20],
    max: usize,
    mut stop: impl FnMut(&[u8; 20]) -> bool,
) -> Result<(Vec<[u8; 20]>, bool)> {
    let mut out = Vec::new();
    if max == 0 {
        return Ok((out, false));
    }
    let walk = repo
        .rev_walk([gix::ObjectId::from(tip)])
        .first_parent_only()
        .use_commit_graph(true)
        .all()
        .map_err(|e| git_err("starting the history walk", e))?;
    for info in walk {
        let info = info.map_err(|e| git_err("walking history", e))?;
        let id = oid_bytes(&info.id)?;
        out.push(id);
        if stop(&id) {
            return Ok((out, true));
        }
        if out.len() >= max {
            break;
        }
    }
    Ok((out, false))
}

/// The renames between the last indexed commit and `head`, for
/// [`atlas_core::identity::assign_files`], sorted.
///
/// - `last_indexed` on the first-parent chain of `head`: the renames of
///   each commit on the chain, composed oldest first, so a file renamed
///   twice maps from its first name to its last and a file renamed back
///   drops out. Renames of files deleted later drop out too.
/// - Any other commit the repository has (a branch switch, a rebase, an
///   ancestor only through a merged branch): the renames of one direct
///   diff between the two commits.
/// - A commit the repository does not have: no renames; identity then
///   falls back to content hashes.
pub fn renames_since(
    repo: &GitRepo,
    last_indexed: [u8; 20],
    head: [u8; 20],
) -> Result<Vec<Rename>> {
    let local = local(repo);
    let known = local
        .find_object(gix::ObjectId::from(last_indexed))
        .ok()
        .is_some_and(|o| o.kind == gix::object::Kind::Commit);
    if !known {
        return Ok(Vec::new());
    }
    if last_indexed == head {
        return Ok(Vec::new());
    }
    // Only an ancestor can be on the first-parent chain; checking first
    // keeps a branch switch from walking the whole history.
    let ancestor = local
        .merge_base(gix::ObjectId::from(last_indexed), gix::ObjectId::from(head))
        .map_err(|e| git_err("finding a merge base", e))?
        .is_some_and(|base| base.detach() == gix::ObjectId::from(last_indexed));
    let (chain, found) = if ancestor {
        first_parents(&local, head, usize::MAX, |id| *id == last_indexed)?
    } else {
        (Vec::new(), false)
    };
    let pairs: Vec<(BString, BString)> = if found {
        // Oldest first; the last entry is `last_indexed` itself.
        let mut current_to_first: BTreeMap<BString, Option<BString>> = BTreeMap::new();
        let mut previous = last_indexed;
        for &commit in chain.iter().rev().skip(1) {
            let raw = raw_changes(&local, Some(previous), commit, rename_options())?;
            compose(&mut current_to_first, raw);
            previous = commit;
        }
        current_to_first
            .into_iter()
            .filter_map(|(now, first)| Some((first?, now)))
            .filter(|(first, now)| first != now)
            .collect()
    } else {
        raw_changes(&local, Some(last_indexed), head, rename_options())?
            .into_iter()
            .filter_map(|r| match r {
                Raw::Renamed(from, to, ..) => Some((from, to)),
                _ => None,
            })
            .collect()
    };
    let mut out: Vec<Rename> = pairs
        .into_iter()
        .filter_map(|(from, to)| {
            Some(Rename {
                from: repo.scoped(&from)?,
                to: repo.scoped(&to)?,
            })
        })
        .collect();
    out.sort();
    out.dedup();
    Ok(out)
}

/// Fold one commit's changes into "path now" to "path at the start", where
/// `None` marks a file that did not exist at the start (added inside the
/// range). A path missing from the map has not changed name since the
/// start. All changes of a commit apply together, so a commit that renames
/// A to B and C to A is handled.
fn compose(current_to_first: &mut BTreeMap<BString, Option<BString>>, raw: Vec<Raw>) {
    let mut moved = Vec::new();
    for r in raw {
        match r {
            Raw::Deleted(p) => {
                // Its name is free now: a later file there is a new one.
                current_to_first.remove(&p);
                moved.push((p, None, true));
            }
            Raw::Renamed(from, to, ..) => {
                let first = current_to_first.remove(&from).unwrap_or(Some(from.clone()));
                moved.push((from, None, true));
                moved.push((to, first, false));
            }
            Raw::Added(p, _) => moved.push((p, None, false)),
            Raw::Modified(..) => {}
        }
    }
    // Vacated names first, then the files that now hold a name.
    for (path, first, vacated) in &moved {
        if *vacated {
            current_to_first.insert(path.clone(), first.clone());
        }
    }
    for (path, first, vacated) in moved {
        if !vacated {
            current_to_first.insert(path, first);
        }
    }
}
