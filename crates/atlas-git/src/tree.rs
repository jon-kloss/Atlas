//! The files of any commit, read from git objects without touching the work
//! tree or the index, for history replay (SDD 20, 23.3).
//!
//! Callers apply the same ignore and classification rules to these paths
//! that the walk applies to files on disk. Blob bytes are the stored bytes:
//! no line-ending conversion and no filters, so a replayed file's hash can
//! differ from the file on disk where `core.autocrlf` or filters apply.
//! Replay uses blob bytes throughout and never mixes the two.

use atlas_core::{AtlasError, RepoPath, Result};

use crate::GitRepo;
use crate::changes::{git_err, local, oid_bytes};

/// The kind of a tree entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileMode {
    Regular,
    Executable,
    Symlink,
    /// A submodule: `blob` holds the recorded commit and `size` is 0.
    Submodule,
}

/// One entry of a commit's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeFile {
    /// Relative to the opened folder.
    pub path: RepoPath,
    pub blob: [u8; 20],
    /// Stored size in bytes, read from the object header.
    pub size: u64,
    pub mode: FileMode,
}

/// Every file, symbolic link and submodule in the tree of `commit` under
/// the opened folder, sorted by path. Sizes come from object headers; no
/// blob content is read.
pub fn list_tree(repo: &GitRepo, commit: [u8; 20]) -> Result<Vec<TreeFile>> {
    let local = local(repo);
    let tree = local
        .find_commit(gix::ObjectId::from(commit))
        .map_err(|e| git_err("reading a commit", e))?
        .tree()
        .map_err(|e| git_err("reading a commit tree", e))?;
    let mut recorder = gix::traverse::tree::Recorder::default();
    tree.traverse()
        .breadthfirst(&mut recorder)
        .map_err(|e| git_err("listing a tree", e))?;
    let mut out = Vec::new();
    for entry in recorder.records {
        use gix::object::tree::EntryKind as K;
        let mode = match entry.mode.kind() {
            K::Blob => FileMode::Regular,
            K::BlobExecutable => FileMode::Executable,
            K::Link => FileMode::Symlink,
            K::Commit => FileMode::Submodule,
            K::Tree => continue,
        };
        let Some(path) = repo.scoped(entry.filepath.as_slice()) else {
            continue;
        };
        let size = if mode == FileMode::Submodule {
            0
        } else {
            local
                .find_header(entry.oid)
                .map_err(|e| git_err("reading an object header", e))?
                .size()
        };
        out.push(TreeFile {
            path,
            blob: oid_bytes(&entry.oid)?,
            size,
            mode,
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// The stored bytes of `blob`, replacing what `out` held. An object that
/// is not a blob is an error.
pub fn read_blob(repo: &GitRepo, blob: [u8; 20], out: &mut Vec<u8>) -> Result<()> {
    let local = repo.inner.to_thread_local();
    let object = local
        .find_object(gix::ObjectId::from(blob))
        .map_err(|e| git_err("reading a blob", e))?;
    if object.kind != gix::object::Kind::Blob {
        return Err(AtlasError::Git(format!(
            "not a blob: the object is a {}",
            object.kind
        )));
    }
    out.clear();
    out.extend_from_slice(&object.data);
    Ok(())
}
