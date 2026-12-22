//! Self-run findability (#643). Share the pinned prompts and order with M1,
//! never its results or verdict. Only six timed observations complete a slot.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use super::{Mode, Problems, SLOTS, Slot, TaskSet, Tasks};

const TASKS: &str = include_str!("../../../../docs/reports/m1/findability/tasks.toml");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    participant: String,
    developer: bool,
    preflight: bool,
    familiar_with: Vec<String>,
    knows_languages: Vec<String>,
    atlas_commit: String,
    date: String,
    attempt: Vec<Attempt>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attempt {
    mode: Mode,
    target: String,
    outcome: Outcome,
    seconds: Option<u32>,
    wrong_selections: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Found,
    Timeout,
    Skipped,
}

#[derive(Debug, Default)]
pub struct Summary {
    /// Eligible participant ID to number of skipped tasks. Absent IDs have no file.
    pub skipped: BTreeMap<String, usize>,
    pub repos_checked: bool,
}

impl Summary {
    pub fn completed(&self) -> usize {
        self.skipped.values().filter(|&&n| n == 0).count()
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "M3: {} of {} eligible participants complete (no pass rule)",
            self.completed(),
            SLOTS.len()
        )];
        if !self.repos_checked {
            lines.push("Targets not checked against repositories (no --repos)".into());
        }
        for id in SLOTS {
            match self.skipped.get(id) {
                None => lines.push(format!("{id}: missing")),
                Some(0) => lines.push(format!("{id}: complete")),
                Some(n) => lines.push(format!("{id}: incomplete ({n} skipped)")),
            }
        }
        lines
    }
}

impl Tasks {
    fn set(&self, id: &str) -> Result<&TaskSet> {
        self.sets.iter().find(|s| s.id == id).context("unknown set")
    }

    fn substitute(&self, primary: &TaskSet) -> Result<&TaskSet> {
        let id = primary.substitute.as_deref().context("no substitute")?;
        self.set(id)
    }
}

fn sheet(tasks: &Tasks, slot: &Slot) -> Result<String> {
    let mut text = format!("# {}\n\n{}\n", slot.participant, super::order_line(slot));
    for (i, block) in slot.order.iter().enumerate() {
        let primary = tasks.set(&block.set)?;
        let sub = tasks.substitute(primary)?;
        let mode = block.mode.as_str().to_uppercase();
        text.push_str(&format!("\n## Block {} in {mode}\n", i + 1));
        for set in [primary, sub] {
            let role = if set.primary { "Primary" } else { "Substitute" };
            text.push_str(&format!(
                "\n{role} **{}** at `{}`\n\n",
                set.repo, set.commit
            ));
            for (n, target) in set.targets.iter().enumerate() {
                text.push_str(&format!("{}. `{}.txt`\n", n + 1, target.id));
            }
        }
    }
    Ok(text)
}

fn check_materials(dir: &Path, tasks: &Tasks, repos: Option<&Path>) -> Result<()> {
    let packet = dir.join("participant");
    for name in ["START.md", "RESULT.toml"] {
        let text = fs::read_to_string(packet.join(name)).context(name)?;
        ensure!(!text.trim().is_empty(), "empty {name}");
    }
    for slot in &tasks.slots {
        let name = format!("{}.md", slot.participant);
        let text = fs::read_to_string(packet.join(&name)).context(name.clone())?;
        ensure!(
            text.replace("\r\n", "\n") == sheet(tasks, slot)?,
            "{name} differs from the assigned blocks or card order"
        );
    }
    for set in &tasks.sets {
        for target in &set.targets {
            let name = format!("{}.txt", target.id);
            let path = packet.join("cards").join(&name);
            let card = fs::read_to_string(path).context(name.clone())?;
            ensure!(card.trim() == target.prompt, "{name} differs from prompt");
        }
        if let Some(root) = repos {
            let problems = super::check_repo(set, &root.join(&set.repo))?;
            if !problems.is_empty() {
                return Err(Problems(problems).into());
            }
        }
    }
    Ok(())
}

fn check_session(s: &Session, tasks: &Tasks) -> Result<usize> {
    let slot = tasks
        .slots
        .iter()
        .find(|slot| slot.participant == s.participant)
        .context("participant must be P1 to P5")?;
    ensure!(
        s.developer && s.preflight,
        "eligibility or preflight failed"
    );
    ensure!(super::is_date(&s.date), "invalid date");
    let commit = super::parse_commit(&s.atlas_commit)
        .ok()
        .context("invalid commit")?;
    ensure!(commit != [0; 20], "zero commit");
    for repo in &s.familiar_with {
        tasks.set(repo).context("invalid familiar_with")?;
    }
    for language in &s.knows_languages {
        ensure!(
            matches!(language.as_str(), "Rust" | "TypeScript" | "Python"),
            "invalid knows_languages"
        );
    }
    ensure!(s.attempt.len() == 6, "expected six attempts");
    let mut skipped = 0;
    let limit = tasks.time_limit_seconds;
    let (blocks, _) = s.attempt.as_chunks::<3>();
    for (block, attempts) in slot.order.iter().zip(blocks) {
        let mut set = tasks.set(&block.set)?;
        if s.familiar_with.contains(&set.repo) {
            set = tasks.substitute(set)?;
            ensure!(
                !s.familiar_with.contains(&set.repo),
                "both repositories in a block are familiar"
            );
        }
        for (a, target) in attempts.iter().zip(&set.targets) {
            ensure!(
                a.mode == block.mode && a.target == target.id,
                "expected {} in {} in sheet order",
                target.id,
                block.mode
            );
            let valid = match a.outcome {
                Outcome::Found => a.seconds.is_some_and(|n| (1..=limit).contains(&n)),
                Outcome::Timeout => a.seconds == Some(limit),
                Outcome::Skipped => {
                    skipped += 1;
                    a.seconds.is_none()
                }
            };
            ensure!(valid, "{} has invalid seconds for outcome", target.id);
            ensure!(
                matches!(a.outcome, Outcome::Skipped) || a.wrong_selections.is_some(),
                "{} needs wrong_selections",
                target.id
            );
        }
    }
    Ok(skipped)
}

/// Validate the distribution and any returned sheets. Never fill in missing times.
pub fn check(dir: &Path, repos: Option<&Path>) -> Result<Summary> {
    let tasks: Tasks = toml::from_str(TASKS)?;
    ensure!(tasks.time_limit_seconds == 180, "M3 expects 180 seconds");
    let mut problems = Vec::new();
    super::check_tasks(&tasks, &super::pins()?, &mut problems);
    if !problems.is_empty() {
        return Err(Problems(problems).into());
    }
    check_materials(dir, &tasks, repos)?;
    let mut summary = Summary {
        repos_checked: repos.is_some(),
        ..Summary::default()
    };
    let mut builds = std::collections::BTreeSet::new();
    let results = dir.join("results");
    if results.try_exists()? {
        for entry in fs::read_dir(results)? {
            let path = entry?.path();
            if path.extension().is_none_or(|ext| ext != "toml") {
                continue;
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let text = fs::read_to_string(&path)?;
            // Parse diagnostics can include a participant's original input.
            let s: Session = toml::from_str(&text)
                .ok()
                .with_context(|| format!("invalid result format in {name}"))?;
            let skipped = check_session(&s, &tasks).with_context(|| format!("checking {name}"))?;
            let expected = format!("{}.toml", s.participant);
            ensure!(name == expected, "wrong ID in {name}");
            builds.insert(s.atlas_commit.to_ascii_lowercase());
            ensure!(builds.len() == 1, "mixed Atlas builds in results");
            summary.skipped.insert(s.participant, skipped);
        }
    }
    Ok(summary)
}
