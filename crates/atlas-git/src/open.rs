//! Safe opening.

use std::path::{Path, PathBuf};

use atlas_core::{AtlasError, RepoPath, Result};

/// An opened repository. Cheap to share between threads.
pub struct GitRepo {
    pub(crate) inner: gix::ThreadSafeRepository,
    /// The opened root relative to the work tree; the root itself when the
    /// opened folder is the work tree.
    pub(crate) prefix: RepoPath,
}

impl std::fmt::Debug for GitRepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitRepo")
            .field("git_dir", &self.inner.git_dir())
            .field("prefix", &self.prefix)
            .finish()
    }
}

/// The answer to "is there git here": a repository, or the reason there is
/// none.
#[derive(Debug)]
pub enum Opened {
    Repo(Box<GitRepo>),
    NoGit(String),
}

impl GitRepo {
    /// The opened root relative to the work tree (empty at the top).
    pub fn prefix(&self) -> &RepoPath {
        &self.prefix
    }

    /// A work-tree-relative path as a path relative to the opened root;
    /// `None` when it is outside the opened root or not a valid path (the
    /// latter is logged, so a file never vanishes without a trace).
    pub(crate) fn scoped(&self, work_tree_path: &[u8]) -> Option<RepoPath> {
        let full = match RepoPath::from_bytes(work_tree_path.to_vec()) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(path = %String::from_utf8_lossy(work_tree_path), error = %e, "path skipped");
                return None;
            }
        };
        if self.prefix.is_root() {
            return Some(full);
        }
        match full.as_bytes().strip_prefix(self.prefix.as_bytes()) {
            Some([b'/', rest @ ..]) => RepoPath::from_bytes(rest.to_vec()).ok(),
            _ => None,
        }
    }

    /// A work-tree-relative path as a path relative to the opened root;
    /// `Err` if it is outside the opened root.
    pub(crate) fn prefixed(&self, work_tree_path: &[u8]) -> Result<RepoPath> {
        let full = RepoPath::from_bytes(work_tree_path.to_vec())?;
        if self.prefix.is_root() {
            return Ok(full);
        }
        let p = self.prefix.as_bytes();
        match full.as_bytes().strip_prefix(p) {
            Some([b'/', rest @ ..]) => RepoPath::from_bytes(rest.to_vec()),
            _ => Err(AtlasError::Invalid("outside the opened folder".into())),
        }
    }
}

/// Open the repository at or above `root`. `Ok(None)` is the normal answer
/// for "no git here" (no repository, bare, unreadable, corrupt, SHA-256);
/// the reason is logged.
pub fn open(root: &Path) -> Result<Option<GitRepo>> {
    match open_detailed(root)? {
        Opened::Repo(r) => Ok(Some(*r)),
        Opened::NoGit(reason) => {
            tracing::info!(root = %root.display(), %reason, "no git repository");
            Ok(None)
        }
    }
}

/// Like [`open`] but gives the reason when there is no git. `Err` is only
/// for a `root` that cannot be read at all.
pub fn open_detailed(root: &Path) -> Result<Opened> {
    let root: PathBuf = root
        .canonicalize()
        .map_err(|e| AtlasError::io_at(root, &e))?;
    let found = gix::ThreadSafeRepository::discover_opts(
        &root,
        gix::discover::upwards::Options {
            cross_fs: true,
            ..Default::default()
        },
        |_, _| gix::open::Options::isolated(),
    );
    let inner = match found {
        Ok(r) => r,
        Err(e) => return Ok(Opened::NoGit(e.to_string())),
    };
    let Some(workdir) = inner.work_dir().map(Path::to_path_buf) else {
        return Ok(Opened::NoGit("bare repository".into()));
    };
    let workdir = workdir.canonicalize().unwrap_or(workdir);
    let prefix = match root.strip_prefix(&workdir) {
        Ok(rel) => RepoPath::from_rel_os(rel)?,
        Err(_) => return Ok(Opened::NoGit("folder is outside the work tree".into())),
    };
    if inner.to_thread_local().object_hash() != gix::hash::Kind::Sha1 {
        return Ok(Opened::NoGit(
            "SHA-256 repositories are not supported".into(),
        ));
    }
    let repo = GitRepo { inner, prefix };
    // Make sure HEAD and the config can be read now, so a corrupt
    // repository is "no git" and never a later error or panic.
    let local = repo.inner.to_thread_local();
    if let Err(e) = local.head() {
        return Ok(Opened::NoGit(format!("unreadable HEAD: {e}")));
    }
    Ok(Opened::Repo(Box::new(repo)))
}
