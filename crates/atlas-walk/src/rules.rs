//! The one place that decides whether the walk enters or lists a path, so the
//! watcher and the walk cannot disagree.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use atlas_core::RepoConfig;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::config::{ConfigProblem, Severity};

/// Only the `.atlas` folder at the repository root is pruned; a nested one is listed.
///
/// What is pruned, on top of `.gitignore`: `.git`, the `.atlas` folder at the
/// root, `skip_dirs` at any depth and the `[index] ignore` patterns.
///
/// Patterns use gitignore syntax relative to the repository root. A negated
/// pattern (`!keep/**`) cannot re-include something `.gitignore` already
/// excluded, because the walk drops that first.
#[derive(Debug)]
pub struct WalkRules {
    root: PathBuf,
    skip_dirs: Vec<String>,
    extra: Gitignore,
}

impl WalkRules {
    /// Build the rules. A pattern that does not parse gives a problem and is
    /// left out.
    pub fn new(
        root: &Path,
        skip_dirs: &[String],
        config: &RepoConfig,
    ) -> (Self, Vec<ConfigProblem>) {
        let mut b = GitignoreBuilder::new("");
        let mut probs = Vec::new();
        for pat in &config.index.ignore {
            if let Err(e) = b.add_line(None, pat) {
                probs.push(ConfigProblem {
                    line: None,
                    severity: Severity::Problem,
                    message: format!("ignore pattern `{pat}` skipped: {e}"),
                });
            }
        }
        let extra = b.build().unwrap_or_else(|e| {
            probs.push(ConfigProblem {
                line: None,
                severity: Severity::Problem,
                message: format!("ignore patterns skipped: {e}"),
            });
            Gitignore::empty()
        });
        let rules = WalkRules {
            root: root.to_path_buf(),
            skip_dirs: skip_dirs.to_vec(),
            extra,
        };
        (rules, probs)
    }

    /// True if `rel` (relative to the root, not the root itself) is left out.
    pub fn is_pruned(&self, rel: &Path, is_dir: bool) -> bool {
        let name = rel.file_name().unwrap_or_default();
        if name == OsStr::new(".git") {
            return true;
        }
        if rel == Path::new(".atlas") {
            return true;
        }
        if is_dir && self.skip_dirs.iter().any(|d| name == OsStr::new(d)) {
            return true;
        }
        if self.extra.is_empty() {
            return false;
        }
        self.extra
            .matched_path_or_any_parents(rel, is_dir)
            .is_ignore()
    }

    /// Same as [`is_pruned`](Self::is_pruned) for a path under the root,
    /// absolute or relative.
    pub fn is_pruned_path(&self, path: &Path, is_dir: bool) -> bool {
        match path.strip_prefix(&self.root) {
            Ok(rel) if rel.as_os_str().is_empty() => false,
            Ok(rel) => self.is_pruned(rel, is_dir),
            Err(_) if path.is_relative() => self.is_pruned(path, is_dir),
            // Not under the root: only the name rules can apply.
            Err(_) => {
                let name = path.file_name().unwrap_or_default();
                name == OsStr::new(".git")
                    || (is_dir && self.skip_dirs.iter().any(|d| name == OsStr::new(d)))
            }
        }
    }
}
