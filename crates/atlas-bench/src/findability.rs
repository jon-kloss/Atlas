//! The M1 findability test kit check (#147, SDD 23.1 and 23.3).
//!
//! The kit lives in `docs/reports/m1/findability/`:
//!
//! - `tasks.toml`: the task sets (one per test repository, three targets
//!   each), the time limit and the counterbalanced order for slots P1 to P5.
//! - `sheets/P1.md` to `P5.md`: the printed sheets. Each carries one
//!   `Order:` line that must match its slot in `tasks.toml`.
//! - `results/P1.toml` to `P5.toml`: one file per participant, written after
//!   the session. `results/TEMPLATE.toml` is the blank form and is skipped.
//!
//! [`check`] validates all of it and, given the folder the test repositories
//! were fetched to, confirms every target exists at the pinned commit. The
//! symbol check is a plain text search on purpose: the kit must not depend on
//! the indexer's API.
//!
//! Results hold participant numbers only, never names (decision 0015).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;

pub mod m3;

/// Participant slots of the M1 gate.
pub const SLOTS: [&str; 5] = ["P1", "P2", "P3", "P4", "P5"];

/// The only schema version this check reads.
pub const SCHEMA: u32 = 1;

/// The two map modes every participant uses.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mode {
    #[serde(rename = "3d")]
    ThreeD,
    #[serde(rename = "2d")]
    TwoD,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::ThreeD => "3d",
            Mode::TwoD => "2d",
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a target is.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    File,
    Module,
    Symbol,
}

/// `tasks.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tasks {
    pub schema: u32,
    /// Seconds a participant has for one target.
    pub time_limit_seconds: u32,
    #[serde(rename = "set")]
    pub sets: Vec<TaskSet>,
    #[serde(rename = "slot")]
    pub slots: Vec<Slot>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskSet {
    pub id: String,
    /// Name in `testdata/repos.toml`.
    pub repo: String,
    /// Must equal the pin in `testdata/repos.toml`.
    pub commit: String,
    /// Used in the sheets; the others stand in for it.
    #[serde(default)]
    pub primary: bool,
    /// For a primary set: the set given instead to a participant who has
    /// worked in this repository.
    #[serde(default)]
    pub substitute: Option<String>,
    #[serde(rename = "target")]
    pub targets: Vec<Target>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub id: String,
    pub kind: Kind,
    /// File or folder, relative to the repository root, `/` separated.
    pub path: String,
    /// For a symbol target: the function or type name.
    #[serde(default)]
    pub symbol: Option<String>,
    /// Read aloud to the participant.
    pub prompt: String,
    /// The M1 skill the target exercises (for the facilitator, not read aloud).
    pub skill: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub participant: String,
    /// The two blocks in the order they are run.
    pub order: Vec<Block>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub set: String,
    pub mode: Mode,
}

/// `results/Pn.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Results {
    pub participant: String,
    /// The machine the session ran on, by its label (decision 0015).
    pub host_label: String,
    pub atlas_commit: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// Task repositories the participant has worked in.
    #[serde(default)]
    pub familiar_with: Vec<String>,
    /// Languages of the task repositories the participant knows (recorded,
    /// not a reason to swap).
    #[serde(default)]
    pub knows_languages: Vec<String>,
    #[serde(default, rename = "attempt")]
    pub attempts: Vec<Attempt>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    pub set: String,
    pub target: String,
    pub mode: Mode,
    pub found: bool,
    pub seconds: u32,
    #[serde(default)]
    pub wrong_selections: u32,
    #[serde(default)]
    pub note: String,
}

/// Per-participant outcome for one mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeOutcome {
    /// Targets found within the time limit, of three.
    pub found: usize,
    /// The longest time of a found target, in seconds; 0 when none was found.
    pub slowest_seconds: u32,
}

/// What a successful check found.
#[derive(Debug, Default)]
pub struct Summary {
    pub sets: usize,
    pub targets: usize,
    /// Sets checked against a fetched repository.
    pub repos_checked: Vec<String>,
    /// Participant label to outcome per mode.
    pub recorded: BTreeMap<String, BTreeMap<Mode, ModeOutcome>>,
    /// Participant label to the host label of the session.
    pub hosts: BTreeMap<String, String>,
    /// Seconds a participant has for one target.
    pub time_limit_seconds: u32,
}

impl Summary {
    /// Participants who found all three targets in `mode`.
    pub fn all_found(&self, mode: Mode) -> usize {
        self.recorded
            .values()
            .filter(|m| m.get(&mode).is_some_and(|o| o.found == 3))
            .count()
    }

    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "tasks: {} sets, {} targets{}",
            self.sets,
            self.targets,
            if self.repos_checked.is_empty() {
                " (targets not checked against the repositories: no --repos)".to_string()
            } else {
                format!(
                    "; targets found at the pinned commits of {}",
                    self.repos_checked.join(", ")
                )
            }
        )];
        out.push(format!(
            "{} of 1 required participants recorded (decision 0042)",
            usize::from(self.recorded.contains_key(SLOTS[0])),
        ));
        let extras = self.recorded.keys().filter(|k| *k != SLOTS[0]).count();
        if extras > 0 {
            out.push(format!(
                "{extras} extra participants recorded (not required)"
            ));
        }
        if !self.recorded.is_empty() {
            for mode in [Mode::ThreeD, Mode::TwoD] {
                out.push(format!(
                    "{mode}: {} of {} recorded found all three within the limit",
                    self.all_found(mode),
                    self.recorded.len()
                ));
            }
        }
        out
    }
}

/// Every problem found, one per line.
#[derive(Debug)]
pub struct Problems(pub Vec<String>);

impl fmt::Display for Problems {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{} problem(s):", self.0.len())?;
        for p in &self.0 {
            writeln!(f, "  - {p}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Problems {}

/// `docs/reports/m1/findability` in the workspace that holds `start`.
pub fn default_dir(start: &Path) -> Option<PathBuf> {
    kit_dir(start, "m1")
}

pub fn kit_dir(start: &Path, milestone: &str) -> Option<PathBuf> {
    let m0 = crate::default_out(start);
    m0.ends_with("docs/reports/m0")
        .then(|| m0.with_file_name(milestone).join("findability"))
}

/// Checks the kit in `dir`. With `repos`, also checks every target against
/// the repository fetched to `repos/<repo>` at the pinned commit.
pub fn check(dir: &Path, repos: Option<&Path>) -> Result<Summary> {
    let (summary, problems) = check_all(dir, repos)?;
    if problems.is_empty() {
        Ok(summary)
    } else {
        Err(Problems(problems).into())
    }
}

/// Like [`check`], but a problem does not discard what was read: the summary
/// holds every participant file that passed, and the problems are returned
/// beside it, one per line, each starting with the file it is about
/// (`results/P1.toml: ...`, `tasks.toml: ...`, `sheets/...`). An unreadable kit
/// folder is still an error.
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
        targets: tasks.sets.iter().map(|s| s.targets.len()).sum(),
        time_limit_seconds: tasks.time_limit_seconds,
        ..Summary::default()
    };
    if let Some(repos) = repos {
        for set in &tasks.sets {
            match check_repo(set, &repos.join(&set.repo)) {
                Ok(mut found) => p.append(&mut found),
                Err(e) => p.push(format!("set {}: {e:#}", set.id)),
            }
        }
        summary.repos_checked = tasks.sets.iter().map(|s| s.repo.clone()).collect();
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
                    let outcome = check_results(&r, &name, &tasks, &mut p);
                    if p.len() == before {
                        summary
                            .hosts
                            .insert(r.participant.clone(), r.host_label.clone());
                        summary.recorded.insert(r.participant.clone(), outcome);
                    }
                }
                Err(e) => p.push(format!("results/{name}: cannot be read: {e:#}")),
            }
        }
    }
    Ok((summary, p))
}

/// Pinned commits by repository name, from `testdata/repos.toml`.
pub(crate) fn pins() -> Result<BTreeMap<String, String>> {
    let m = atlas_testrepos::manifest::Manifest::embedded()?;
    Ok(m.repos.into_iter().map(|r| (r.name, r.commit)).collect())
}

fn check_tasks(t: &Tasks, pins: &BTreeMap<String, String>, p: &mut Vec<String>) {
    if t.schema != SCHEMA {
        p.push(format!(
            "tasks.toml: schema {} is not {SCHEMA}, the version this check reads",
            t.schema
        ));
    }
    if !(30..=900).contains(&t.time_limit_seconds) {
        p.push(format!(
            "tasks.toml: time_limit_seconds {} is outside 30 to 900",
            t.time_limit_seconds
        ));
    }
    let mut set_ids = BTreeSet::new();
    let mut repos = BTreeSet::new();
    let mut target_ids = BTreeSet::new();
    for s in &t.sets {
        let at = format!("set {}", s.id);
        if !set_ids.insert(s.id.as_str()) {
            p.push(format!("{at}: the set id is used twice"));
        }
        if !repos.insert(s.repo.as_str()) {
            p.push(format!("{at}: repository {} has two sets", s.repo));
        }
        match pins.get(&s.repo) {
            None => p.push(format!(
                "{at}: repository {} is not in testdata/repos.toml",
                s.repo
            )),
            Some(pin) if *pin != s.commit => p.push(format!(
                "{at}: commit {} is not the pin {pin} in testdata/repos.toml",
                s.commit
            )),
            Some(_) => {}
        }
        let kinds: Vec<Kind> = s.targets.iter().map(|t| t.kind).collect();
        let mut sorted = kinds.clone();
        sorted.sort();
        if sorted != [Kind::File, Kind::Module, Kind::Symbol] {
            p.push(format!(
                "{at}: needs exactly one file, one module and one symbol target, has {kinds:?}"
            ));
        }
        for g in &s.targets {
            if !target_ids.insert(g.id.as_str()) {
                p.push(format!("target {}: the target id is used twice", g.id));
            }
            check_target(g, p);
        }
    }
    let primaries: Vec<&TaskSet> = t.sets.iter().filter(|s| s.primary).collect();
    if primaries.len() != 2 {
        p.push(format!(
            "tasks.toml: needs exactly two primary sets, has {}",
            primaries.len()
        ));
    }
    let mut subs = BTreeSet::new();
    for s in &t.sets {
        match (&s.substitute, s.primary) {
            (Some(sub), true) => {
                match t.sets.iter().find(|x| &x.id == sub) {
                    None => p.push(format!("set {}: substitute {sub} is not a set", s.id)),
                    Some(x) if x.primary => {
                        p.push(format!("set {}: substitute {sub} is a primary set", s.id))
                    }
                    Some(_) => {}
                }
                if !subs.insert(sub.as_str()) {
                    p.push(format!("set {}: substitute {sub} is used twice", s.id));
                }
            }
            (None, true) => p.push(format!("set {}: a primary set needs a substitute", s.id)),
            (Some(_), false) => {
                p.push(format!("set {}: only a primary set has a substitute", s.id))
            }
            (None, false) => {
                if !t
                    .sets
                    .iter()
                    .any(|x| x.substitute.as_deref() == Some(&s.id))
                {
                    p.push(format!(
                        "set {}: neither primary nor the substitute of a primary set",
                        s.id
                    ));
                }
            }
        }
    }
    check_slots(t, p);
}

fn check_target(g: &Target, p: &mut Vec<String>) {
    let at = format!("target {}", g.id);
    let path_ok = !g.path.is_empty()
        && !g.path.starts_with('/')
        && !g.path.ends_with('/')
        && !g.path.contains('\\')
        && g.path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..");
    if !path_ok {
        p.push(format!(
            "{at}: path {:?} must be relative, '/' separated, with no '.' or '..' parts",
            g.path
        ));
    }
    if g.prompt.trim().is_empty() {
        p.push(format!("{at}: the prompt is empty"));
    }
    if g.skill.trim().is_empty() {
        p.push(format!("{at}: the skill is empty"));
    }
    let base = g.path.rsplit('/').next().unwrap_or_default();
    match g.kind {
        Kind::File | Kind::Module => {
            if g.symbol.is_some() {
                p.push(format!("{at}: only a symbol target has a symbol"));
            }
            if !base.is_empty() && !g.prompt.contains(base) {
                p.push(format!(
                    "{at}: the prompt must name {base:?}, the {} it asks for",
                    if g.kind == Kind::File {
                        "file"
                    } else {
                        "folder"
                    }
                ));
            }
        }
        Kind::Symbol => match &g.symbol {
            None => p.push(format!("{at}: a symbol target needs a symbol")),
            Some(sym) => {
                if !is_identifier(sym) {
                    p.push(format!("{at}: symbol {sym:?} is not a plain identifier"));
                }
                if !g.prompt.contains(sym.as_str()) {
                    p.push(format!("{at}: the prompt must name the symbol {sym:?}"));
                }
                if !base.is_empty() && g.prompt.contains(base) {
                    p.push(format!(
                        "{at}: the prompt gives away the file {base:?} that holds the symbol"
                    ));
                }
            }
        },
    }
}

fn is_identifier(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn check_slots(t: &Tasks, p: &mut Vec<String>) {
    let primaries: BTreeSet<&str> = t
        .sets
        .iter()
        .filter(|s| s.primary)
        .map(|s| s.id.as_str())
        .collect();
    let mut seen = BTreeSet::new();
    let mut first: BTreeMap<Mode, usize> = BTreeMap::new();
    for s in &t.slots {
        let at = format!("slot {}", s.participant);
        if !SLOTS.contains(&s.participant.as_str()) {
            p.push(format!("{at}: not one of P1 to P5"));
        }
        if !seen.insert(s.participant.as_str()) {
            p.push(format!("{at}: listed twice"));
        }
        if s.order.len() != 2 {
            p.push(format!("{at}: needs two blocks, has {}", s.order.len()));
            continue;
        }
        let (a, b) = (&s.order[0], &s.order[1]);
        if a.mode == b.mode {
            p.push(format!("{at}: both blocks are {}", a.mode));
        }
        if a.set == b.set {
            p.push(format!("{at}: both blocks use set {}", a.set));
        }
        for blk in [a, b] {
            if !primaries.contains(blk.set.as_str()) {
                p.push(format!("{at}: set {} is not a primary set", blk.set));
            }
        }
        *first.entry(a.mode).or_default() += 1;
    }
    for slot in SLOTS {
        if !seen.contains(slot) {
            p.push(format!("tasks.toml: slot {slot} is missing"));
        }
    }
    for set in &primaries {
        for mode in [Mode::ThreeD, Mode::TwoD] {
            let n = t
                .slots
                .iter()
                .filter(|s| s.order.iter().any(|b| b.set == *set && b.mode == mode))
                .count();
            if n < 2 {
                p.push(format!(
                    "tasks.toml: set {set} is run in {mode} by {n} participant(s); counterbalancing needs at least 2"
                ));
            }
        }
    }
    for mode in [Mode::ThreeD, Mode::TwoD] {
        let n = first.get(&mode).copied().unwrap_or(0);
        if n < 2 {
            p.push(format!(
                "tasks.toml: {mode} goes first for {n} participant(s); counterbalancing needs at least 2"
            ));
        }
    }
}

/// The line a sheet must carry for its slot.
pub fn order_line(slot: &Slot) -> String {
    let parts: Vec<String> = slot
        .order
        .iter()
        .map(|b| format!("{} in {}", b.set, b.mode.as_str().to_uppercase()))
        .collect();
    format!("Order: {}", parts.join(", then "))
}

fn check_sheets(dir: &Path, t: &Tasks, p: &mut Vec<String>) {
    for slot in &t.slots {
        let path = dir.join("sheets").join(format!("{}.md", slot.participant));
        let want = order_line(slot);
        match std::fs::read_to_string(&path) {
            Err(_) => p.push(format!("sheets/{}.md is missing", slot.participant)),
            Ok(text) => {
                let lines: Vec<&str> = text
                    .lines()
                    .map(str::trim)
                    .filter(|l| l.starts_with("Order:"))
                    .collect();
                if lines != [want.as_str()] {
                    p.push(format!(
                        "sheets/{}.md: needs exactly one line {want:?} to match tasks.toml, has {lines:?}",
                        slot.participant
                    ));
                }
                // The printed prompts must be the ones in tasks.toml, for the
                // sheet's sets and their substitutes.
                for blk in &slot.order {
                    let Some(set) = t.sets.iter().find(|s| s.id == blk.set) else {
                        continue;
                    };
                    let sub = set
                        .substitute
                        .as_ref()
                        .and_then(|id| t.sets.iter().find(|s| &s.id == id));
                    for g in set
                        .targets
                        .iter()
                        .chain(sub.into_iter().flat_map(|s| &s.targets))
                    {
                        if !text.contains(&g.prompt) {
                            p.push(format!(
                                "sheets/{}.md: the prompt of target {} differs from tasks.toml",
                                slot.participant, g.id
                            ));
                        }
                    }
                }
            }
        }
    }
}

fn check_results(
    r: &Results,
    file: &str,
    t: &Tasks,
    p: &mut Vec<String>,
) -> BTreeMap<Mode, ModeOutcome> {
    let at = format!("results/{file}");
    let mut outcome = BTreeMap::new();
    if !SLOTS.contains(&r.participant.as_str()) {
        p.push(format!(
            "{at}: participant {:?} is not one of P1 to P5 (participant numbers only, never names)",
            r.participant
        ));
        return outcome;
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
    for repo in &r.familiar_with {
        if !t.sets.iter().any(|s| &s.repo == repo) {
            p.push(format!(
                "{at}: familiar_with names {repo:?}, which is not a task repository"
            ));
        }
    }
    let Some(slot) = t.slots.iter().find(|s| s.participant == r.participant) else {
        p.push(format!("{at}: tasks.toml has no slot {}", r.participant));
        return outcome;
    };
    // The set each block must use: the sheet's, or its substitute when the
    // participant has worked in the sheet's repository.
    let mut expect: BTreeMap<Mode, &TaskSet> = BTreeMap::new();
    for blk in &slot.order {
        let Some(set) = t.sets.iter().find(|s| s.id == blk.set) else {
            continue;
        };
        let set = if r.familiar_with.contains(&set.repo) {
            match set
                .substitute
                .as_ref()
                .and_then(|id| t.sets.iter().find(|s| &s.id == id))
            {
                Some(sub) => sub,
                None => set,
            }
        } else {
            set
        };
        if r.familiar_with.contains(&set.repo) {
            p.push(format!(
                "{at}: the participant has worked in {} and its substitute too; this slot cannot be run with them",
                set.repo
            ));
        }
        expect.insert(blk.mode, set);
    }
    if r.attempts.len() != 6 {
        p.push(format!(
            "{at}: needs 6 attempts (three targets in 3D and three in 2D), has {}",
            r.attempts.len()
        ));
    }
    let mut done: BTreeSet<(&str, &str)> = BTreeSet::new();
    for (i, a) in r.attempts.iter().enumerate() {
        let here = format!("{at}: attempt {} ({} {})", i + 1, a.set, a.target);
        let Some(want) = expect.get(&a.mode) else {
            continue;
        };
        if a.set != want.id {
            let sheet = slot
                .order
                .iter()
                .find(|b| b.mode == a.mode)
                .map(|b| b.set.as_str())
                .unwrap_or("?");
            p.push(format!(
                "{here}: mode {} contradicts the sheet, which runs {} in {} (set {} expected)",
                a.mode, sheet, a.mode, want.id
            ));
            continue;
        }
        if !want.targets.iter().any(|g| g.id == a.target) {
            p.push(format!("{here}: set {} has no target {}", a.set, a.target));
            continue;
        }
        if !done.insert((a.set.as_str(), a.target.as_str())) {
            p.push(format!("{here}: target {} is repeated", a.target));
        }
        if a.seconds == 0 || a.seconds > t.time_limit_seconds {
            p.push(format!(
                "{here}: seconds {} is outside 1 to the limit {}",
                a.seconds, t.time_limit_seconds
            ));
        }
        if !a.found && a.seconds != t.time_limit_seconds {
            p.push(format!(
                "{here}: a target not found is recorded with seconds = {} (the limit), not {}",
                t.time_limit_seconds, a.seconds
            ));
        }
        if a.found {
            let o = outcome.entry(a.mode).or_insert(ModeOutcome {
                found: 0,
                slowest_seconds: 0,
            });
            o.found += 1;
            o.slowest_seconds = o.slowest_seconds.max(a.seconds);
        }
    }
    for (mode, set) in &expect {
        for g in &set.targets {
            if !done.contains(&(set.id.as_str(), g.id.as_str())) {
                p.push(format!(
                    "{at}: attempt missing for target {} of set {} in {mode}",
                    g.id, set.id
                ));
            }
        }
        outcome.entry(*mode).or_insert(ModeOutcome {
            found: 0,
            slowest_seconds: 0,
        });
    }
    outcome
}

pub(crate) fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if !(digits(0..4) && digits(5..7) && digits(8..10)) {
        return false;
    }
    let num = |r: std::ops::Range<usize>| -> u32 { s[r].parse().unwrap_or(0) };
    let (y, m, d) = (num(0..4), num(5..7), num(8..10));
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    y >= 2026 && (1..=days).contains(&d)
}

/// Checks a set's targets against the repository at `root` (problems
/// returned, one per line; `Err` when the repository or commit is missing), reading the
/// pinned commit from git objects (the work tree is not used).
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
    let paths: Vec<String> = listing
        .iter()
        .map(|f| String::from_utf8_lossy(f.path.as_bytes()).into_owned())
        .collect();
    let mut p = Vec::new();
    for g in &set.targets {
        let at = format!("target {} ({})", g.id, g.path);
        match g.kind {
            Kind::Module => {
                let prefix = format!("{}/", g.path);
                if !paths.iter().any(|x| x.starts_with(&prefix)) {
                    p.push(format!(
                        "{at}: no folder {} at commit {}",
                        g.path, set.commit
                    ));
                }
            }
            Kind::File | Kind::Symbol => {
                let Some(file) = listing.iter().zip(&paths).find(|(_, x)| **x == g.path) else {
                    p.push(format!("{at}: no file {} at commit {}", g.path, set.commit));
                    continue;
                };
                if g.kind == Kind::File {
                    let base = g.path.rsplit('/').next().unwrap_or_default();
                    let same = paths
                        .iter()
                        .filter(|x| x.rsplit('/').next() == Some(base))
                        .count();
                    let parent = g.path.rsplit('/').nth(1);
                    if same > 1 && !parent.is_some_and(|d| contains_word(&g.prompt, d)) {
                        p.push(format!(
                            "{at}: {same} files are named {base}; the prompt must give the folder"
                        ));
                    }
                } else if let Some(sym) = &g.symbol {
                    let mut buf = Vec::new();
                    atlas_git::read_blob(&repo, file.0.blob, &mut buf)
                        .map_err(|e| anyhow!("{e}"))?;
                    if !contains_word(&String::from_utf8_lossy(&buf), sym) {
                        p.push(format!("{at}: the name {sym} does not occur in the file"));
                    }
                }
            }
        }
    }
    Ok(p)
}

pub(crate) fn parse_commit(hex: &str) -> Result<[u8; 20]> {
    if hex.len() != 40 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("commit {hex:?} is not 40 hex digits");
    }
    let mut out = [0u8; 20];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)
            .map_err(|_| anyhow!("commit {hex:?} is not 40 hex digits"))?;
    }
    Ok(out)
}

/// Whether `word` occurs in `text` with no identifier character either side.
pub fn contains_word(text: &str, word: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + word.len()..].chars().next();
        !before.is_some_and(ident) && !after.is_some_and(ident)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        assert!(contains_word("fn run(x)", "run"));
        assert!(!contains_word("fn runner(x)", "run"));
        assert!(!contains_word("rerun", "run"));
        assert!(contains_word("run", "run"));
    }

    #[test]
    fn dates() {
        assert!(is_date("2026-12-20"));
        assert!(!is_date("2026-13-01"));
        assert!(!is_date("20-12-2026"));
        assert!(!is_date("2026-+1-05"));
        assert!(!is_date("2026-02-30"));
        assert!(is_date("2028-02-29"));
    }

    #[test]
    fn commits() {
        assert!(parse_commit("669cb4c755db20b26c3af3d923c042ae224c7496").is_ok());
        assert!(parse_commit("669cb4c").is_err());
        assert!(parse_commit("zz9cb4c755db20b26c3af3d923c042ae224c7496").is_err());
        // 40 bytes, not 40 characters: must not panic.
        assert!(parse_commit("é69cb4c755db20b26c3af3d923c042ae224c749").is_err());
    }
}
