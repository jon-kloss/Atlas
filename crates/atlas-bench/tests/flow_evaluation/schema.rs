//! Proposed M3 evidence format. No product adapter or gate report depends on it.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use atlas_testrepos::manifest::Manifest;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample<F = Flag> {
    pub annotator: String,
    pub reviewer: String,
    pub pins: BTreeMap<String, String>,
    pub candidate: Vec<Candidate>,
    pub detection: Vec<Entry>,
    pub flag: Vec<F>,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub repo: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    HttpRoute,
    Command,
    EventHandler,
    ScheduledJob,
    PublicApi,
    GameLoop,
    Test,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub unit: String,
    pub kind: Kind,
    pub identity: String,
    pub site: Site,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "lowercase")]
pub enum Vote {
    Yes,
    No,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub struct Votes {
    pub first: Vote,
    pub second: Vote,
    pub decision: Option<Vote>,
    pub reason: Option<String>,
}

impl Votes {
    fn accepted(&self) -> Result<bool> {
        let split = self.first != self.second;
        ensure!(split == self.decision.is_some(), "invalid adjudication");
        let yes = self.decision.as_ref().unwrap_or(&self.first) == &Vote::Yes;
        if split || !yes {
            ensure!(self.reason.as_deref().is_some_and(clean), "missing reason");
        }
        Ok(yes)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub entry: Entry,
    pub votes: Votes,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flag {
    pub marker: Marker,
    pub votes: Votes,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub struct Marker {
    pub site: Site,
    pub language: String,
    pub rule: String,
    pub confidence: String,
}

impl Marker {
    fn check(&self) -> Result<()> {
        const LANGUAGES: &[&str] = &[
            "typescript",
            "javascript",
            "python",
            "rust",
            "go",
            "csharp",
            "java",
            "c",
            "cpp",
        ];
        ensure!(LANGUAGES.contains(&self.language.as_str()), "bad language");
        const HIGH: &[&str] = &[
            "swallowed_error",
            "crash_on_bad_input",
            "unsafe_block",
            "untested_error_path",
            "marked_debt",
            "platform_only_code",
        ];
        const MEDIUM: &[&str] = &[
            "unhandled_async",
            "no_timeout",
            "retry_without_limit",
            "panic_in_library_code",
        ];
        let confidence = if HIGH.contains(&self.rule.as_str()) {
            "high"
        } else {
            ensure!(MEDIUM.contains(&self.rule.as_str()), "unknown risk rule");
            "medium"
        };
        ensure!(self.confidence == confidence, "wrong confidence");
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct Score<'a> {
    // Found and total by kind. Keep the actual rows for follow-up.
    pub by_kind: BTreeMap<&'a Kind, (usize, usize)>,
    pub misses: Vec<&'a Entry>,
    pub extras: BTreeSet<&'a Entry>,
    pub false_positives: Vec<&'a Flag>,
    pub precision: (usize, usize),
}

impl Score<'_> {
    pub fn recall(&self) -> (usize, usize) {
        let found = self.by_kind.values().map(|counts| counts.0).sum::<usize>();
        (found, found + self.misses.len())
    }
}

fn clean(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
}

fn canonical_route(identity: &str) -> bool {
    let Some((method, path)) = identity.split_once(' ') else {
        return false;
    };
    let valid = |b: u8| b.is_ascii_uppercase() || b == b'-';
    !method.is_empty()
        && method.bytes().all(valid)
        && path.starts_with('/')
        && !path.contains(char::is_whitespace)
        && !path.contains(['{', '}', '<', '>', '[', ']'])
        && !path.split('/').any(|part| part.starts_with(':'))
}

// Compare multisets so a duplicated row in the frozen input also fails.
fn sorted<T: Ord>(rows: impl Iterator<Item = T>) -> Vec<T> {
    let mut rows: Vec<_> = rows.collect();
    rows.sort_unstable();
    rows
}

impl Sample {
    fn check_site(&self, site: &Site) -> Result<()> {
        ensure!(self.pins.contains_key(&site.repo), "undeclared repository");
        ensure!(site.line > 0 && site.column > 0, "invalid coordinates");
        ensure!(!site.path.contains(['\\', ':']), "non-portable path");
        for part in site.path.split('/') {
            ensure!(clean(part) && part != "." && part != "..", "invalid path");
        }
        Ok(())
    }

    fn check_entries<'a>(&self, entries: impl Iterator<Item = &'a Entry>) -> Result<()> {
        let mut keys = BTreeSet::new();
        let mut sites = BTreeSet::new();
        for entry in entries {
            self.check_site(&entry.site)?;
            ensure!(clean(&entry.unit) && clean(&entry.identity), "blank key");
            if entry.kind == Kind::HttpRoute {
                ensure!(canonical_route(&entry.identity), "noncanonical route");
            }
            let key = (&entry.site.repo, &entry.unit, &entry.kind, &entry.identity);
            ensure!(keys.insert(key), "duplicate identity {entry:?}");
            let site = (&entry.site, &entry.kind);
            ensure!(sites.insert(site), "duplicate entry site {entry:?}");
        }
        Ok(())
    }

    /// The small example can show counts but cannot supply final evidence.
    pub fn counts(&self) -> Result<Score<'_>> {
        ensure!(
            clean(&self.annotator) && clean(&self.reviewer),
            "blank role"
        );
        ensure!(
            !self.annotator.eq_ignore_ascii_case(&self.reviewer),
            "review must be independent"
        );
        self.check_entries(self.candidate.iter().map(|row| &row.entry))?;
        self.check_entries(self.detection.iter())?;
        let mut score = Score {
            extras: self.detection.iter().collect(),
            ..Score::default()
        };
        for row in &self.candidate {
            let entry = &row.entry;
            let accepted = row
                .votes
                .accepted()
                .with_context(|| entry.identity.clone())?;
            if !accepted {
                continue;
            }
            let counts = score.by_kind.entry(&entry.kind).or_default();
            counts.1 += 1;
            if score.extras.remove(entry) {
                counts.0 += 1;
            } else {
                score.misses.push(entry);
            }
        }
        ensure!(!score.by_kind.is_empty(), "empty truth");
        ensure!(!self.flag.is_empty(), "empty sample");
        let mut sites = BTreeSet::new();
        for flag in &self.flag {
            let marker = &flag.marker;
            let site = &marker.site;
            self.check_site(site)?;
            marker.check().with_context(|| format!("{site:?}"))?;
            let key = (site, &marker.rule);
            ensure!(sites.insert(key), "duplicate flag {key:?}");
            if !flag.votes.accepted().with_context(|| format!("{key:?}"))? {
                score.false_positives.push(flag);
            }
        }
        let total = self.flag.len();
        score.precision = (total - score.false_positives.len(), total);
        Ok(score)
    }

    /// Only this path can judge the targets. The inventory comes from the
    /// separately frozen survey and emissions, before flag review.
    pub fn final_score(&self, frozen: &Sample<Marker>) -> Result<(Score<'_>, bool)> {
        let manifest = Manifest::embedded()?;
        for (repo, commit) in &self.pins {
            let pinned = manifest.get(repo).context("unknown repository")?;
            ensure!(pinned.commit == *commit, "wrong pin for {repo}");
        }
        ensure!(self.flag.len() == 500, "expected exactly 500 flags");
        let score = self.counts()?;
        ensure!(
            self.pins == frozen.pins
                && self.annotator == frozen.annotator
                && self.reviewer == frozen.reviewer,
            "changed panel"
        );
        ensure!(
            sorted(self.candidate.iter()) == sorted(frozen.candidate.iter()),
            "changed survey"
        );
        ensure!(
            sorted(self.detection.iter()) == sorted(frozen.detection.iter()),
            "changed detections"
        );
        let markers = sorted(self.flag.iter().map(|row| &row.marker));
        ensure!(markers == sorted(frozen.flag.iter()), "changed sample");
        let (found, truth) = score.recall();
        let (correct, _) = score.precision;
        Ok((score, found * 10 >= truth * 9 && correct >= 475))
    }
}
