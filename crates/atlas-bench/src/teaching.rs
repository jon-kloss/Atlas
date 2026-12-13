//! The teaching task kit check (#365, decisions 0039 and 0040, research
//! `docs/research/teaching-big-picture.md` section 5).
//!
//! The kit lives in `docs/reports/teaching/`, beside the M1 findability kit
//! and not inside it, so the M1 kit and `gate --milestone m1` are untouched:
//!
//! - `tasks.toml`: the time limits, the matched pairs of repositories, one
//!   task set per test repository (five tasks, one of each [`TaskKind`], with
//!   their answer keys) and the counterbalanced order for slots P1 to P5.
//! - `sheets/P1.md` to `P5.md`: the printed sheets. Each carries one `Order:`
//!   line that must match its slot, and every prompt it may need.
//! - `results/P1.toml` to `P5.toml`: one file per participant.
//!   `results/TEMPLATE.toml` is the blank form and is skipped.
//!
//! Every answer key item cites the file it came from (`source`) and a line
//! of it (`quote`). Given the folder the test repositories were fetched to,
//! [`check`] confirms every source, quote, key path and symbol at the pinned
//! commit, by plain text search in git objects (never by running anything).
//!
//! There is no pass rule (decision 0040): the check validates the files and
//! counts what was recorded, nothing more. Results hold participant numbers
//! only, never names (decision 0015).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use serde::Deserialize;

use crate::findability::{Problems, SLOTS, contains_word, is_date, parse_commit, pins};

/// The only schema version this check reads.
pub const SCHEMA: u32 = 1;

/// Longest quote a key may cite: a line or less, never text at length.
pub const MAX_QUOTE: usize = 160;

/// The five kinds of teaching task, in the order they are run in a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TaskKind {
    Explain,
    FrontDoor,
    WhereToChange,
    Predict,
    Recall,
}

impl TaskKind {
    pub const ALL: [TaskKind; 5] = [
        TaskKind::Explain,
        TaskKind::FrontDoor,
        TaskKind::WhereToChange,
        TaskKind::Recall,
        TaskKind::Predict,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            TaskKind::Explain => "explain",
            TaskKind::FrontDoor => "front-door",
            TaskKind::WhereToChange => "where-to-change",
            TaskKind::Predict => "predict",
            TaskKind::Recall => "recall",
        }
    }
}

impl fmt::Display for TaskKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Atlas, or the control: the participant's editor and the README.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Condition {
    Atlas,
    Control,
}

impl Condition {
    pub fn as_str(self) -> &'static str {
        match self {
            Condition::Atlas => "atlas",
            Condition::Control => "control",
        }
    }

    /// As printed on the sheets.
    pub fn label(self) -> &'static str {
        match self {
            Condition::Atlas => "with Atlas",
            Condition::Control => "with the editor and README",
        }
    }
}

impl fmt::Display for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `tasks.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tasks {
    pub schema: u32,
    pub limits: Limits,
    #[serde(rename = "pair")]
    pub pairs: Vec<Pair>,
    #[serde(rename = "set")]
    pub sets: Vec<TaskSet>,
    #[serde(rename = "slot")]
    pub slots: Vec<Slot>,
}

/// Seconds.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Limits {
    /// The most a participant may look before the first task.
    pub orientation: u32,
    pub explain: u32,
    pub front_door: u32,
    pub where_to_change: u32,
    pub predict: u32,
    pub recall: u32,
}

impl Limits {
    pub fn of(&self, k: TaskKind) -> u32 {
        match k {
            TaskKind::Explain => self.explain,
            TaskKind::FrontDoor => self.front_door,
            TaskKind::WhereToChange => self.where_to_change,
            TaskKind::Predict => self.predict,
            TaskKind::Recall => self.recall,
        }
    }
}

/// Two matched repositories; a participant does one with Atlas and the
/// other with the control.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub id: String,
    /// Two set ids. The substitute pair's sets stand in position by position.
    pub sets: Vec<String>,
    /// The pair used instead for a participant who has worked in either
    /// repository of this one.
    pub substitute: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct TaskSet {
    pub id: String,
    /// Name in `testdata/repos.toml`.
    pub repo: String,
    /// Must equal the pin in `testdata/repos.toml`.
    pub commit: String,
    /// The main parts: the key for `explain` and the boxes for `recall`.
    #[serde(rename = "part")]
    pub parts: Vec<Part>,
    /// The lines for `recall`: part `a` uses part `b`.
    #[serde(rename = "link")]
    pub links: Vec<Link>,
    pub explain: Prompted,
    pub front_door: Located,
    pub where_to_change: Located,
    pub predict: Predict,
    pub recall: Prompted,
}

impl TaskSet {
    pub fn prompt(&self, k: TaskKind) -> &str {
        match k {
            TaskKind::Explain => &self.explain.prompt,
            TaskKind::FrontDoor => &self.front_door.prompt,
            TaskKind::WhereToChange => &self.where_to_change.prompt,
            TaskKind::Predict => &self.predict.prompt,
            TaskKind::Recall => &self.recall.prompt,
        }
    }

    fn part_ids(&self) -> BTreeSet<&str> {
        self.parts.iter().map(|p| p.id.as_str()).collect()
    }

    fn has_link(&self, a: &str, b: &str) -> bool {
        self.links
            .iter()
            .any(|l| (l.a == a && l.b == b) || (l.a == b && l.b == a))
    }
}

/// Where an answer key item came from: a file (or, for an `absent` quote, a
/// folder) at the pinned commit and text that occurs in it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cite {
    pub source: String,
    pub quote: String,
    /// The quote is evidence by not occurring in `source` (a file, or every
    /// file under a folder).
    #[serde(default)]
    pub absent: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    /// Short id used in results.
    pub id: String,
    pub name: String,
    /// What it does, from the repository's own words.
    pub does: String,
    /// Words the facilitator credits for this part.
    pub accept: Vec<String>,
    /// Folders (or files) that make up the part.
    pub paths: Vec<String>,
    #[serde(flatten)]
    pub cite: Cite,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub a: String,
    pub b: String,
    #[serde(flatten)]
    pub cite: Cite,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prompted {
    pub prompt: String,
}

/// A task answered by showing a file or folder.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Located {
    pub prompt: String,
    #[serde(rename = "answer")]
    pub answers: Vec<KeyPath>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyPath {
    pub path: String,
    /// For a front door: the function the file starts with.
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(flatten)]
    pub cite: Cite,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Predict {
    pub prompt: String,
    /// `yes` or `no`.
    pub answer: String,
    pub evidence: Vec<Cite>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub participant: String,
    pub pair: String,
    /// The two blocks in the order they are run.
    pub order: Vec<Block>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub set: String,
    pub condition: Condition,
}

/// `results/Pn.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Results {
    pub participant: String,
    /// The machine Atlas ran on, by its label (decision 0015).
    pub host_label: String,
    pub atlas_commit: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// Task repositories the participant has worked in.
    #[serde(default)]
    pub familiar_with: Vec<String>,
    /// Languages of the task repositories the participant knows (recorded).
    #[serde(default)]
    pub knows_languages: Vec<String>,
    /// The pair run: the slot's, or its substitute for a participant who has
    /// worked in one of its repositories. Lets results be read per pair.
    pub pair: String,
    #[serde(default, rename = "block")]
    pub blocks: Vec<BlockResult>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockResult {
    pub set: String,
    pub condition: Condition,
    /// `on` or `off`: whether an AI assistant was available.
    pub ai: String,
    /// `taken` or `skipped` with Atlas; `none` in the control.
    pub tour: String,
    /// Seconds spent looking before the first task.
    pub orientation_seconds: u32,
    /// Part ids the facilitator credited in the written answer.
    pub explain_parts: Vec<String>,
    /// The file shown, relative to the repository root; empty when none
    /// within the limit.
    pub front_door_answer: String,
    pub front_door_seconds: u32,
    /// The folder (or a file in it) named; empty when none within the limit.
    pub where_to_change_answer: String,
    pub where_to_change_seconds: u32,
    /// `yes`, `no`, or empty when none within the limit.
    pub predict_answer: String,
    pub predict_seconds: u32,
    /// Part ids drawn as boxes.
    pub recall_parts: Vec<String>,
    /// Lines drawn, as pairs of part ids.
    pub recall_links: Vec<Vec<String>>,
    /// With Atlas only, as information and never scored: pairs of boxes
    /// the participant placed next to each other (did the geography stick).
    /// Empty in the control.
    #[serde(default)]
    pub recall_neighbours: Vec<Vec<String>>,
    #[serde(default)]
    pub note: String,
}

/// What one block scored, computed from the key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockScore {
    pub set: String,
    pub explain_parts: usize,
    pub key_parts: usize,
    pub front_door: bool,
    pub where_to_change: bool,
    pub predict: bool,
    pub recall_parts: usize,
    pub recall_links: usize,
    pub key_links: usize,
    /// Neighbouring boxes recorded (Atlas only, information, not scored).
    pub recall_neighbours: usize,
}

/// What a successful check found.
#[derive(Debug, Default)]
pub struct Summary {
    pub sets: usize,
    /// Answer key items with a citation.
    pub cited: usize,
    /// Sets checked against a fetched repository.
    pub repos_checked: Vec<String>,
    /// Participant to the score per condition.
    pub recorded: BTreeMap<String, BTreeMap<Condition, BlockScore>>,
    /// Participant to the pair run.
    pub pairs: BTreeMap<String, String>,
}

impl Summary {
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "tasks: {} sets, {} cited key items{}",
            self.sets,
            self.cited,
            if self.repos_checked.is_empty() {
                " (keys not checked against the repositories: no --repos)".to_string()
            } else {
                format!(
                    "; keys found at the pinned commits of {}",
                    self.repos_checked.join(", ")
                )
            }
        )];
        out.push(format!(
            "{} of {} participants recorded",
            self.recorded.len(),
            SLOTS.len()
        ));
        if !self.recorded.is_empty() {
            for c in [Condition::Atlas, Condition::Control] {
                let s: Vec<&BlockScore> =
                    self.recorded.values().filter_map(|m| m.get(&c)).collect();
                let n = s.len();
                let count = |f: fn(&BlockScore) -> bool| s.iter().filter(|b| f(b)).count();
                let sum = |f: fn(&BlockScore) -> usize| s.iter().map(|b| f(b)).sum::<usize>();
                out.push(format!(
                    "{c}: explain {} of {} key parts; front door {}/{n}; where to change {}/{n}; predict {}/{n}; recall {} of {} parts, {} of {} links",
                    sum(|b| b.explain_parts),
                    sum(|b| b.key_parts),
                    count(|b| b.front_door),
                    count(|b| b.where_to_change),
                    count(|b| b.predict),
                    sum(|b| b.recall_parts),
                    sum(|b| b.key_parts),
                    sum(|b| b.recall_links),
                    sum(|b| b.key_links),
                ));
            }
            let mut per_pair: BTreeMap<&str, usize> = BTreeMap::new();
            for pair in self.pairs.values() {
                *per_pair.entry(pair.as_str()).or_default() += 1;
            }
            let pairs: Vec<String> = per_pair.iter().map(|(k, n)| format!("{k} {n}")).collect();
            out.push(format!("pairs run: {}", pairs.join(", ")));
            let neighbours: usize = self
                .recorded
                .values()
                .filter_map(|m| m.get(&Condition::Atlas))
                .map(|b| b.recall_neighbours)
                .sum();
            out.push(format!(
                "atlas: {neighbours} neighbouring boxes recorded (information, not scored)"
            ));
        }
        out.push("no pass rule yet (decision 0040): recorded only".into());
        out
    }
}

/// `docs/reports/teaching` in the workspace that holds `start`.
pub fn default_dir(start: &Path) -> Option<PathBuf> {
    let m0 = crate::default_out(start);
    m0.ends_with("docs/reports/m0")
        .then(|| m0.with_file_name("teaching"))
}

/// Checks the kit in `dir`. With `repos`, also checks every answer key
/// against the repository fetched to `repos/<repo>` at the pinned commit.
pub fn check(dir: &Path, repos: Option<&Path>) -> Result<Summary> {
    let (summary, problems) = check_all(dir, repos)?;
    if problems.is_empty() {
        Ok(summary)
    } else {
        Err(Problems(problems).into())
    }
}

/// Like [`check`], but returns the problems beside the summary. An
/// unreadable `tasks.toml` is still an error.
pub fn check_all(dir: &Path, repos: Option<&Path>) -> Result<(Summary, Vec<String>)> {
    let pins = pins()?;
    let tasks_path = dir.join("tasks.toml");
    let text = std::fs::read_to_string(&tasks_path)
        .with_context(|| format!("reading {}", tasks_path.display()))?;
    let tasks: Tasks =
        toml::from_str(&text).with_context(|| format!("parsing {}", tasks_path.display()))?;
    let mut p = Vec::new();
    check_tasks(&tasks, &pins, &mut p);
    check_sheets(dir, &tasks, &mut p);
    let mut summary = Summary {
        sets: tasks.sets.len(),
        cited: tasks.sets.iter().map(|s| cites(s).len()).sum(),
        ..Summary::default()
    };
    if let Some(repos) = repos {
        for set in &tasks.sets {
            match check_repo(set, &repos.join(&set.repo)) {
                Ok(mut found) => {
                    p.append(&mut found);
                    summary.repos_checked.push(set.repo.clone());
                }
                Err(e) => p.push(format!("set {}: {e:#}", set.id)),
            }
        }
    }
    let results = dir.join("results");
    if results.is_dir() {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&results)
            .with_context(|| format!("reading {}", results.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|f| f.extension().is_some_and(|x| x == "toml"))
            .filter(|f| f.file_name().is_some_and(|n| n != "TEMPLATE.toml"))
            .collect();
        files.sort();
        for f in files {
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            match std::fs::read_to_string(&f)
                .map_err(anyhow::Error::from)
                .and_then(|t| toml::from_str::<Results>(&t).map_err(anyhow::Error::from))
            {
                Ok(r) => {
                    let before = p.len();
                    let scores = check_results(&r, &name, &tasks, &mut p);
                    if p.len() == before {
                        summary.recorded.insert(r.participant.clone(), scores);
                        summary.pairs.insert(r.participant.clone(), r.pair.clone());
                    }
                }
                Err(e) => p.push(format!("results/{name}: cannot be read: {e:#}")),
            }
        }
    }
    Ok((summary, p))
}

/// Every cited key item of a set, with where it sits in the set.
fn cites(s: &TaskSet) -> Vec<(String, &Cite)> {
    let mut v = Vec::new();
    for x in &s.parts {
        v.push((format!("part {}", x.id), &x.cite));
    }
    for x in &s.links {
        v.push((format!("link {} - {}", x.a, x.b), &x.cite));
    }
    for (k, l) in [
        (TaskKind::FrontDoor, &s.front_door),
        (TaskKind::WhereToChange, &s.where_to_change),
    ] {
        for a in &l.answers {
            v.push((format!("{k} answer {}", a.path), &a.cite));
        }
    }
    for (i, e) in s.predict.evidence.iter().enumerate() {
        v.push((format!("predict evidence {}", i + 1), e));
    }
    v
}

fn path_ok(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.ends_with('/')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

fn is_identifier(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

fn check_tasks(t: &Tasks, pins: &BTreeMap<String, String>, p: &mut Vec<String>) {
    if t.schema != SCHEMA {
        p.push(format!(
            "tasks.toml: schema {} is not {SCHEMA}, the version this check reads",
            t.schema
        ));
    }
    if !(60..=900).contains(&t.limits.orientation) {
        p.push(format!(
            "tasks.toml: limits.orientation {} is outside 60 to 900",
            t.limits.orientation
        ));
    }
    for k in TaskKind::ALL {
        let v = t.limits.of(k);
        if !(30..=900).contains(&v) {
            p.push(format!("tasks.toml: limits.{k} {v} is outside 30 to 900"));
        }
    }
    let mut set_ids = BTreeSet::new();
    let mut repos = BTreeSet::new();
    for s in &t.sets {
        if !set_ids.insert(s.id.as_str()) {
            p.push(format!("set {}: the set id is used twice", s.id));
        }
        if !repos.insert(s.repo.as_str()) {
            p.push(format!("set {}: repository {} has two sets", s.id, s.repo));
        }
        match pins.get(&s.repo) {
            None => p.push(format!(
                "set {}: repository {} is not in testdata/repos.toml",
                s.id, s.repo
            )),
            Some(pin) if *pin != s.commit => p.push(format!(
                "set {}: commit {} is not the pin {pin} in testdata/repos.toml",
                s.id, s.commit
            )),
            Some(_) => {}
        }
        check_set(s, p);
    }
    check_pairs(t, p);
    check_slots(t, p);
}

fn check_set(s: &TaskSet, p: &mut Vec<String>) {
    let at = format!("set {}", s.id);
    for k in TaskKind::ALL {
        if s.prompt(k).trim().is_empty() {
            p.push(format!("{at}: the {k} prompt is empty"));
        }
    }
    // Parts are scored in explain and recall. A prompt must not name a part
    // that a later task scores; the order is TaskKind::ALL.
    let scored: [TaskKind; 2] = [TaskKind::Explain, TaskKind::Recall];
    for (i, k) in TaskKind::ALL.iter().enumerate() {
        let prompt = s.prompt(*k).to_lowercase();
        for later in scored {
            let j = TaskKind::ALL.iter().position(|x| *x == later).unwrap_or(0);
            if j <= i {
                continue;
            }
            for x in &s.parts {
                let id = x.id.to_lowercase();
                let tail = id.rsplit('/').next().unwrap_or(&id);
                if !id.is_empty() && (contains_word(&prompt, &id) || contains_word(&prompt, tail)) {
                    p.push(format!(
                        "{at}: the {k} prompt names part {}, which {later} scores later",
                        x.id
                    ));
                }
            }
        }
    }
    if !(4..=8).contains(&s.parts.len()) {
        p.push(format!(
            "{at}: the key needs 4 to 8 main parts, has {}",
            s.parts.len()
        ));
    }
    let mut ids = BTreeSet::new();
    for x in &s.parts {
        let here = format!("{at}: part {}", x.id);
        if !is_identifier(&x.id) {
            p.push(format!("{here}: the id is not a plain identifier"));
        }
        if !ids.insert(x.id.as_str()) {
            p.push(format!("{here}: the id is used twice"));
        }
        if x.name.trim().is_empty() || x.does.trim().is_empty() {
            p.push(format!("{here}: needs a name and what it does"));
        }
        if x.accept.is_empty() || x.accept.iter().any(|w| w.trim().is_empty()) {
            p.push(format!("{here}: needs words the facilitator accepts"));
        }
        if x.paths.is_empty() {
            p.push(format!("{here}: needs at least one path"));
        }
        for path in &x.paths {
            if !path_ok(path) {
                p.push(format!("{here}: path {path:?} must be relative, '/' separated, with no '.' or '..' parts"));
            }
        }
    }
    if s.links.is_empty() {
        p.push(format!("{at}: the recall key needs at least one link"));
    }
    let mut pairs = BTreeSet::new();
    for l in &s.links {
        let here = format!("{at}: link {} - {}", l.a, l.b);
        for end in [&l.a, &l.b] {
            if !ids.contains(end.as_str()) {
                p.push(format!("{here}: {end} is not a part of this set"));
            }
        }
        if l.a == l.b {
            p.push(format!("{here}: a part cannot link to itself"));
        }
        let key = if l.a <= l.b {
            (l.a.as_str(), l.b.as_str())
        } else {
            (l.b.as_str(), l.a.as_str())
        };
        if !pairs.insert(key) {
            p.push(format!("{here}: the two parts are linked twice"));
        }
    }
    for (k, l) in [
        (TaskKind::FrontDoor, &s.front_door),
        (TaskKind::WhereToChange, &s.where_to_change),
    ] {
        if l.answers.is_empty() {
            p.push(format!("{at}: the {k} key has no answer"));
        }
        for a in &l.answers {
            let here = format!("{at}: {k} answer {}", a.path);
            if !path_ok(&a.path) {
                p.push(format!(
                    "{here}: the path must be relative, '/' separated, with no '.' or '..' parts"
                ));
            }
            // A light check: the answer's last path part, or a file's name
            // without its extension, must not be in the prompt as a word.
            let b = base(&a.path);
            let stem = b.rsplit_once('.').map_or(b, |(s, _)| s);
            let prompt = l.prompt.to_lowercase();
            for w in [b, stem] {
                if !w.is_empty() && contains_word(&prompt, &w.to_lowercase()) {
                    p.push(format!("{here}: the prompt gives away {w:?}"));
                    break;
                }
            }
            match (&a.symbol, k) {
                (Some(sym), TaskKind::FrontDoor) => {
                    if !is_identifier(sym) {
                        p.push(format!("{here}: symbol {sym:?} is not a plain identifier"));
                    }
                }
                (Some(_), _) => p.push(format!("{here}: only a front door answer has a symbol")),
                (None, _) => {}
            }
        }
    }
    match s.predict.answer.as_str() {
        "yes" => {
            if !s.predict.evidence.iter().any(|e| !e.absent) {
                p.push(format!(
                    "{at}: a yes for predict needs one quote that is present"
                ));
            }
        }
        "no" => {
            if !s.predict.evidence.iter().any(|e| e.absent) {
                p.push(format!(
                    "{at}: a no for predict needs one quote that is absent"
                ));
            }
        }
        other => p.push(format!(
            "{at}: the predict answer {other:?} is not \"yes\" or \"no\""
        )),
    }
    for (what, c) in cites(s) {
        let here = format!("{at}: {what}");
        if !path_ok(&c.source) {
            p.push(format!(
                "{here}: source {:?} must be a file in the repository, relative and '/' separated",
                c.source
            ));
        }
        if c.quote.trim().is_empty() {
            p.push(format!("{here}: the quote is empty"));
        }
        if c.quote.contains('\n') || c.quote.chars().count() > MAX_QUOTE {
            p.push(format!(
                "{here}: the quote must be one line of at most {MAX_QUOTE} characters"
            ));
        }
    }
}

fn check_pairs(t: &Tasks, p: &mut Vec<String>) {
    let mut ids = BTreeSet::new();
    let mut used: BTreeMap<&str, usize> = BTreeMap::new();
    for pr in &t.pairs {
        let at = format!("pair {}", pr.id);
        if !ids.insert(pr.id.as_str()) {
            p.push(format!("{at}: the pair id is used twice"));
        }
        if pr.sets.len() != 2 || pr.sets[0] == pr.sets[1] {
            p.push(format!("{at}: needs two different sets, has {:?}", pr.sets));
        }
        for s in &pr.sets {
            if !t.sets.iter().any(|x| &x.id == s) {
                p.push(format!("{at}: {s} is not a set"));
            }
            *used.entry(s.as_str()).or_default() += 1;
        }
    }
    for pr in &t.pairs {
        if pr.substitute == pr.id {
            p.push(format!("pair {}: it cannot substitute for itself", pr.id));
        } else if !ids.contains(pr.substitute.as_str()) {
            p.push(format!(
                "pair {}: substitute {} is not a pair",
                pr.id, pr.substitute
            ));
        }
    }
    for s in &t.sets {
        match used.get(s.id.as_str()) {
            Some(1) => {}
            Some(n) => p.push(format!("set {}: is in {n} pairs, needs exactly 1", s.id)),
            None => p.push(format!("set {}: is in no pair", s.id)),
        }
    }
}

fn check_slots(t: &Tasks, p: &mut Vec<String>) {
    let mut seen = BTreeSet::new();
    let mut first: BTreeMap<Condition, usize> = BTreeMap::new();
    let mut runs: BTreeSet<(&str, Condition)> = BTreeSet::new();
    for s in &t.slots {
        let at = format!("slot {}", s.participant);
        if !SLOTS.contains(&s.participant.as_str()) {
            p.push(format!("{at}: not one of P1 to P5"));
        }
        if !seen.insert(s.participant.as_str()) {
            p.push(format!("{at}: listed twice"));
        }
        let Some(pair) = t.pairs.iter().find(|x| x.id == s.pair) else {
            p.push(format!("{at}: pair {} is not a pair", s.pair));
            continue;
        };
        if s.order.len() != 2 {
            p.push(format!("{at}: needs two blocks, has {}", s.order.len()));
            continue;
        }
        let (a, b) = (&s.order[0], &s.order[1]);
        if a.condition == b.condition {
            p.push(format!("{at}: both blocks are {}", a.condition));
        }
        if a.set == b.set {
            p.push(format!("{at}: both blocks use set {}", a.set));
        }
        for blk in [a, b] {
            if !pair.sets.contains(&blk.set) {
                p.push(format!("{at}: set {} is not in pair {}", blk.set, pair.id));
            }
            runs.insert((blk.set.as_str(), blk.condition));
        }
        *first.entry(a.condition).or_default() += 1;
    }
    for slot in SLOTS {
        if !seen.contains(slot) {
            p.push(format!("tasks.toml: slot {slot} is missing"));
        }
    }
    for c in [Condition::Atlas, Condition::Control] {
        let n = first.get(&c).copied().unwrap_or(0);
        if n < 2 {
            p.push(format!(
                "tasks.toml: {c} goes first for {n} participant(s); counterbalancing needs at least 2"
            ));
        }
    }
    let slot_pairs: BTreeSet<&str> = t.slots.iter().map(|s| s.pair.as_str()).collect();
    for pr in t
        .pairs
        .iter()
        .filter(|x| slot_pairs.contains(x.id.as_str()))
    {
        for set in &pr.sets {
            for c in [Condition::Atlas, Condition::Control] {
                if !runs.contains(&(set.as_str(), c)) {
                    p.push(format!(
                        "tasks.toml: set {set} is never run {}; counterbalancing needs each repository in both conditions",
                        c.label()
                    ));
                }
            }
        }
    }
}

/// The line a sheet must carry for its slot.
pub fn order_line(slot: &Slot) -> String {
    let parts: Vec<String> = slot
        .order
        .iter()
        .map(|b| format!("{} {}", b.set, b.condition.label()))
        .collect();
    format!("Order: {}", parts.join(", then "))
}

fn check_sheets(dir: &Path, t: &Tasks, p: &mut Vec<String>) {
    for slot in &t.slots {
        let name = format!("sheets/{}.md", slot.participant);
        let want = order_line(slot);
        let Ok(text) = std::fs::read_to_string(dir.join(&name)) else {
            p.push(format!("{name} is missing"));
            continue;
        };
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("Order:"))
            .collect();
        if lines != [want.as_str()] {
            p.push(format!(
                "{name}: needs exactly one line {want:?} to match tasks.toml, has {lines:?}"
            ));
        }
        // Every prompt the sheet may need: its pair's sets and the
        // substitute pair's.
        let mut needed: Vec<&str> = Vec::new();
        if let Some(pair) = t.pairs.iter().find(|x| x.id == slot.pair) {
            needed.extend(pair.sets.iter().map(String::as_str));
            if let Some(sub) = t.pairs.iter().find(|x| x.id == pair.substitute) {
                needed.extend(sub.sets.iter().map(String::as_str));
            }
        }
        for id in needed {
            let Some(set) = t.sets.iter().find(|s| s.id == id) else {
                continue;
            };
            let mut last = 0;
            for k in TaskKind::ALL {
                match text.find(set.prompt(k)) {
                    None => p.push(format!(
                        "{name}: the {k} prompt of set {id} differs from tasks.toml"
                    )),
                    Some(at) => {
                        if at < last {
                            p.push(format!(
                                "{name}: the {k} prompt of set {id} is out of order; tasks run in the order of the README"
                            ));
                        }
                        last = last.max(at);
                    }
                }
            }
        }
    }
}

/// The pair run and the set and condition of each block.
type Expected<'a> = (&'a str, Vec<(&'a TaskSet, Condition)>);

/// The set each block of `slot` must use for a participant familiar with
/// `familiar`: the slot's, or the substitute pair's at the same position.
fn expected_sets<'a>(
    t: &'a Tasks,
    slot: &Slot,
    familiar: &[String],
) -> std::result::Result<Expected<'a>, String> {
    let pair = t
        .pairs
        .iter()
        .find(|x| x.id == slot.pair)
        .ok_or_else(|| format!("pair {} is not a pair", slot.pair))?;
    let knows = |pr: &Pair| {
        pr.sets.iter().any(|id| {
            t.sets
                .iter()
                .any(|s| &s.id == id && familiar.contains(&s.repo))
        })
    };
    let use_pair = if knows(pair) {
        let sub = t
            .pairs
            .iter()
            .find(|x| x.id == pair.substitute)
            .ok_or_else(|| format!("substitute pair {} is not a pair", pair.substitute))?;
        if knows(sub) {
            return Err(format!(
                "the participant has worked in a repository of pair {} and of its substitute {}; this slot cannot be run with them",
                pair.id, sub.id
            ));
        }
        sub
    } else {
        pair
    };
    let mut out = Vec::new();
    for blk in &slot.order {
        let pos = pair
            .sets
            .iter()
            .position(|s| *s == blk.set)
            .ok_or_else(|| format!("set {} is not in pair {}", blk.set, pair.id))?;
        let id = use_pair
            .sets
            .get(pos)
            .ok_or_else(|| format!("pair {} has no set at position {}", use_pair.id, pos + 1))?;
        let set = t
            .sets
            .iter()
            .find(|s| &s.id == id)
            .ok_or_else(|| format!("{id} is not a set"))?;
        out.push((set, blk.condition));
    }
    Ok((use_pair.id.as_str(), out))
}

fn check_results(
    r: &Results,
    file: &str,
    t: &Tasks,
    p: &mut Vec<String>,
) -> BTreeMap<Condition, BlockScore> {
    let at = format!("results/{file}");
    let mut scores = BTreeMap::new();
    if !SLOTS.contains(&r.participant.as_str()) {
        p.push(format!(
            "{at}: participant {:?} is not one of P1 to P5 (participant numbers only, never names)",
            r.participant
        ));
        return scores;
    }
    if file != format!("{}.toml", r.participant) {
        p.push(format!(
            "{at}: the file for participant {} must be named {}.toml",
            r.participant, r.participant
        ));
    }
    if let Err(e) = crate::validate_host_label(&r.host_label) {
        p.push(format!("{at}: {e}"));
    }
    if r.atlas_commit.bytes().all(|b| b == b'0')
        || !(7..=40).contains(&r.atlas_commit.len())
        || !r
            .atlas_commit
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        p.push(format!(
            "{at}: atlas_commit {:?} is not a commit id (7 to 40 lowercase hex digits)",
            r.atlas_commit
        ));
    }
    if !is_date(&r.date) {
        p.push(format!("{at}: date {:?} is not YYYY-MM-DD", r.date));
    }
    if r.knows_languages.iter().any(|l| looks_like_email(l)) {
        p.push(format!(
            "{at}: knows_languages holds something shaped like an e-mail address; remove it"
        ));
    }
    for repo in &r.familiar_with {
        if !t.sets.iter().any(|s| &s.repo == repo) {
            p.push(format!(
                "{at}: familiar_with names {repo:?}, which is not a task repository"
            ));
        }
    }
    let Some(slot) = t.slots.iter().find(|s| s.participant == r.participant) else {
        p.push(format!("{at}: tasks.toml has no slot {}", r.participant));
        return scores;
    };
    let expect = match expected_sets(t, slot, &r.familiar_with) {
        Ok((pair, e)) => {
            if r.pair != pair {
                p.push(format!(
                    "{at}: pair {:?} is not the pair run, {pair:?} (the sheet's, or its substitute)",
                    r.pair
                ));
            }
            e
        }
        Err(e) => {
            p.push(format!("{at}: {e}"));
            return scores;
        }
    };
    if r.blocks.len() != expect.len() {
        p.push(format!(
            "{at}: needs {} blocks, as on the sheet, has {}",
            expect.len(),
            r.blocks.len()
        ));
    }
    for (i, (b, (set, cond))) in r.blocks.iter().zip(&expect).enumerate() {
        let here = format!("{at}: block {} ({})", i + 1, b.set);
        if b.set != set.id || b.condition != *cond {
            p.push(format!(
                "{here}: the sheet runs set {} {} in this block, not {} {}",
                set.id,
                cond.label(),
                b.set,
                b.condition.label()
            ));
            continue;
        }
        scores.insert(*cond, check_block(b, set, &t.limits, &here, p));
    }
    scores
}

/// A line or neighbour pair must be exactly two part ids.
fn two_ids<'a>(
    pair: &'a [String],
    what: &str,
    at: &str,
    p: &mut Vec<String>,
) -> Option<(&'a String, &'a String)> {
    if let [x, y] = pair {
        Some((x, y))
    } else {
        p.push(format!(
            "{at}: {what} has an entry with {} part ids; each must be exactly two",
            pair.len()
        ));
        None
    }
}

/// True when `s` holds something shaped like an e-mail address. Light on
/// purpose: a local part, `@`, then a dotted domain. Names cannot be found
/// mechanically.
pub fn looks_like_email(s: &str) -> bool {
    let local = |c: char| c.is_ascii_alphanumeric() || "._%+-".contains(c);
    s.match_indices('@').any(|(i, _)| {
        let before = s[..i].chars().next_back().is_some_and(local);
        let dom: String = s[i + 1..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '.')
            .collect();
        let dom = dom.trim_end_matches(['.', '-']).to_string();
        let mut parts = dom.split('.');
        let first = parts.next().unwrap_or("");
        before
            && !first.is_empty()
            && parts.clone().count() >= 1
            && parts.all(|x| !x.is_empty())
            && dom
                .rsplit('.')
                .next()
                .is_some_and(|t| t.len() >= 2 && t.chars().all(|c| c.is_ascii_alphabetic()))
    })
}

fn check_block(
    b: &BlockResult,
    set: &TaskSet,
    limits: &Limits,
    at: &str,
    p: &mut Vec<String>,
) -> BlockScore {
    if b.ai != "on" && b.ai != "off" {
        p.push(format!("{at}: ai {:?} is not \"on\" or \"off\"", b.ai));
    }
    let tours: &[&str] = match b.condition {
        Condition::Atlas => &["taken", "skipped", "not available"],
        Condition::Control => &["none"],
    };
    if !tours.contains(&b.tour.as_str()) {
        p.push(format!(
            "{at}: tour {:?} must be one of {tours:?} {}",
            b.tour,
            b.condition.label()
        ));
    }
    if b.orientation_seconds == 0 || b.orientation_seconds > limits.orientation {
        p.push(format!(
            "{at}: orientation_seconds {} is outside 1 to the limit {}",
            b.orientation_seconds, limits.orientation
        ));
    }
    if [&b.note, &b.front_door_answer, &b.where_to_change_answer]
        .iter()
        .any(|x| looks_like_email(x))
    {
        p.push(format!(
            "{at}: note holds something shaped like an e-mail address; remove it (participant numbers only)"
        ));
    }
    let ids = set.part_ids();
    let parts = |what: &str, list: &[String], p: &mut Vec<String>| -> usize {
        let mut seen = BTreeSet::new();
        for x in list {
            if !ids.contains(x.as_str()) {
                p.push(format!(
                    "{at}: {what} names {x:?}, which is not a part in the key of set {}",
                    set.id
                ));
            } else if !seen.insert(x.as_str()) {
                p.push(format!("{at}: {what} names {x:?} twice"));
            }
        }
        seen.len()
    };
    let explain_parts = parts("explain_parts", &b.explain_parts, p);
    let recall_parts = parts("recall_parts", &b.recall_parts, p);
    let mut drawn = BTreeSet::new();
    let mut recall_links = 0;
    for pair in &b.recall_links {
        let Some((x, y)) = two_ids(pair, "recall_links", at, p) else {
            continue;
        };
        for end in [x, y] {
            if !b.recall_parts.contains(end) {
                p.push(format!(
                    "{at}: recall_links has {x} - {y}, but {end} is not in recall_parts"
                ));
            }
        }
        let key = if x <= y { (x, y) } else { (y, x) };
        if x == y || !drawn.insert(key) {
            p.push(format!(
                "{at}: recall_links has {x} - {y} twice or to itself"
            ));
        } else if set.has_link(x, y) {
            recall_links += 1;
        }
    }
    let mut neighbours = BTreeSet::new();
    if b.condition == Condition::Control && !b.recall_neighbours.is_empty() {
        p.push(format!(
            "{at}: recall_neighbours is recorded with Atlas only; leave it empty in the control"
        ));
    }
    for pair in &b.recall_neighbours {
        let Some((x, y)) = two_ids(pair, "recall_neighbours", at, p) else {
            continue;
        };
        for end in [x, y] {
            if !b.recall_parts.contains(end) {
                p.push(format!(
                    "{at}: recall_neighbours has {x} - {y}, but {end} is not in recall_parts"
                ));
            }
        }
        let key = if x <= y { (x, y) } else { (y, x) };
        if x == y || !neighbours.insert(key) {
            p.push(format!(
                "{at}: recall_neighbours has {x} - {y} twice or to itself"
            ));
        }
    }
    let timed = |k: TaskKind, answer: &str, seconds: u32, p: &mut Vec<String>| {
        let limit = limits.of(k);
        if seconds == 0 || seconds > limit {
            p.push(format!(
                "{at}: {k} seconds {seconds} is outside 1 to the limit {limit}"
            ));
        }
        if answer.is_empty() && seconds != limit {
            p.push(format!(
                "{at}: {k} has no answer, so its seconds must be the limit {limit}, not {seconds}"
            ));
        }
    };
    timed(
        TaskKind::FrontDoor,
        &b.front_door_answer,
        b.front_door_seconds,
        p,
    );
    timed(
        TaskKind::WhereToChange,
        &b.where_to_change_answer,
        b.where_to_change_seconds,
        p,
    );
    timed(TaskKind::Predict, &b.predict_answer, b.predict_seconds, p);
    for (k, a) in [
        (TaskKind::FrontDoor, &b.front_door_answer),
        (TaskKind::WhereToChange, &b.where_to_change_answer),
    ] {
        if !a.is_empty() && !path_ok(a) {
            p.push(format!(
                "{at}: {k} answer {a:?} must be a path relative to the repository root, '/' separated"
            ));
        }
    }
    if !["yes", "no", ""].contains(&b.predict_answer.as_str()) {
        p.push(format!(
            "{at}: predict_answer {:?} is not \"yes\", \"no\" or empty",
            b.predict_answer
        ));
    }
    let front_door = set
        .front_door
        .answers
        .iter()
        .any(|k| k.path == b.front_door_answer);
    let where_to_change = set.where_to_change.answers.iter().any(|k| {
        b.where_to_change_answer == k.path
            || b.where_to_change_answer
                .strip_prefix(&k.path)
                .is_some_and(|rest| rest.starts_with('/'))
    });
    BlockScore {
        set: set.id.clone(),
        explain_parts,
        key_parts: set.parts.len(),
        front_door,
        where_to_change,
        predict: !b.predict_answer.is_empty() && b.predict_answer == set.predict.answer,
        recall_parts,
        recall_links,
        key_links: set.links.len(),
        recall_neighbours: neighbours.len(),
    }
}

/// Checks a set's answer keys against the repository at `root` (problems
/// returned, one per line; `Err` when the repository or commit is missing),
/// reading the pinned commit from git objects (the work tree is not used).
pub fn check_repo(set: &TaskSet, root: &Path) -> Result<Vec<String>> {
    let repo = atlas_git::open(root)
        .map_err(|e| anyhow!("{e}"))?
        .ok_or_else(|| {
            anyhow!(
                "no git repository at {}; fetch it with atlas-testrepos fetch {}",
                root.display(),
                set.repo
            )
        })?;
    let commit = parse_commit(&set.commit)?;
    let listing = atlas_git::list_tree(&repo, commit).map_err(|e| {
        anyhow!(
            "commit {} is not in {}: {e}; fetch it with atlas-testrepos fetch {}",
            set.commit,
            root.display(),
            set.repo
        )
    })?;
    let files: BTreeMap<String, [u8; 20]> = listing
        .iter()
        .map(|f| {
            (
                String::from_utf8_lossy(f.path.as_bytes()).into_owned(),
                f.blob,
            )
        })
        .collect();
    let is_folder = |path: &str| {
        let prefix = format!("{path}/");
        files
            .range(prefix.clone()..)
            .next()
            .is_some_and(|(x, _)| x.starts_with(&prefix))
    };
    // A blob that cannot be read is a problem of its item, not of the set:
    // the other items are still checked.
    let read = |blob: [u8; 20], here: &str, path: &str, p: &mut Vec<String>| -> Option<String> {
        let mut buf = Vec::new();
        match atlas_git::read_blob(&repo, blob, &mut buf) {
            Ok(()) => Some(String::from_utf8_lossy(&buf).into_owned()),
            Err(e) => {
                p.push(format!("{here}: cannot read {path}: {e}"));
                None
            }
        }
    };
    let at_commit = format!("at commit {}", set.commit);
    let mut p = Vec::new();
    for x in &set.parts {
        for path in &x.paths {
            if !files.contains_key(path) && !is_folder(path) {
                p.push(format!(
                    "set {}: part {}: no file or folder {path} {at_commit}",
                    set.id, x.id
                ));
            }
        }
    }
    for a in &set.front_door.answers {
        match files.get(&a.path) {
            None => p.push(format!(
                "set {}: front-door answer: no file {} {at_commit}",
                set.id, a.path
            )),
            Some(blob) => {
                let here = format!("set {}: front-door answer {}", set.id, a.path);
                if let Some(sym) = &a.symbol
                    && let Some(text) = read(*blob, &here, &a.path, &mut p)
                    && !contains_word(&text, sym)
                {
                    p.push(format!("{here}: the name {sym} does not occur in the file"));
                }
            }
        }
    }
    for a in &set.where_to_change.answers {
        if !is_folder(&a.path) {
            p.push(format!(
                "set {}: where-to-change answer: no folder {} {at_commit}",
                set.id, a.path
            ));
        }
    }
    for (what, c) in cites(set) {
        let here = format!("set {}: {what}", set.id);
        if let Some(blob) = files.get(&c.source) {
            let Some(text) = read(*blob, &here, &c.source, &mut p) else {
                continue;
            };
            if text.contains(&c.quote) == c.absent {
                p.push(format!(
                    "{here}: the quote {:?} {} {}",
                    c.quote,
                    if c.absent {
                        "occurs in"
                    } else {
                        "does not occur in"
                    },
                    c.source
                ));
            }
        } else if c.absent && is_folder(&c.source) {
            let prefix = format!("{}/", c.source);
            for (path, blob) in files.range(prefix.clone()..) {
                if !path.starts_with(&prefix) {
                    break;
                }
                if read(*blob, &here, path, &mut p).is_some_and(|t| t.contains(&c.quote)) {
                    p.push(format!(
                        "{here}: the quote {:?} occurs in {path}, under {}",
                        c.quote, c.source
                    ));
                }
            }
        } else {
            p.push(format!(
                "{here}: no {} {} {at_commit}",
                if c.absent { "file or folder" } else { "file" },
                c.source
            ));
        }
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_lines() {
        let s = Slot {
            participant: "P1".into(),
            pair: "rust".into(),
            order: vec![
                Block {
                    set: "ripgrep".into(),
                    condition: Condition::Atlas,
                },
                Block {
                    set: "tokio".into(),
                    condition: Condition::Control,
                },
            ],
        };
        assert_eq!(
            order_line(&s),
            "Order: ripgrep with Atlas, then tokio with the editor and README"
        );
    }

    #[test]
    fn paths() {
        assert!(path_ok("crates/core"));
        assert!(!path_ok("/crates"));
        assert!(!path_ok("crates/"));
        assert!(!path_ok("a/../b"));
        assert!(!path_ok(""));
    }
}
