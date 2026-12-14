//! The M2 gate report (story 34 of `docs/plan/m2-interface.md`, issue #459):
//! accuracy against SDD 18.3, blast radius, frame time and the per-frame caps
//! with ribbons on, links determinism, and the interface timings.
//!
//! Built only from report files under `docs/reports/m2` (the folder is read
//! recursively, so `accuracy/`, `blast-radius/`, `m1-mac/` and `ablation/`
//! work). Every verdict is the one written in a report; this module never
//! holds a number of its own. A row with no usable report is `missing`; a
//! report that cannot be judged is `not valid` and says why.
//!
//! Assumptions (decision 0028):
//! - Accuracy rows are ratios, not timings, so a report from any host counts.
//!   They use the targets inside the reports (SDD 18.3). QUESTIONS 47 (which
//!   targets stand) and 55 (whether the interface rows are part of the gate)
//!   are open; this page does not decide them.
//! - Blast radius, frame and cap rows are timings and come only from a host the
//!   folder's `hosts.toml` gives the role `m1-reference`, on macOS arm64
//!   (decision 0001). Other hosts are listed for information.
//! - Links determinism counts from the M1 Mac; a report from another system at
//!   the same commit is compared and shown, and a difference is a warning.
//! - Rows whose report format does not exist yet (selection to lit, search,
//!   save to map, cold index with links, warm start, memory with the webview,
//!   index size) are always `missing`, with the story that will produce them.
//!   `--require-complete` therefore fails until a later story reads them.
//! - JSON files that are not reports (briefing data and the like) are listed
//!   and do not block.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde_json::Value;

use super::m0::machine_text;
use super::{Counts, Hosts, Loaded, Os, Role, Row, Status, cell};
use crate::report::{Comparison, Measurement, Report, Verdict};

const G_ACC: &str = "Accuracy against SDD 18.3 (question 47 open)";
const G_BLAST: &str = "Blast radius";
const G_FRAME: &str = "Frame time with ribbons on";
const G_CAPS: &str = "Per-frame caps";
const G_DET: &str = "Links determinism";
const G_TIME: &str = "Interface timings (no report format yet)";
const G_SIZE: &str = "Index size (decision 0041)";

/// Repository, language: the accuracy reports asked for.
const ACCURACY: [(&str, &str); 3] = [
    ("ripgrep", "rust"),
    ("excalidraw", "typescript"),
    ("django", "python"),
];
/// The four SCIP comparisons per language.
const ACC_METRICS: [(&str, &str); 4] = [
    ("imports.precision_resolved", "Imports precision"),
    ("imports.recall_resolved", "Imports recall"),
    ("calls.precision_resolved", "Calls precision"),
    ("calls.recall_resolved", "Calls recall"),
];
/// Repositories the links determinism row is asked for.
const DET_REPOS: [&str; 2] = ["ripgrep", "django"];
/// The four per-frame caps: measurement id, label.
const CAPS: [(&str, &str); 4] = [
    ("instances.max", "Building instances per frame"),
    ("draw_calls.max", "Draw calls per frame"),
    ("labels.max", "Labels per frame"),
    ("ribbons.max", "Ribbons per frame"),
];
/// Gate size of the frame run.
const GATE_BUILDINGS: u64 = 1_000_000;
const GATE_SIZE: &str = "2560x1440";

/// What the M2 gate reads.
#[derive(Debug, Default)]
pub struct Inputs {
    pub base: super::Inputs,
    /// Files that have a `suite` and `measurements` but could not be read as a
    /// report (truncated, or another schema). They block the gate.
    pub unreadable: Vec<String>,
}

/// Reads every report under `dir` (recursively) and `hosts.toml`.
pub fn load(dir: &Path, hosts_path: Option<&Path>) -> Result<Inputs> {
    let mut base = super::Inputs::default();
    let mut files = Vec::new();
    let mut unreadable = Vec::new();
    walk(dir, dir, &mut files)?;
    files.sort();
    for (rel, path) in files {
        if !rel.ends_with(".json") {
            continue;
        }
        match std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Report>(&t).ok())
        {
            Some(report) => base.reports.push(Loaded { file: rel, report }),
            None => {
                // Not JSON at all (truncated), or a report in another schema.
                let looks_like_report = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    .is_none_or(|v| v.get("suite").is_some() && v.get("measurements").is_some());
                if looks_like_report {
                    unreadable.push(rel);
                } else {
                    base.skipped.push(rel);
                }
            }
        }
    }
    let hosts_file = hosts_path.map_or_else(|| dir.join("hosts.toml"), Path::to_path_buf);
    match std::fs::read_to_string(&hosts_file) {
        Ok(text) => base.hosts = Hosts::parse(&text)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && hosts_path.is_none() => {
            base.hosts_missing = true;
        }
        Err(e) => return Err(e).with_context(|| format!("reading {}", hosts_file.display())),
    }
    Ok(Inputs { base, unreadable })
}

/// Files under `dir` as (path relative to `root` with `/`, full path).
fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
    for e in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let e = e?;
        let path = e.path();
        let kind = e.file_type()?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            walk(root, &path, out)?;
        } else if kind.is_file()
            && let Ok(rel) = path.strip_prefix(root)
        {
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push((rel, path));
        }
    }
    Ok(())
}

/// One row of an information table.
#[derive(Debug, Clone)]
struct Info {
    what: String,
    machine: String,
    detail: String,
    source: String,
}

/// The assembled M2 gate.
#[derive(Debug)]
pub struct Gate {
    pub required: Vec<Row>,
    info: Vec<Info>,
    warnings: Vec<String>,
    used: Vec<String>,
    skipped: Vec<String>,
    unreadable: Vec<String>,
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

    /// True when no required row is failing, inconclusive, not valid or missing.
    pub fn is_complete(&self) -> bool {
        let c = self.counts();
        c.fail + c.inconclusive + c.not_valid + c.missing == 0 && self.unreadable.is_empty()
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// One line with every count.
    pub fn summary(&self) -> String {
        let c = self.counts();
        format!(
            "{} required rows: {} pass, {} fail, {} inconclusive, {} not valid, {} missing",
            self.required.len(),
            c.pass,
            c.fail,
            c.inconclusive,
            c.not_valid,
            c.missing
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

fn short(s: &str) -> &str {
    s.get(..12).unwrap_or(s)
}

fn is_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn meas<'a>(r: &'a Report, id: &str) -> Option<&'a Measurement> {
    r.measurements.iter().find(|m| m.id == id)
}

/// The newest of the reports (by `started_utc`, then file name); the others
/// are returned as superseded file names.
fn newest(mut c: Vec<&Loaded>) -> (Option<&Loaded>, Vec<String>) {
    c.sort_by(|a, b| {
        (a.report.started_utc.as_str(), a.file.as_str())
            .cmp(&(b.report.started_utc.as_str(), b.file.as_str()))
    });
    let top = c.pop();
    (top, c.iter().map(|l| format!("`{}`", l.file)).collect())
}

/// A value for a table cell. Ratios show as percent, cut to one decimal.
fn fmt_value(v: f64, unit: &str) -> String {
    match unit {
        "ratio" => {
            let t = (v * 1000.0).floor() / 10.0;
            format!("{t:.1}%")
        }
        "ms" => format!("{v:.2} ms"),
        "count" => format!("{v:.0}"),
        other => format!("{v} {other}"),
    }
}

fn budget_text(m: &Measurement) -> String {
    match &m.budget {
        Some(b) => format!(
            "{} {} ({})",
            if b.comparison == Comparison::Le {
                "at most"
            } else {
                "at least"
            },
            if m.unit == "ratio" {
                format!("{:.1}%", b.limit * 100.0)
            } else {
                fmt_value(b.limit, &m.unit)
            },
            b.source
        ),
        None => "no budget in the report".to_owned(),
    }
}

fn verdict_status(v: Verdict) -> Status {
    match v {
        Verdict::Pass => Status::Pass,
        Verdict::Fail => Status::Fail,
        Verdict::Inconclusive => Status::Inconclusive,
        Verdict::NoBudget => Status::NotValid,
    }
}

/// The more serious of two statuses.
fn worst(a: Status, b: Status) -> Status {
    fn rank(s: Status) -> u8 {
        match s {
            Status::Fail => 5,
            Status::NotValid => 4,
            Status::Inconclusive => 3,
            Status::Missing => 2,
            _ => 0,
        }
    }
    if rank(b) > rank(a) { b } else { a }
}

/// Fills a row from one measurement of a report.
fn fill(r: &mut Row, l: &Loaded, m: &Measurement) {
    r.status = verdict_status(m.verdict);
    r.value = fmt_value(m.value, &m.unit);
    r.budget = budget_text(m);
    r.machine = format!("{}: {}", l.report.host_label, machine_text(&l.report));
    r.commit = short(&l.report.atlas_commit).to_owned();
    r.source = l.file.clone();
    if m.budget.is_none() {
        r.detail = format!("the report has no budget for `{}`", m.id);
    }
}

fn is_m1_mac(inputs: &Inputs, r: &Report) -> bool {
    Os::of(r) == Os::MacOs
        && matches!(r.host.arch.as_str(), "arm64" | "aarch64")
        && inputs.base.hosts.role(&r.host_label) == Some(Role::M1Reference)
}

fn mac_place() -> &'static str {
    "macOS arm64, the M1 reference Mac"
}

// ----------------------------------------------------------------- accuracy

fn accuracy_rows(inputs: &Inputs, g: &mut Gate) {
    for (repo, lang) in ACCURACY {
        let found: Vec<&Loaded> = inputs
            .base
            .reports
            .iter()
            .filter(|l| {
                l.report.suite == "accuracy"
                    && pstr(&l.report.params, "repository") == Some(repo)
                    && pstr(&l.report.params, "language") == Some(lang)
            })
            .collect();
        let (top, old) = newest(found);
        for (metric, label) in ACC_METRICS {
            let what = format!("{label}, {lang}");
            let place = format!("{repo}, any host (a ratio, not a timing)");
            let mut r = row(
                G_ACC,
                &what,
                &place,
                "SDD 18.3 target in the report",
                Status::Missing,
            );
            match top {
                None => {
                    r.detail = format!("no accuracy report for {repo} ({lang})");
                }
                Some(l) => match meas(&l.report, &format!("{lang}.{metric}")) {
                    None => {
                        r.status = Status::NotValid;
                        r.source = l.file.clone();
                        r.detail = format!("the report has no `{lang}.{metric}`");
                    }
                    Some(m) => {
                        fill(&mut r, l, m);
                        let kind = metric.split('.').next().unwrap_or("");
                        if let Some(t) = meas(&l.report, &format!("{lang}.{kind}.truth_edges")) {
                            let _ = write!(r.detail, "truth edges {:.0}", t.value);
                        }
                        r.superseded = old.clone();
                    }
                },
            }
            g.required.push(r);
        }
    }
}

// ------------------------------------------------------------- blast radius

fn blast_rows(inputs: &Inputs, g: &mut Gate) {
    let all: Vec<&Loaded> = inputs
        .base
        .reports
        .iter()
        .filter(|l| l.report.suite == "blast-radius")
        .collect();
    let synthetic = |l: &Loaded| {
        let p = &l.report.params;
        pstr(p, "source") == Some("synthetic")
            && p.get("files").and_then(Value::as_u64) == Some(100_000)
            && p.get("depth").and_then(Value::as_u64) == Some(3)
    };
    let counted: Vec<&Loaded> = all
        .iter()
        .copied()
        .filter(|l| is_m1_mac(inputs, &l.report) && synthetic(l))
        .collect();
    let (top, old) = newest(counted);
    let mut r = row(
        G_BLAST,
        "Blast radius p99, high in-degree group",
        mac_place(),
        "at most 100 ms (SDD 19), depth 3, 100,000 files",
        Status::Missing,
    );
    match top {
        None => {
            r.detail =
                "no synthetic 100,000-file report at depth 3 from the M1 Mac (decision 0001)"
                    .into();
        }
        Some(l) => match meas(&l.report, "high_in_degree.p99_ms") {
            None => {
                r.status = Status::NotValid;
                r.source = l.file.clone();
                r.detail = "the report has no `high_in_degree.p99_ms`".into();
            }
            Some(m) => {
                fill(&mut r, l, m);
                r.superseded = old;
            }
        },
    }
    g.required.push(r);
    for l in all {
        if is_m1_mac(inputs, &l.report) && synthetic(l) {
            continue;
        }
        let p99 = meas(&l.report, "high_in_degree.p99_ms")
            .map_or_else(|| "none".to_owned(), |m| fmt_value(m.value, &m.unit));
        g.info.push(Info {
            what: "Blast radius report that does not fill the row".into(),
            machine: format!(
                "{} ({} {})",
                l.report.host_label, l.report.host.os_name, l.report.host.arch
            ),
            detail: format!(
                "high in-degree p99 {p99}; source {}; not the M1 Mac or not the gate graph",
                pstr(&l.report.params, "source").unwrap_or("?")
            ),
            source: l.file.clone(),
        });
    }
}

// -------------------------------------------------------------------- frame

/// Why a frame report is not a gate run, or `Ok`.
fn frame_problem(r: &Report) -> Result<(), String> {
    let m1 = r
        .params
        .get("m1")
        .ok_or("no `m1` section: older than the M1 frame suite")?;
    if !m1.get("ablation").is_none_or(Value::is_null) {
        return Err("an ablation run".into());
    }
    if m1.pointer("/switches/ribbons").and_then(Value::as_bool) != Some(true) {
        return Err("ribbons were not on (`--features all`)".into());
    }
    if r.params.get("buildings").and_then(Value::as_u64) != Some(GATE_BUILDINGS) {
        return Err(format!("not {GATE_BUILDINGS} buildings"));
    }
    if pstr(&r.params, "size") != Some(GATE_SIZE) {
        return Err(format!("not {GATE_SIZE}"));
    }
    if r.params.get("software_adapter").and_then(Value::as_bool) != Some(false) {
        return Err("a software adapter or unknown".into());
    }
    if pstr(&r.params, "mode") != Some("both") {
        return Err("no window run (`--mode both` is the gate)".into());
    }
    Ok(())
}

fn frame_rows(inputs: &Inputs, g: &mut Gate) {
    let frames: Vec<&Loaded> = inputs
        .base
        .reports
        .iter()
        .filter(|l| l.report.suite == "frame")
        .collect();
    let on_mac: Vec<&Loaded> = frames
        .iter()
        .copied()
        .filter(|l| is_m1_mac(inputs, &l.report))
        .collect();
    let (valid, invalid): (Vec<&Loaded>, Vec<&Loaded>) = on_mac
        .iter()
        .copied()
        .partition(|l| frame_problem(&l.report).is_ok());
    let (top, old) = newest(valid);
    let bad = newest(invalid).0;
    let problem = |g: &mut Row| {
        if let Some(b) = bad {
            g.status = Status::NotValid;
            g.source = b.file.clone();
            g.detail = format!(
                "the newest Mac frame report is not a gate run: {}",
                frame_problem(&b.report).err().unwrap_or_default()
            );
        } else {
            g.detail = "no frame report from the M1 Mac".into();
        }
    };

    // Frame time, window mode, 3D and 2D.
    for (id, what) in [
        ("frame_ms.window", "Frame time p99, window, 3D"),
        ("frame_ms.window.2d", "Frame time p99, window, 2D"),
    ] {
        let mut r = row(
            G_FRAME,
            what,
            mac_place(),
            "at most 16.6 ms (decision 0002), 1,000,000 buildings, 2560x1440",
            Status::Missing,
        );
        match top {
            None => problem(&mut r),
            Some(l) => match meas(&l.report, id) {
                None => {
                    r.status = Status::NotValid;
                    r.source = l.file.clone();
                    r.detail = format!("the report has no `{id}`");
                }
                Some(m) => {
                    fill(&mut r, l, m);
                    r.superseded = old.clone();
                }
            },
        }
        g.required.push(r);
    }

    // The four caps, 3D with 2D beside it.
    for (id, what) in CAPS {
        let mut r = row(G_CAPS, what, mac_place(), "", Status::Missing);
        match top {
            None => problem(&mut r),
            Some(l) => match meas(&l.report, id) {
                None => {
                    r.status = Status::NotValid;
                    r.source = l.file.clone();
                    r.detail = format!("the report has no `{id}`");
                }
                Some(m3) => {
                    fill(&mut r, l, m3);
                    let two_d_on = l
                        .report
                        .params
                        .pointer("/m1/switches/two_d")
                        .and_then(Value::as_bool)
                        == Some(true);
                    if two_d_on && meas(&l.report, &format!("{id}.2d")).is_none() {
                        r.status = Status::NotValid;
                        r.detail = format!("2D was on but the report has no `{id}.2d`");
                    }
                    if let Some(m2) = meas(&l.report, &format!("{id}.2d")) {
                        r.status = worst(r.status, verdict_status(m2.verdict));
                        r.value = format!(
                            "3D {}, 2D {}",
                            fmt_value(m3.value, &m3.unit),
                            fmt_value(m2.value, &m2.unit)
                        );
                    }
                    r.superseded = old.clone();
                }
            },
        }
        g.required.push(r);
    }

    // Ablations: information only, no budget.
    let full_off = top.and_then(|l| meas(&l.report, "frame_ms.offscreen").map(|m| (l, m.value)));
    let mut have_no_ribbons = false;
    for l in frames {
        let Some(name) = l
            .report
            .params
            .pointer("/m1/ablation")
            .and_then(Value::as_str)
        else {
            continue;
        };
        if name == "no-ribbons" && is_m1_mac(inputs, &l.report) {
            have_no_ribbons = true;
        }
        let off = meas(&l.report, "frame_ms.offscreen");
        let mut detail = off.map_or_else(
            || "no `frame_ms.offscreen` in the report".to_owned(),
            |m| format!("offscreen p99 {}", fmt_value(m.value, &m.unit)),
        );
        if let (Some(m), Some((fl, base))) = (off, full_off)
            && fl.report.host_label == l.report.host_label
        {
            let _ = write!(
                detail,
                "; full run {}; difference {:+.2} ms (full minus this run)",
                fmt_value(base, "ms"),
                base - m.value
            );
        }
        g.info.push(Info {
            what: format!("Frame ablation `{name}` (no budget)"),
            machine: format!(
                "{} ({} {})",
                l.report.host_label, l.report.host.os_name, l.report.host.arch
            ),
            detail,
            source: l.file.clone(),
        });
    }
    if !have_no_ribbons {
        g.info.push(Info {
            what: "Frame ablation `no-ribbons` (the cost of the ribbon pass)".into(),
            machine: String::new(),
            detail: "missing: no report from the M1 Mac (`--ablate --mode offscreen`)".into(),
            source: String::new(),
        });
    }
}

// ------------------------------------------------------------- determinism

fn det_rows(inputs: &Inputs, g: &mut Gate) {
    let all: Vec<&Loaded> = inputs
        .base
        .reports
        .iter()
        .filter(|l| l.report.suite == "links-determinism")
        .collect();
    for repo in DET_REPOS {
        let of_repo: Vec<&Loaded> = all
            .iter()
            .copied()
            .filter(|l| pstr(&l.report.params, "repo") == Some(repo))
            .collect();
        let mac: Vec<&Loaded> = of_repo
            .iter()
            .copied()
            .filter(|l| is_m1_mac(inputs, &l.report))
            .collect();
        let (top, old) = newest(mac);
        let mut r = row(
            G_DET,
            &format!("Two cold runs with links give an identical graph dump, {repo}"),
            mac_place(),
            "byte-identical dump (SDD 23.3)",
            Status::Missing,
        );
        let Some(l) = top else {
            r.detail = format!("no links determinism report for {repo} from the M1 Mac");
            g.required.push(r);
            continue;
        };
        r.machine = format!("{}: {}", l.report.host_label, machine_text(&l.report));
        r.commit = short(&l.report.atlas_commit).to_owned();
        r.source = l.file.clone();
        r.superseded = old;
        if let Some(h) = pstr(&l.report.params, "repo_head") {
            r.detail = format!("repository at {}", short(h));
        }
        let a = pstr(&l.report.params, "dump_blake3").filter(|h| is_hash(h));
        let b = pstr(&l.report.params, "dump_blake3_b").filter(|h| is_hash(h));
        let flag = meas(&l.report, "dump_identical").map(|m| m.value >= 1.0);
        match (a, b, flag) {
            (Some(a), Some(b), Some(f)) if (a == b) == f => {
                r.status = if f { Status::Pass } else { Status::Fail };
                r.value = if f { "identical" } else { "different" }.into();
            }
            (Some(_), Some(_), Some(_)) => {
                r.status = Status::NotValid;
                r.detail = "the hashes and `dump_identical` disagree".into();
            }
            _ => {
                r.status = Status::NotValid;
                r.detail = "needs both dump hashes and `dump_identical`".into();
            }
        }
        // Cross-system comparison at the same commit: shown, never a verdict.
        if let (Some(a), Some(head)) = (a, pstr(&l.report.params, "repo_head")) {
            let mut same = Vec::new();
            let mut differ = Vec::new();
            for o in &of_repo {
                if std::ptr::eq(*o, l) || pstr(&o.report.params, "repo_head") != Some(head) {
                    continue;
                }
                match pstr(&o.report.params, "dump_blake3") {
                    Some(h) if h == a => same.push(o.report.host_label.clone()),
                    Some(_) => differ.push(o.report.host_label.clone()),
                    None => {}
                }
            }
            same.sort();
            same.dedup();
            differ.sort();
            differ.dedup();
            if !same.is_empty() {
                let _ = write!(
                    r.detail,
                    "; same dump hash as {} at this commit",
                    same.join(", ")
                );
            }
            if !differ.is_empty() {
                let msg = format!(
                    "{repo}: the dump hash differs from {} at the same commit; that is a determinism bug to report, not shown as a failure here",
                    differ.join(", ")
                );
                g.warnings.push(msg);
                let _ = write!(r.detail, "; differs from {}", differ.join(", "));
            }
        }
        g.required.push(r);
    }
    for l in all {
        if is_m1_mac(inputs, &l.report)
            && DET_REPOS.contains(&pstr(&l.report.params, "repo").unwrap_or(""))
        {
            continue;
        }
        g.info.push(Info {
            what: format!(
                "Links determinism, {}",
                pstr(&l.report.params, "repo").unwrap_or("?")
            ),
            machine: format!(
                "{} ({} {})",
                l.report.host_label, l.report.host.os_name, l.report.host.arch
            ),
            detail: format!(
                "dump {}",
                if meas(&l.report, "dump_identical").is_some_and(|m| m.value >= 1.0) {
                    "identical across its two runs"
                } else {
                    "not shown identical"
                }
            ),
            source: l.file.clone(),
        });
    }
}

// ----------------------------------------------------- rows with no report

/// A required row whose report format does not exist yet.
fn pending(g: &mut Gate, group: &'static str, what: &str, place: &str, budget: &str, who: &str) {
    let mut r = row(group, what, place, budget, Status::Missing);
    r.detail = format!("no report format on `main` yet: {who}");
    g.required.push(r);
}

fn pending_rows(g: &mut Gate) {
    let mac = "M1 Mac, in the app";
    pending(
        g,
        G_TIME,
        "Selection to lit connections",
        mac,
        "under 16 ms (SDD 19), at 100,000 synthetic files",
        "story 10 prints the time",
    );
    pending(
        g,
        G_TIME,
        "Search: first results",
        mac,
        "within 30 ms of a keystroke (SDD 19), at 1,000,000 files",
        "story 04 measures inside the app",
    );
    pending(
        g,
        G_TIME,
        "Save to map, links on",
        mac,
        "within 150 ms (SDD 19); question 47 asks whether the target stands",
        "stories 01 and 09; `live_update` prints it for a copy of a repository",
    );
    pending(
        g,
        G_TIME,
        "Cold index with links, 10,000 files",
        mac,
        "under 5 s to full symbols and connections (SDD 19)",
        "story 01; `atlas-app --example open --links` prints it",
    );
    pending(
        g,
        G_TIME,
        "Warm start",
        mac,
        "window to interactive map under 1 s with an existing index (SDD 19)",
        "story 01; the links load at 1,000,000 files is open (QUESTIONS, graph load with links)",
    );
    pending(
        g,
        G_TIME,
        "Memory with the webview, 100,000 files",
        mac,
        "under 800 MB (SDD 19)",
        "no story measures it yet",
    );
    pending(
        g,
        G_TIME,
        "Memory with the webview, 1,000,000 files",
        mac,
        "under 1.8 GB (SDD 19)",
        "no story measures it yet",
    );
    pending(
        g,
        G_SIZE,
        "Index size without the parse cache",
        "pinned `linux` checkout, once C symbols and links exist",
        "under 15% of source from 100 MB of source; below that under 100 MB (decision 0041)",
        "`atlas index --json` carries the sizes; no bench report holds them",
    );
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
        unreadable: inputs.unreadable.clone(),
    };
    if !inputs.unreadable.is_empty() {
        g.warnings.push(format!(
            "report files that could not be read (truncated or another schema), so the rows they should fill may read missing: {}",
            inputs.unreadable.join(", ")
        ));
    }
    if inputs.base.hosts_missing {
        g.warnings.push(
            "hosts.toml was not found beside the reports: no host has a role, so no timing row can be filled".into(),
        );
    }
    accuracy_rows(inputs, &mut g);
    blast_rows(inputs, &mut g);
    frame_rows(inputs, &mut g);
    det_rows(inputs, &mut g);
    pending_rows(&mut g);
    // Keep the table groups in the order the page shows them.
    let order = [G_ACC, G_BLAST, G_FRAME, G_CAPS, G_DET, G_TIME, G_SIZE];
    g.required
        .sort_by_key(|r| order.iter().position(|o| *o == r.group));
    // Reports of suites the gate does not read, for information.
    for l in &inputs.base.reports {
        let s = l.report.suite.as_str();
        if matches!(
            s,
            "accuracy" | "blast-radius" | "frame" | "links-determinism"
        ) {
            continue;
        }
        g.info.push(Info {
            what: format!("{s} report (not read by the M2 gate)"),
            machine: format!(
                "{} ({} {})",
                l.report.host_label, l.report.host.os_name, l.report.host.arch
            ),
            detail: String::new(),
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
            "Nothing is failing, inconclusive, not valid or missing."
        } else {
            "The gate is **not complete**: see the warnings and the rows marked in bold."
        }
    );
    let _ = writeln!(
        s,
        "Scope (SDD 23.1; QUESTIONS 47 and 55 are open): the accuracy and blast radius rows are the gate as the SDD words it. The frame, cap, determinism, interface timing and index size rows are reported beside them; whether they are part of the gate is question 55, and its default is that a miss on frame time or a per-frame cap blocks. Accuracy rows use the targets inside the reports; question 47 asks whether those targets stand. This page decides neither. Timing rows are judged on the M1 Mac only (decision 0001); a number from the cloud container is shown under Information, never in a required row.\n"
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
            r.status.text(),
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
        let mut seen: BTreeMap<String, ()> = BTreeMap::new();
        for r in old {
            let line = format!(
                "- used {}; also found {}",
                cell(&r.source),
                r.superseded.join(", ")
            );
            if seen.insert(line.clone(), ()).is_none() {
                let _ = writeln!(s, "{line}");
            }
        }
    }

    let _ = writeln!(s, "\n## Information (no verdict)\n");
    if gate.info.is_empty() {
        let _ = writeln!(s, "None.");
    } else {
        let _ = writeln!(s, "| Item | Machine | Detail | Report |");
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
            "\nJSON files that are not reports (listed, not blocking): {}.",
            gate.skipped.join(", ")
        );
    }
    s
}

/// A fresh `GATE.md` with the generated part and empty hand-written sections.
pub fn skeleton(generated: &str) -> String {
    let mut s = String::from(
        "# M2 gate report\n\nThe M2 gate rows (SDD 23.1) and the interface rows beside them, each next to its budget, the machine it came from and whether it was measured or is still missing. The part between the markers is written by `atlas-bench gate --milestone m2` from the files in this folder and its sub-folders; the sections after it are written by hand and survive regeneration. The Mac steps are in `interface-run.md`.\n\n",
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
