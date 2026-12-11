//! What Atlas needs to know about a repository.

use atlas_core::{AtlasError, RepoPath, Result};

use crate::GitRepo;
use crate::repo_id::strip_credentials;

/// The state of an opened repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoInfo {
    /// The commit `HEAD` points at; `None` for a repository with no commit.
    pub head: Option<[u8; 20]>,
    /// The short name of the current branch; `None` when detached or unborn
    /// without a name.
    pub branch: Option<String>,
    pub detached: bool,
    pub shallow: bool,
    /// `core.sparseCheckout` is true.
    pub sparse: bool,
    /// The git directory belongs to a linked worktree of another checkout.
    pub linked_worktree: bool,
    /// The `origin` fetch URL with user names, passwords and tokens removed.
    pub origin: Option<String>,
    /// Submodule paths relative to the repository root, sorted.
    pub submodules: Vec<RepoPath>,
}

fn git_err(what: &str, e: impl std::fmt::Display) -> AtlasError {
    AtlasError::Git(format!("{what}: {e}"))
}

impl GitRepo {
    /// Read the repository state. Reads only; never runs anything.
    pub fn info(&self) -> Result<RepoInfo> {
        let repo = self.inner.to_thread_local();
        let head = repo.head().map_err(|e| git_err("reading HEAD", e))?;
        let detached = head.is_detached();
        let head_id = head.id().map(|id| {
            let mut out = [0u8; 20];
            out.copy_from_slice(id.as_bytes());
            out
        });
        let branch = head
            .referent_name()
            .map(|n| n.shorten().to_string())
            .filter(|_| !detached);
        let shallow = repo
            .is_shallow()
            .map_err(|e| git_err("reading shallow state", e))?;
        let sparse = repo
            .config_snapshot()
            .boolean("core.sparseCheckout")
            .unwrap_or(false);
        let linked_worktree = repo.git_dir() != repo.common_dir();
        let origin = repo
            .find_remote("origin")
            .ok()
            .and_then(|r| {
                r.url(gix::remote::Direction::Fetch)
                    .map(|u| u.to_bstring().to_string())
            })
            .map(|u| strip_credentials(&u))
            .filter(|u| !u.is_empty());
        let mut submodules = Vec::new();
        match repo.submodules() {
            Ok(Some(subs)) => {
                for sub in subs {
                    match sub.path() {
                        Ok(path) => {
                            if let Ok(p) = self.prefixed(path.as_slice()) {
                                submodules.push(p);
                            }
                        }
                        Err(e) => tracing::warn!(error = %e, "unreadable submodule path"),
                    }
                }
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "unreadable submodule configuration"),
        }
        submodules.sort();
        submodules.dedup();
        Ok(RepoInfo {
            head: head_id,
            branch,
            detached,
            shallow,
            sparse,
            linked_worktree,
            origin,
            submodules,
        })
    }
}
