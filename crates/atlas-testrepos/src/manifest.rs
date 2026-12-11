//! The manifest of pinned test repositories (`testdata/repos.toml`).

use crate::repo::Depth;
use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// The manifest, embedded at build time so the tool works from any folder.
const EMBEDDED: &str = include_str!("../../../testdata/repos.toml");

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Repo {
    /// Folder name under the target directory, and the name used on the command line.
    pub name: String,
    pub url: String,
    pub tag: String,
    /// Full 40-character commit id the tag points to.
    pub commit: String,
    pub covers: String,
    /// Fetched when no name is given.
    #[serde(default)]
    pub m0: bool,
    /// Warning printed before fetching a very large repository.
    #[serde(default)]
    pub large: Option<String>,
    /// Commits of history fetched when no `--history` flag is given. Absent means depth 1.
    #[serde(default)]
    pub history: Option<u32>,
}

impl Repo {
    /// The depth to fetch: the flag if given, else the manifest default, else 1.
    /// With `all`, an explicit flag is not applied to a repository marked `large`
    /// (the note says why); naming such a repository asks for it explicitly.
    pub fn resolve_depth(&self, flag: Option<Depth>, all: bool) -> (Depth, Option<String>) {
        match flag {
            Some(_) if all && self.large.is_some() => (
                Depth::Commits(1),
                Some(
                    "--history not applied to a large repository with --all; name it to fetch history"
                        .into(),
                ),
            ),
            Some(d) => (d, None),
            None => (Depth::Commits(self.history.unwrap_or(1).max(1)), None),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct Manifest {
    #[serde(rename = "repo")]
    pub repos: Vec<Repo>,
}

impl Manifest {
    /// The manifest shipped with this tool.
    pub fn embedded() -> Result<Self> {
        Self::parse(EMBEDDED)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let manifest: Manifest = toml::from_str(text).context("parsing the manifest")?;
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        for repo in &self.repos {
            let name = &repo.name;
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                bail!("manifest: bad repository name {name:?}");
            }
            if !seen.insert(name.as_str()) {
                bail!("manifest: duplicate repository name {name:?}");
            }
            if repo.history == Some(0) {
                bail!("manifest: {name}: history must be 1 or more");
            }
            if repo.commit.len() != 40
                || !repo
                    .commit
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                bail!(
                    "manifest: {name}: commit {:?} is not a full 40-character lowercase hex id",
                    repo.commit
                );
            }
        }
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&Repo> {
        self.repos.iter().find(|r| r.name == name)
    }

    /// Resolve names from the command line. Empty `names` means the M0 set, or all with `all`.
    pub fn select(&self, names: &[String], all: bool) -> Result<Vec<&Repo>> {
        if all {
            return Ok(self.repos.iter().collect());
        }
        if names.is_empty() {
            return Ok(self.repos.iter().filter(|r| r.m0).collect());
        }
        names
            .iter()
            .map(|n| {
                self.get(n).with_context(|| {
                    format!(
                        "unknown test repository {n:?}; known: {}",
                        self.repos
                            .iter()
                            .map(|r| r.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_manifest_has_twelve_valid_repos() {
        let m = Manifest::embedded().unwrap();
        assert_eq!(m.repos.len(), 12);
        let m0: Vec<_> = m
            .select(&[], false)
            .unwrap()
            .iter()
            .map(|r| r.name.clone())
            .collect();
        assert_eq!(m0, ["ripgrep", "linux"]);
        assert_eq!(m.select(&[], true).unwrap().len(), 12);
    }

    #[test]
    fn history_defaults_and_flag() {
        let m = Manifest::embedded().unwrap();
        for n in ["excalidraw", "django", "tokio", "ripgrep"] {
            assert_eq!(m.get(n).unwrap().history, Some(2500), "{n}");
        }
        let tokio = m.get("tokio").unwrap();
        let linux = m.get("linux").unwrap();
        assert_eq!(tokio.resolve_depth(None, false).0, Depth::Commits(2500));
        assert_eq!(linux.resolve_depth(None, true).0, Depth::Commits(1));
        assert_eq!(
            tokio.resolve_depth(Some(Depth::Commits(5)), false).0,
            Depth::Commits(5)
        );
        assert_eq!(linux.resolve_depth(Some(Depth::Full), false).0, Depth::Full);
        let (d, note) = linux.resolve_depth(Some(Depth::Full), true);
        assert_eq!(d, Depth::Commits(1));
        assert!(note.is_some());
    }

    #[test]
    fn rejects_short_commit_and_duplicates() {
        let bad = r#"[[repo]]
name = "a"
url = "u"
tag = "t"
commit = "abc123"
covers = "c""#;
        assert!(
            Manifest::parse(bad)
                .unwrap_err()
                .to_string()
                .contains("40-character")
        );
        let one = r#"[[repo]]
name = "a"
url = "u"
tag = "t"
commit = "0123456789012345678901234567890123456789"
covers = "c""#;
        let dup = format!("{one}\n{one}");
        assert!(
            Manifest::parse(&dup)
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );
    }

    #[test]
    fn unknown_name_lists_known_names() {
        let m = Manifest::embedded().unwrap();
        let err = m.select(&["nope".into()], false).unwrap_err().to_string();
        assert!(err.contains("nope") && err.contains("ripgrep"));
    }
}
