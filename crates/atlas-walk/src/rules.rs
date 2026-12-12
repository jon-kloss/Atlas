//! The one place that decides whether the walk enters or lists a path, so the
//! watcher and the walk cannot disagree.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use atlas_core::RepoConfig;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::config::{ConfigProblem, Severity};

/// Why `pat` cannot be used as a pattern, or `None` if it is fine. The
/// `ignore` crate skips some bad lines without an error, so each pattern is
/// built alone and must yield a rule.
fn bad_pattern(pat: &str) -> Option<String> {
    let t = pat.trim();
    if t.is_empty() {
        return Some("empty".into());
    }
    if t.starts_with('#') {
        return Some("starts with `#`, which gitignore reads as a comment".into());
    }
    if unclosed_class(t) {
        return Some("unclosed `[` character class".into());
    }
    let mut one = GitignoreBuilder::new("");
    if let Err(e) = one.add_line(None, pat) {
        return Some(e.to_string());
    }
    match one.build() {
        Err(e) => Some(e.to_string()),
        Ok(g) if g.num_ignores() + g.num_whitelists() == 0 => {
            Some("not a valid gitignore pattern".into())
        }
        Ok(_) => None,
    }
}

/// True if an unescaped `[` has no closing `]`. Git would take it as a literal
/// `[`; Atlas reports it, as issue #213 asks, because it is nearly always a typo.
/// Write `\\[` for a literal.
fn unclosed_class(pat: &str) -> bool {
    let mut open = false;
    let mut it = pat.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => {
                it.next();
            }
            '[' if !open => open = true,
            ']' if open => open = false,
            _ => {}
        }
    }
    open
}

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
            if let Some(why) = bad_pattern(pat) {
                probs.push(ConfigProblem {
                    line: None,
                    severity: Severity::Problem,
                    message: format!("ignore pattern `{pat}` skipped: {why}"),
                });
                continue;
            }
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

    /// The rules for the same root and `skip_dirs` with `atlas.toml` read
    /// again from disk (after it changed). Problems are dropped: the walk
    /// reports them.
    pub fn reloaded(&self) -> WalkRules {
        let (config, _) = crate::config::load_config(&self.root);
        WalkRules::new(&self.root, &self.skip_dirs, &config).0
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

#[cfg(test)]
mod tests {
    use super::*;

    fn probs_for(pats: &[&str]) -> Vec<ConfigProblem> {
        let mut c = RepoConfig::default();
        c.index.ignore = pats.iter().map(|s| s.to_string()).collect();
        WalkRules::new(Path::new("/r"), &[], &c).1
    }

    #[test]
    fn invalid_patterns_are_reported_and_skipped() {
        for p in ["[", "**/[a", "!", "", "   ", "#c"] {
            let pr = probs_for(&[p]);
            assert_eq!(pr.len(), 1, "{p:?}: {pr:?}");
            assert_eq!(pr[0].severity, Severity::Problem);
            assert!(pr[0].message.contains(&format!("`{p}`")), "{pr:?}");
        }
    }

    #[test]
    fn unusual_valid_patterns_are_accepted() {
        let pr = probs_for(&["[]a]", "\\#x", "foo\\ ", "[!a]", "[a-c]*.rs", "\\[x"]);
        assert!(pr.is_empty(), "{pr:?}");
    }

    #[test]
    fn valid_patterns_still_apply_beside_bad_ones() {
        let mut c = RepoConfig::default();
        c.index.ignore = ["[", "gen/", "!", "*.log", "!keep.log"]
            .map(String::from)
            .to_vec();
        let (r, probs) = WalkRules::new(Path::new("/r"), &[], &c);
        assert_eq!(probs.len(), 2, "{probs:?}");
        assert!(r.is_pruned(Path::new("gen"), true));
        assert!(r.is_pruned(Path::new("a.log"), false));
        assert!(!r.is_pruned(Path::new("keep.log"), false));
    }
}
