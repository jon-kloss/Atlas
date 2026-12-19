//! Proposed M3 evidence format. No product adapter or gate report depends on it.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use atlas_testrepos::manifest::Manifest;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub annotator: String,
    pub reviewer: String,
    pub pins: BTreeMap<String, String>,
    pub candidate: Vec<Candidate>,
    pub detection: Vec<Entry>,
    pub flag: Vec<Flag>,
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

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Vote {
    Yes,
    No,
}

#[derive(Clone, Debug, Deserialize)]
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

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub entry: Entry,
    pub votes: Votes,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flag {
    pub site: Site,
    pub language: String,
    pub rule: String,
    pub confidence: String,
    pub votes: Votes,
}

impl Flag {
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

    pub fn meets_targets(&self) -> bool {
        let (found, truth) = self.recall();
        let (correct, flags) = self.precision;
        truth > 0 && found * 10 >= truth * 9 && flags == 500 && correct >= 475
    }
}

fn clean(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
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
            let key = (&entry.site.repo, &entry.unit, &entry.kind, &entry.identity);
            ensure!(keys.insert(key), "duplicate identity {entry:?}");
            let site = (&entry.site, &entry.kind);
            ensure!(sites.insert(site), "duplicate entry site {entry:?}");
        }
        Ok(())
    }

    /// The small example can show counts but cannot supply final evidence.
    pub fn counts(&self) -> Result<Score<'_>> {
        ensure!(clean(&self.annotator) && clean(&self.reviewer), "blank role");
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
            let accepted = row.votes.accepted().with_context(|| entry.identity.clone())?;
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
            self.check_site(&flag.site)?;
            flag.check().with_context(|| format!("{:?}", flag.site))?;
            let key = (&flag.site, &flag.rule);
            ensure!(sites.insert(key), "duplicate flag {key:?}");
            if !flag.votes.accepted().with_context(|| format!("{key:?}"))? {
                score.false_positives.push(flag);
            }
        }
        let total = self.flag.len();
        score.precision = (total - score.false_positives.len(), total);
        Ok(score)
    }

    pub fn final_score(&self) -> Result<Score<'_>> {
        let manifest = Manifest::embedded()?;
        for (repo, commit) in &self.pins {
            let pinned = manifest.get(repo).context("unknown repository")?;
            ensure!(pinned.commit == *commit, "wrong pin for {repo}");
        }
        ensure!(self.flag.len() == 500, "expected exactly 500 flags");
        self.counts()
    }
}
