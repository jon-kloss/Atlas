//! The M1 gate report (#148, SDD 23.1): byte-identical layout across two runs,
//! a 500-commit replay that moves under 2% of plots per 100 commits, and five
//! developers who each find three named things in an unfamiliar repository.
//!
//! Built only from result files in `docs/reports/m1`: the `layout-determinism`
//! and `layout-replay` reports and the findability results read through
//! [`crate::findability::check_all`]. A row with no usable file is `missing`; a
//! file that cannot be judged is `not valid` and named; nothing is ever turned
//! into a pass because it was not measured.
//!
//! Assumptions (decision 0028, story #148): only the macOS arm64 determinism
//! row is required, and only from a host the folder's `hosts.toml` gives the
//! role `m1-reference` (decision 0001); reports from other hosts are shown for
//! information. Every repository in [`REPOS`] must have a determinism report
//! and a replay report; a replay report counts from any host because the
//! replay is not a timing. M0 budgets are not re-checked: such reports in the
//! folder are listed for information.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;
use serde_json::Value;

use super::m0::machine_text;
use super::{Counts, Loaded, Os, Role, Row, Status, cell};
use crate::findability::{self, Mode, ModeOutcome, SLOTS, Summary};
use crate::report::Report;

/// Repositories the determinism and replay rows are asked for.
pub const REPOS: [&str; 5] = ["ripgrep", "tokio", "excalidraw", "django", "bevy"];
/// Commits a replay must cover.
const MIN_COMMITS: u64 = 500;
/// Commits per window.
const WINDOW: u64 = 100;

const G_DET: &str = "Layout determinism";
const G_STAB: &str = "Layout stability, 500-commit replay";
const G_FIND: &str = "Findability, 3D";

/// What the M1 gate reads.
#[derive(Debug, Default)]
pub struct Inputs {
    pub base: super::Inputs,
    pub findability: Findability,
}

/// The findability kit as read.
#[derive(Debug, Default)]
pub enum Findability {
    /// No `findability` folder beside the reports.
    #[default]
    NoKit,
    /// The kit was read; `problems` name the files that failed the check.
    Read {
        summary: Summary,
        problems: Vec<String>,
    },
    /// The kit folder could not be read at all.
    Unreadable(String),
}

/// Reads the reports and `hosts.toml` in `dir`, and the kit in `dir/findability`.
pub fn load(dir: &Path, hosts_path: Option<&Path>) -> Result<Inputs> {
    let base = super::load(dir, hosts_path)?;
    let kit = dir.join("findability");
    let findability = if kit.is_dir() {
        match findability::check_all(&kit, None) {
            Ok((summary, problems)) => Findability::Read { summary, problems },
            Err(e) => Findability::Unreadable(format!("{e:#}")),
        }
    } else {
        Findability::NoKit
    };
    Ok(Inputs { base, findability })
}

/// One row of an information table.
#[derive(Debug, Clone)]
struct Info {
    what: String,
    machine: String,
    detail: String,
    source: String,
}

/// The assembled M1 gate.
#[derive(Debug)]
pub struct Gate {
    pub required: Vec<Row>,
    info: Vec<Info>,
    warnings: Vec<String>,
    used: Vec<String>,
    skipped: Vec<String>,
    time_limit: u32,
}

impl Gate {
    /// Counts of required rows by status.
    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for r in &self.required {
            match r.status {
                Status::Pass => c.pass += 1,
                Status::Fail => c.fail += 1,
                Status::Inconclusive => c.inconclusive += 1,
                Status::NotValid => c.not_valid += 1,
                Status::Missing => c.missing += 1,
                Status::AcceptedMissing => c.accepted_missing += 1,
                Status::Deferred => c.deferred += 1,
            }
        }
        c
    }

    /// True when no required row is failing, inconclusive, not valid or
    /// missing (accepted and deferred rows do not block) and every JSON file
    /// was read. It does not mean every place was measured.
    pub fn is_complete(&self) -> bool {
        let c = self.counts();
        c.fail + c.inconclusive + c.not_valid + c.missing == 0 && self.skipped.is_empty()
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// One line with every count.
    pub fn summary(&self) -> String {
        let c = self.counts();
        format!(
            "{} required rows: {} pass, {} fail, {} inconclusive, {} not valid, {} missing, {} missing and accepted (decision 0017), {} deferred (decision 0024)",
            self.required.len(),
            c.pass,
            c.fail,
            c.inconclusive,
            c.not_valid,
            c.missing,
            c.accepted_missing,
            c.deferred
        )
    }
}

// ------------------------------------------------------------------ helpers

fn row(group: &'static str, what: &str, place: &str, budget: &str, status: Status) -> Row {
    Row {
        group,
        what: what.to_owned(),
        place: place.to_owned(),
        budget: budget.to_owned(),
        status,
        value: String::new(),
        stats: String::new(),
        machine: String::new(),
        commit: String::new(),
        source: String::new(),
        detail: String::new(),
        quality: String::new(),
        superseded: Vec::new(),
    }
}

fn pstr<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn pu64(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}

fn short(s: &str) -> &str {
    &s[..s.len().min(12)]
}

fn is_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_arm64(r: &Report) -> bool {
    matches!(r.host.arch.as_str(), "arm64" | "aarch64")
}

fn repo_of(r: &Report) -> Option<&str> {
    pstr(&r.params, "repo")
}

/// The newest of the reports (by `started_utc`, then file name); the older
/// ones are returned as superseded file names.
fn newest(mut c: Vec<&Loaded>) -> (Option<&Loaded>, Vec<String>) {
    c.sort_by(|a, b| {
        (a.report.started_utc.as_str(), a.file.as_str())
            .cmp(&(b.report.started_utc.as_str(), b.file.as_str()))
    });
    let top = c.pop();
    (top, c.iter().map(|l| format!("`{}`", l.file)).collect())
}

/// Hundredths of a percent, cut not rounded, so 1.995 never shows as 2.00.
fn pct(moved: u64, plots: u64) -> String {
    let h = u128::from(moved) * 10_000 / u128::from(plots.max(1));
    format!("{}.{:02}%", h / 100, h % 100)
}

// -------------------------------------------------------------- determinism

#[derive(Debug, PartialEq, Eq)]
enum DetVerdict {
    Identical,
    Differ,
    Invalid(String),
}

fn lock_hash_b(r: &Report) -> Option<&str> {
    pstr(&r.params, "lock_blake3_b")
}

fn judge_det(r: &Report) -> DetVerdict {
    let Some(a) = pstr(&r.params, "lock_blake3").filter(|h| is_hash(h)) else {
        return DetVerdict::Invalid("no lock hash".into());
    };
    let Some(b) = lock_hash_b(r).filter(|h| is_hash(h)) else {
        return DetVerdict::Invalid("one run only, two are needed".into());
    };
    let flag = r
        .measurements
        .iter()
        .find(|m| m.id == "lock_identical")
        .map(|m| m.value >= 1.0);
    match (a == b, flag) {
        (true, Some(true)) => DetVerdict::Identical,
        (false, Some(false)) => DetVerdict::Differ,
        (_, None) => DetVerdict::Invalid("no lock_identical measurement".into()),
        _ => DetVerdict::Invalid("the hashes and lock_identical disagree".into()),
    }
}

fn determinism_rows(inputs: &Inputs, g: &mut Gate) {
    let det: Vec<&Loaded> = inputs
        .base
        .reports
        .iter()
        .filter(|l| l.report.suite == "layout-determinism")
        .collect();
    let counted = |l: &Loaded| {
        let r = &l.report;
        Os::of(r) == Os::MacOs
            && is_arm64(r)
            && inputs.base.hosts.role(&r.host_label) == Some(Role::M1Reference)
    };
    let budget = "two cold runs give a byte-identical lock for every repository (SDD 23.1)";
    let place = "macOS arm64, the M1 reference Mac";
    let mut r = row(
        G_DET,
        "Lock identical across two runs",
        place,
        budget,
        Status::Missing,
    );
    let (mut fail, mut invalid, mut missing, mut ok) = (vec![], vec![], vec![], vec![]);
    let mut files = vec![];
    let mut commits = vec![];
    let mut machines: Vec<String> = vec![];
    for repo in REPOS {
        let cands: Vec<&Loaded> = det
            .iter()
            .copied()
            .filter(|l| counted(l) && repo_of(&l.report) == Some(repo))
            .collect();
        let (top, old) = newest(cands);
        r.superseded.extend(old);
        let Some(l) = top else {
            missing.push(repo.to_owned());
            continue;
        };
        files.push(l.file.clone());
        commits.push(short(&l.report.atlas_commit).to_owned());
        let m = machine_text(&l.report);
        if !machines.contains(&m) {
            machines.push(m);
        }
        match judge_det(&l.report) {
            DetVerdict::Identical => ok.push(repo.to_owned()),
            DetVerdict::Differ => fail.push(repo.to_owned()),
            DetVerdict::Invalid(why) => invalid.push(format!("{repo} ({why}, `{}`)", l.file)),
        }
    }
    commits.sort();
    commits.dedup();
    r.value = format!("{} of {} repositories identical", ok.len(), REPOS.len());
    r.machine = machines.join("; ");
    r.commit = commits.join(", ");
    r.source = files.join(", ");
    let mut parts = vec![];
    if !fail.is_empty() {
        parts.push(format!("locks differ: {}", fail.join(", ")));
    }
    if !invalid.is_empty() {
        parts.push(format!("not valid: {}", invalid.join("; ")));
    }
    if !missing.is_empty() {
        parts.push(format!("no report for {}", missing.join(", ")));
    }
    r.detail = parts.join(". ");
    r.status = if !fail.is_empty() {
        Status::Fail
    } else if !invalid.is_empty() {
        Status::NotValid
    } else if !missing.is_empty() {
        Status::Missing
    } else {
        Status::Pass
    };
    g.required.push(r);

    let mut w = row(
        G_DET,
        "Lock identical across two runs",
        "Windows x64",
        budget,
        Status::Deferred,
    );
    w.detail = "Windows is deferred (decision 0024); it must build and pass CI, its behaviour is not verified".into();
    g.required.push(w);
    for place in ["Linux desktop", "Intel laptop"] {
        let mut a = row(
            G_DET,
            "Lock identical across two runs",
            place,
            budget,
            Status::AcceptedMissing,
        );
        a.detail = "no such machine (decision 0017); owed before 1.0".into();
        g.required.push(a);
    }

    // Information: everything else, and the cross-system comparison.
    for l in &det {
        if counted(l) {
            continue;
        }
        let r = &l.report;
        let verdict = match judge_det(r) {
            DetVerdict::Identical => "two runs identical".to_owned(),
            DetVerdict::Differ => "two runs DIFFER".to_owned(),
            DetVerdict::Invalid(why) => format!("not valid: {why}"),
        };
        g.info.push(Info {
            what: format!(
                "Determinism, {} (not counted: not an M1 reference host)",
                repo_of(r).unwrap_or("unknown repository")
            ),
            machine: format!("{} ({} {})", r.host_label, r.host.os_name, r.host.arch),
            detail: format!(
                "{verdict}; lock `{}`",
                pstr(&r.params, "lock_blake3").map_or("none", short)
            ),
            source: l.file.clone(),
        });
    }
    let mut by_repo: BTreeMap<&str, Vec<(String, &str, &str)>> = BTreeMap::new();
    for l in &det {
        let r = &l.report;
        if let (Some(repo), Some(h)) = (
            repo_of(r),
            pstr(&r.params, "lock_blake3").filter(|h| is_hash(h)),
        ) {
            let sys = format!("{} {}", Os::of(r).name(), r.host.arch);
            by_repo.entry(repo).or_default().push((
                sys,
                h,
                pstr(&r.params, "repo_head").unwrap_or(""),
            ));
        }
    }
    for (repo, mut v) in by_repo {
        v.sort();
        v.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
        let systems: Vec<&str> = {
            let mut s: Vec<&str> = v.iter().map(|x| x.0.as_str()).collect();
            s.dedup();
            s
        };
        if systems.len() < 2 {
            continue;
        }
        let heads_same = v.iter().all(|x| x.2 == v[0].2 && !x.2.is_empty());
        let hashes_same = v.iter().all(|x| x.1 == v[0].1);
        let text = if !heads_same {
            "the repositories were at different commits: not comparable".to_owned()
        } else if hashes_same {
            format!(
                "lock `{}` is the same on {}",
                short(v[0].1),
                systems.join(" and ")
            )
        } else {
            format!(
                "locks DIFFER between {} (shown, not failed: SDD 5.1 promises identical layout per system and architecture, not across them)",
                systems.join(" and ")
            )
        };
        g.info.push(Info {
            what: format!("Cross-system lock comparison, {repo}"),
            machine: "several".into(),
            detail: text,
            source: String::new(),
        });
    }
}

// ---------------------------------------------------------------- stability

fn stability_rows(inputs: &Inputs, g: &mut Gate) {
    let budget = "under 2.00% of plots moved in every window of 100 commits, over 500 commits (SDD 23.1; files the commits move to another directory left out, decision 0030)";
    for repo in REPOS {
        let cands: Vec<&Loaded> = inputs
            .base
            .reports
            .iter()
            .filter(|l| l.report.suite == "layout-replay" && repo_of(&l.report) == Some(repo))
            .collect();
        let (top, old) = newest(cands);
        let mut r = row(
            G_STAB,
            "Plots moved, worst window",
            repo,
            budget,
            Status::Missing,
        );
        r.superseded = old;
        let Some(l) = top else {
            r.detail = "no layout-replay report for this repository".into();
            g.required.push(r);
            continue;
        };
        r.machine = machine_text(&l.report);
        r.commit = short(&l.report.atlas_commit).to_owned();
        r.source = l.file.clone();
        let (status, value, detail) = judge_replay(&l.report);
        r.status = status;
        r.value = value;
        r.detail = format!("{detail}; host label {}", l.report.host_label);
        g.required.push(r);
    }
}

fn judge_replay(r: &Report) -> (Status, String, String) {
    let p = &r.params;
    let bad = |why: &str| (Status::NotValid, String::new(), why.to_owned());
    let commits = pu64(p, "commits").unwrap_or(0);
    if commits < MIN_COMMITS {
        return bad(&format!(
            "replays {commits} commits, {MIN_COMMITS} are needed"
        ));
    }
    if pu64(p, "window") != Some(WINDOW) {
        return bad(&format!("the window is not {WINDOW} commits"));
    }
    let Some(w) = p.get("worst_gate_window") else {
        return bad("no worst_gate_window in the report");
    };
    let (Some(moved), Some(plots)) = (pu64(w, "moved"), pu64(w, "plots_at_start")) else {
        return bad("the worst window has no counts");
    };
    if plots == 0 {
        return bad("the worst window has no plots");
    }
    let range = format!(
        "commits {} to {} of the replay (`{}` to `{}`)",
        pu64(w, "start_commit").unwrap_or(0),
        pu64(w, "end_commit").unwrap_or(0),
        short(pstr(w, "start_sha").unwrap_or("?")),
        short(pstr(w, "end_sha").unwrap_or("?")),
    );
    let value = format!("{} ({moved} of {plots} plots)", pct(moved, plots));
    let detail = format!("worst window: {range}");
    // Judged on the raw counts: moved / plots < 2 / 100.
    let raw_pass = u128::from(moved) * 100 < 2 * u128::from(plots);
    let reported_over = r
        .measurements
        .iter()
        .find(|m| m.id == "gate_windows_over_budget")
        .map(|m| m.value);
    match (raw_pass, reported_over) {
        (_, None) => (
            Status::NotValid,
            value,
            format!("{detail}; the report has no gate_windows_over_budget"),
        ),
        (true, Some(n)) if n < 0.5 => (Status::Pass, value, detail),
        (false, Some(n)) if n >= 0.5 => (Status::Fail, value, detail),
        _ => (
            Status::NotValid,
            value,
            format!("{detail}; the counts and gate_windows_over_budget disagree"),
        ),
    }
}

// -------------------------------------------------------------- findability

fn found_text(o: Option<&ModeOutcome>) -> String {
    o.map_or_else(String::new, |o| {
        format!("{} of 3, slowest {} s", o.found, o.slowest_seconds)
    })
}

fn findability_rows(inputs: &Inputs, g: &mut Gate) {
    let budget =
        "1 participant finds three targets in 3D within the time limit (decision 0042; five at M3)";
    let what = "Targets found in 3D";
    let required = SLOTS[0];
    let (summary, problems, unreadable) = match &inputs.findability {
        Findability::Read { summary, problems } => (Some(summary), problems.as_slice(), None),
        Findability::Unreadable(e) => (None, &[][..], Some(e.as_str())),
        Findability::NoKit => (None, &[][..], None),
    };
    if let Some(s) = summary {
        g.time_limit = s.time_limit_seconds;
    }
    let about = |slot: &str| -> Vec<&String> {
        let prefix = format!("results/{slot}.toml");
        problems.iter().filter(|p| p.starts_with(&prefix)).collect()
    };
    // Problems that belong to no participant file, and to no extra one.
    let kit: Vec<&String> = problems
        .iter()
        .filter(|p| {
            !SLOTS
                .iter()
                .any(|s| p.starts_with(&format!("results/{s}.toml")))
        })
        .collect();
    let mut r = row(
        G_FIND,
        what,
        "P1 (1 participant, decision 0042; five at M3)",
        budget,
        Status::Missing,
    );
    let own = about(required);
    if let Some(e) = unreadable {
        r.status = Status::NotValid;
        r.detail = format!("the findability kit cannot be read: {e}");
    } else if !own.is_empty() {
        r.status = Status::NotValid;
        r.source = format!("findability/results/{required}.toml");
        r.detail = own
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("; ");
    } else if let Some(s) = summary.filter(|s| s.recorded.contains_key(required)) {
        let o = s.recorded[required].get(&Mode::ThreeD);
        let found = o.map_or(0, |o| o.found);
        r.value = found_text(o);
        r.source = format!("findability/results/{required}.toml");
        r.status = if found == 3 {
            Status::Pass
        } else {
            Status::Fail
        };
        if let Some(h) = s.hosts.get(required) {
            r.machine = format!("host label {h}");
        }
    } else if summary.is_none() {
        r.detail = "no findability folder beside the reports".into();
    } else {
        r.detail = "no result file for P1".into();
    }
    if !kit.is_empty() {
        if !matches!(r.status, Status::Fail | Status::NotValid) {
            r.status = Status::NotValid;
        }
        if !r.detail.is_empty() {
            r.detail.push_str("; ");
        }
        let _ = write!(
            r.detail,
            "the kit itself has problems: {}",
            kit.iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
    g.required.push(r);

    if let Some(s) = summary {
        for slot in SLOTS {
            if let Some(m) = s.recorded.get(slot) {
                g.info.push(Info {
                    what: "Findability, 2D (no verdict, decision 0028)".into(),
                    machine: slot.into(),
                    detail: found_text(m.get(&Mode::TwoD)),
                    source: format!("findability/results/{slot}.toml"),
                });
                if slot != required {
                    g.info.push(Info {
                        what: "Findability, 3D, extra participant (not required, decision 0042)"
                            .into(),
                        machine: slot.into(),
                        detail: found_text(m.get(&Mode::ThreeD)),
                        source: format!("findability/results/{slot}.toml"),
                    });
                }
            }
        }
    }
    for slot in &SLOTS[1..] {
        for p in about(slot) {
            g.warnings.push(format!(
                "extra participant file not valid (not required): {p}"
            ));
        }
    }
}

// -------------------------------------------------------------------- build

/// Judges the inputs.
pub fn build(inputs: &Inputs) -> Gate {
    let mut g = Gate {
        required: vec![],
        info: vec![],
        warnings: vec![],
        used: vec![],
        skipped: inputs.base.skipped.clone(),
        time_limit: 0,
    };
    if inputs.base.hosts_missing {
        g.warnings.push(
            "hosts.toml was not found beside the reports: no host has a role, so no determinism row can be filled".into(),
        );
    }
    determinism_rows(inputs, &mut g);
    stability_rows(inputs, &mut g);
    findability_rows(inputs, &mut g);
    let mut off: Vec<&str> = g
        .required
        .iter()
        .filter(|r| r.group == G_STAB && r.status == Status::Pass)
        .filter_map(|r| r.detail.rsplit("host label ").next())
        .filter(|l| inputs.base.hosts.role(l) != Some(Role::M1Reference))
        .collect();
    if !off.is_empty() {
        let n = off.len();
        off.sort_unstable();
        off.dedup();
        g.warnings.push(format!(
            "{n} stability pass(es) come from hosts that are not the M1 Mac (labels: {}); decision 0001 puts gate numbers on Jon's machines. A replay is not a timing, so they count, but they were not measured on the Mac.",
            off.join(", ")
        ));
    }

    // Reports from other suites, for information only.
    for l in &inputs.base.reports {
        let r = &l.report;
        if r.suite == "layout-determinism" || r.suite == "layout-replay" {
            continue;
        }
        use crate::report::Verdict::{Fail, Inconclusive, NoBudget, Pass};
        let n = |v| r.measurements.iter().filter(|m| m.verdict == v).count();
        g.info.push(Info {
            what: format!("{} report (M0-style budgets, not required for M1)", r.suite),
            machine: format!("{} ({} {})", r.host_label, r.host.os_name, r.host.arch),
            detail: format!(
                "its own verdicts: {} pass, {} fail, {} inconclusive, {} without a budget",
                n(Pass),
                n(Fail),
                n(Inconclusive),
                n(NoBudget)
            ),
            source: l.file.clone(),
        });
    }
    g.used = inputs
        .base
        .reports
        .iter()
        .map(|l| format!("`{}` ({}, {})", l.file, l.report.suite, l.report.host_label))
        .collect();
    g
}

// ------------------------------------------------------------------- render

/// The generated Markdown, without the markers.
pub fn render(gate: &Gate) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "## Summary\n");
    let _ = writeln!(s, "{}.\n", gate.summary());
    let _ = writeln!(
        s,
        "Rows that read `missing` were not measured. They are not passing. {}\n",
        if gate.is_complete() {
            "Nothing is failing, inconclusive, not valid or missing, and every JSON file was read. Rows that are accepted gaps or deferred are still not passes."
        } else {
            "The gate is **not complete**: see the warnings and the rows marked in bold."
        }
    );
    let _ = writeln!(
        s,
        "The M1 gate (SDD 23.1) is three things: byte-identical layout across two runs, a 500-commit replay that moves under 2% of plots per 100 commits, and a developer who finds three named things in an unfamiliar repository (one session by Jon at M1, decision 0042; five developers at M3). The determinism row is judged on the M1 Mac only (decision 0001); Windows is deferred (decision 0024) and the Linux desktop and Intel laptop do not exist (decision 0017).\n"
    );
    for w in &gate.warnings {
        let _ = writeln!(s, "> **WARNING:** {w}\n");
    }

    let _ = writeln!(s, "## Required rows\n");
    let mut group = "";
    for r in &gate.required {
        if r.group != group {
            group = r.group;
            let _ = writeln!(s, "\n### {group}\n");
            if group == G_FIND {
                let limit = if gate.time_limit == 0 {
                    "the time limit in `tasks.toml`".to_owned()
                } else {
                    format!("{} seconds", gate.time_limit)
                };
                let _ = writeln!(
                    s,
                    "Rule applied (decisions 0028 and 0042): the gate passes when participant P1, one session run by Jon, finds all three targets in 3D within {limit} per target. Finding fewer than three fails the row. Results for P2 to P5 are shown under Information and are not required. The 2D results are shown under Information and do not fail the gate. Five participants are tested at M3.\n"
                );
                let _ = writeln!(
                    s,
                    "> **Risk stays open:** SDD 24 \"3D is harder to read than 2D\" is not closed by one participant who built the product. The session can show the map is unusable; it cannot show that strangers read 3D as well as 2D.\n"
                );
            }
            let _ = writeln!(
                s,
                "| Measurement | Place | Budget | Value | Status | Detail | Machine facts | Commit | Report |"
            );
            let _ = writeln!(s, "| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
        }
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            cell(&r.what),
            cell(&r.place),
            cell(&r.budget),
            cell(&r.value),
            r.status.text_m1(),
            cell(&r.detail),
            cell(&r.machine),
            if r.commit.is_empty() {
                String::new()
            } else {
                format!("`{}`", cell(&r.commit))
            },
            if r.source.is_empty() {
                String::new()
            } else {
                format!("`{}`", cell(&r.source))
            },
        );
    }
    let old: Vec<&Row> = gate
        .required
        .iter()
        .filter(|r| !r.superseded.is_empty())
        .collect();
    if !old.is_empty() {
        let _ = writeln!(s, "\n### Older reports not used\n");
        for r in old {
            let _ = writeln!(
                s,
                "- {} ({}): used {}; also found {}",
                r.what,
                r.place,
                cell(&r.source),
                r.superseded.join(", ")
            );
        }
    }

    let _ = writeln!(s, "\n## Information (no verdict)\n");
    if gate.info.is_empty() {
        let _ = writeln!(s, "None.");
    } else {
        let _ = writeln!(s, "| Item | Machine or participant | Detail | Report |");
        let _ = writeln!(s, "| --- | --- | --- | --- |");
        for i in &gate.info {
            let _ = writeln!(
                s,
                "| {} | {} | {} | {} |",
                cell(&i.what),
                cell(&i.machine),
                cell(&i.detail),
                if i.source.is_empty() {
                    String::new()
                } else {
                    format!("`{}`", cell(&i.source))
                }
            );
        }
    }

    let _ = writeln!(s, "\n## Files\n");
    if gate.used.is_empty() {
        let _ = writeln!(s, "No report files were read.");
    } else {
        let _ = writeln!(s, "Reports read:\n");
        for u in &gate.used {
            let _ = writeln!(s, "- {u}");
        }
    }
    if !gate.skipped.is_empty() {
        let _ = writeln!(
            s,
            "\nJSON files that are not reports: {}.",
            gate.skipped.join(", ")
        );
    }
    s
}

/// A fresh `GATE.md` with the generated part and empty hand-written sections.
pub fn skeleton(generated: &str) -> String {
    let mut s = String::from(
        "# M1 gate report\n\nThe three M1 gate items (SDD 23.1), each beside its rule, the machine it came from and whether it was measured or is still missing. The part between the markers is written by `atlas-bench gate --milestone m1` from the files in this folder; the sections after it are written by hand and survive regeneration.\n\n",
    );
    s.push_str(super::BEGIN);
    s.push('\n');
    s.push_str(generated);
    s.push_str(super::END);
    s.push('\n');
    for h in super::HAND_SECTIONS {
        let _ = write!(s, "\n## {h}\n\n");
    }
    s
}

/// Writes `out`: a fresh file or the existing one with its generated part replaced.
pub fn write(gate: &Gate, out: &Path) -> Result<()> {
    super::write_with(out, &render(gate), skeleton)
}
