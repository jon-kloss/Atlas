//! The M0 gate: required rows, judging and the page (#15).

use super::*;

/// The assembled gate: tables, counts and warnings.
#[derive(Debug)]
pub struct Gate {
    /// Rows of more than one render quality are present (#228).
    mixed_quality: bool,
    pub required: Vec<Row>,
    additional: Vec<Row>,
    informational: Vec<InfoRow>,
    docked: Vec<(String, String)>,
    transports: Vec<InfoRow>,
    warnings: Vec<String>,
    machine_notes: Vec<String>,
    used: Vec<String>,
    ignored: Vec<String>,
    skipped: Vec<String>,
}

#[derive(Debug, Clone)]
struct InfoRow {
    machine: String,
    what: String,
    value: String,
    /// Render quality (#228); empty for suites that do not draw.
    quality: String,
    source: String,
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

    /// True when nothing is failing, inconclusive, not valid, or missing
    /// without being an accepted gap. Accepted gaps do not make it complete
    /// in the sense of "measured"; they only do not block `--require-complete`.
    pub fn is_complete(&self) -> bool {
        let c = self.counts();
        c.fail + c.inconclusive + c.not_valid + c.missing == 0 && self.skipped.is_empty()
    }

    /// Warnings, in the order they are shown at the top of the generated part.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// One line with every count.
    pub fn summary(&self) -> String {
        let c = self.counts();
        format!(
            "{} required rows: {} pass, {} fail, {} inconclusive, {} not valid, {} missing, {} missing and accepted for M0 (decision 0017)",
            self.required.len(),
            c.pass,
            c.fail,
            c.inconclusive,
            c.not_valid,
            c.missing,
            c.accepted_missing
        )
    }
}

// --------------------------------------------------------------- required rows

/// What a required row asks for.
#[derive(Debug, Clone, Copy)]
enum Want {
    FrameP99,
    FrameMax,
    IndexTotal,
    Input,
    Overlay,
}

#[derive(Debug, Clone, Copy)]
enum Place {
    Role(Role),
    Os(Os),
}

struct Spec {
    group: &'static str,
    want: Want,
    place: Place,
}

/// The fixed list of required rows (SDD 19 and 23.1).
fn required_specs() -> Vec<Spec> {
    let mut v = Vec::new();
    for role in [Role::M1Reference, Role::IntelReference] {
        v.push(Spec {
            group: "Renderer",
            want: Want::FrameP99,
            place: Place::Role(role),
        });
        v.push(Spec {
            group: "Renderer",
            want: Want::FrameMax,
            place: Place::Role(role),
        });
    }
    for role in [Role::M1Reference, Role::IntelReference] {
        v.push(Spec {
            group: "Indexer",
            want: Want::IndexTotal,
            place: Place::Role(role),
        });
    }
    for os in Os::ALL {
        v.push(Spec {
            group: "Overlay and input",
            want: Want::Input,
            place: Place::Os(os),
        });
    }
    for os in Os::ALL {
        v.push(Spec {
            group: "Overlay and input",
            want: Want::Overlay,
            place: Place::Os(os),
        });
    }
    v
}

/// Decision 0017: every integrated-Intel row and every Linux row.
fn accepted_gap(place: Place) -> bool {
    matches!(
        place,
        Place::Role(Role::IntelReference) | Place::Os(Os::Linux)
    )
}

struct Expect {
    limit: f64,
    cmp: Comparison,
}

const FRAME_P99: Expect = Expect {
    limit: 16.6,
    cmp: Comparison::Le,
};
const FRAME_MAX: Expect = Expect {
    limit: 33.3,
    cmp: Comparison::Le,
};
const INDEX: Expect = Expect {
    limit: 45.0,
    cmp: Comparison::Le,
};
const INPUT: Expect = Expect {
    limit: 4.0,
    cmp: Comparison::Le,
};

impl Want {
    fn label(self) -> &'static str {
        match self {
            Want::FrameP99 => {
                "Frame time, 99th percentile, 1,000,000 buildings, 2560x1440, vsync off"
            }
            Want::FrameMax => "Frame time, slowest frame, same run",
            Want::IndexTotal => "Index the pinned linux checkout, cold",
            Want::Input => "Forwarded input latency, 99th percentile, `invoke` transport",
            Want::Overlay => "Web layer draws over the map and works",
        }
    }

    fn budget(self) -> &'static str {
        match self {
            Want::FrameP99 => "at most 16.6 ms (decision 0002)",
            Want::FrameMax => "at most 33.3 ms (decision 0002)",
            Want::IndexTotal => "at most 45 s (SDD 19, decision 0005)",
            Want::Input => "at most 4 ms, 10,000 events per kind (SDD 19, decision 0006)",
            Want::Overlay => "works (SDD 23.1)",
        }
    }
}

// ------------------------------------------------------------------ judging

fn fmt_ms(v: f64, unit: &str) -> String {
    format!("{v:.2} {unit}")
}

/// Counts and sizes without decimals, times with two.
fn fmt_value(v: f64, unit: &str) -> String {
    if matches!(unit, "count" | "bytes") {
        format!("{v:.0} {unit}")
    } else {
        fmt_ms(v, unit)
    }
}

fn stats_text(m: &Measurement) -> String {
    m.stats.as_ref().map_or_else(String::new, |s| {
        format!(
            "n {}, p50 {:.2}, p95 {:.2}, p99 {:.2}, max {:.2}",
            s.count, s.p50, s.p95, s.p99, s.max
        )
    })
}

fn gate_note(report: &Report) -> String {
    report
        .notes
        .iter()
        .find(|n| {
            n.starts_with("No gate verdict")
                || n.starts_with("Windowed run not measured")
                || n.starts_with("NOT VALID")
                || n.starts_with("No budget applied")
                || n.starts_with("Software adapter")
        })
        .cloned()
        .unwrap_or_default()
}

fn verdict_status(v: Verdict) -> Status {
    match v {
        Verdict::Pass => Status::Pass,
        Verdict::Fail => Status::Fail,
        Verdict::Inconclusive => Status::Inconclusive,
        Verdict::NoBudget => Status::NotValid,
    }
}

/// Judges one measurement of a report against the gate budget.
fn judge(report: &Report, id: &str, exp: &Expect, check_vsync: bool) -> Outcome {
    let Some(m) = report.measurements.iter().find(|m| m.id == id) else {
        let why = gate_note(report);
        return Outcome::new(
            Status::NotValid,
            format!("the report has no `{id}`. {why}").trim().to_owned(),
        );
    };
    let mut out = Outcome::new(Status::NotValid, "");
    out.value = match m.error {
        Some(e) => format!("{} ± {e:.2}", fmt_ms(m.value, &m.unit)),
        None => fmt_ms(m.value, &m.unit),
    };
    out.stats = stats_text(m);
    if check_vsync
        && report
            .gpu
            .as_ref()
            .is_some_and(|g| g.present_mode.eq_ignore_ascii_case("fifo"))
    {
        out.detail = "vsync was on (present mode Fifo): the run is not valid".into();
        return out;
    }
    if let Some(b) = &m.budget
        && (b.limit != exp.limit || b.comparison != exp.cmp)
    {
        out.detail = format!(
            "the budget in the report ({}) is not the gate budget ({})",
            b.limit, exp.limit
        );
        return out;
    }
    out.status = verdict_status(m.verdict);
    if m.verdict == Verdict::NoBudget {
        out.detail = format!("no gate verdict. {}", gate_note(report))
            .trim()
            .to_owned();
    } else if m.verdict == Verdict::Inconclusive {
        out.detail = "within the error bound of the limit".into();
    }
    out
}

/// The worst of several statuses: fail, inconclusive, not valid, then pass.
fn worst(a: Status, b: Status) -> Status {
    let rank = |s: Status| match s {
        Status::Fail => 3,
        Status::Inconclusive => 2,
        Status::NotValid => 1,
        _ => 0,
    };
    if rank(b) > rank(a) { b } else { a }
}

const KINDS: [&str; 3] = ["pointer", "wheel", "key"];

/// The `invoke` transport, synthetic events, worst of pointer, wheel and key,
/// and no lost event.
fn judge_input(report: &Report) -> Outcome {
    let mut status = Status::Pass;
    let mut lost_failed = false;
    let mut values = Vec::new();
    let mut details = Vec::new();
    for kind in KINDS {
        let id = format!("latency.invoke.synthetic.{kind}");
        let o = judge(report, &id, &INPUT, false);
        status = worst(status, o.status);
        if o.status == Status::NotValid && o.detail.starts_with("the report has no") {
            details.push(format!(
                "no synthetic `{kind}` latency (needs 10,000 events)"
            ));
        } else if o.status == Status::NotValid {
            details.push(format!("{kind}: no verdict (fewer than 10,000 events?)"));
        }
        values.push(format!("{kind} {}", o.value));
    }
    for kind in KINDS {
        let id = format!("lost.invoke.synthetic.{kind}");
        match report.measurements.iter().find(|m| m.id == id) {
            None => {
                status = worst(status, Status::NotValid);
                details.push(format!("no `{id}`: lost events not checked"));
            }
            Some(m) if m.value != 0.0 => {
                status = worst(status, Status::Fail);
                lost_failed = true;
                details.push(format!("{id} = {}: events were lost", m.value));
            }
            Some(_) => {}
        }
    }
    for m in &report.measurements {
        if m.id.starts_with("lost.invoke.real.") && m.value != 0.0 {
            status = worst(status, Status::Fail);
            lost_failed = true;
            details.push(format!("{} = {}: events were lost", m.id, m.value));
        }
    }
    // Decision 0026: a run whose gate transport was measured with the window
    // hidden or covered shows WebKit's throttling, not the shell: its
    // latencies give no verdict (not valid). Lost events stay a failure: an
    // event that never arrived is wrong however the window was placed.
    if crate::suites::input::has_window_warning(report, "invoke") {
        status = if lost_failed {
            Status::Fail
        } else {
            Status::NotValid
        };
        details.insert(
            0,
            "the window was hidden or covered during the invoke measurement (report WARNING; \
             decision 0026)"
                .to_owned(),
        );
    }
    if let Some(layering) = report.params.get("layering").and_then(|v| v.as_str()) {
        details.push(format!("layering {layering}"));
    }
    Outcome {
        status,
        value: values.join("; "),
        stats: String::new(),
        detail: details.join("; "),
    }
}

// --------------------------------------------------------------- the machine

pub(super) fn machine_text(r: &Report) -> String {
    let gib = r.host.memory_bytes as f64 / f64::from(1u32 << 30);
    let mut s = format!(
        "{} {}, {}, {} threads, {gib:.0} GiB",
        r.host.os_name, r.host.os_version, r.host.cpu_brand, r.host.logical_cores
    );
    if let Some(g) = &r.gpu {
        let _ = write!(s, "; GPU {} ({}, driver {})", g.name, g.backend, g.driver);
    }
    s
}

/// The render quality a report was measured at, for the gate tables. Empty
/// for suites that draw nothing; `unknown (M0 path)` for a drawing suite whose
/// report predates #228.
fn quality_text(r: &Report) -> String {
    if !matches!(r.suite.as_str(), "frame" | "shell-frame" | "webmap-frame") {
        return String::new();
    }
    match &r.render {
        None => UNKNOWN_QUALITY.to_owned(),
        Some(info) => match &info.reduced_from {
            Some(asked) => format!("{} (asked {asked}, reduced by the device)", info.label()),
            None => info.label(),
        },
    }
}

const UNKNOWN_QUALITY: &str = "unknown (M0 path)";

fn newest(mut c: Vec<&Loaded>) -> (Option<&Loaded>, Vec<&Loaded>) {
    c.sort_by(|a, b| {
        b.report
            .started_utc
            .cmp(&a.report.started_utc)
            .then_with(|| b.file.cmp(&a.file))
    });
    if c.is_empty() {
        return (None, c);
    }
    let first = c.remove(0);
    (Some(first), c)
}

fn row_from(
    spec_group: &'static str,
    want: Want,
    place: String,
    used: Option<&Loaded>,
    others: &[&Loaded],
    o: Outcome,
) -> Row {
    Row {
        group: spec_group,
        what: want.label().to_owned(),
        place,
        budget: want.budget().to_owned(),
        status: o.status,
        value: o.value,
        stats: o.stats,
        machine: used.map_or_else(String::new, |l| machine_text(&l.report)),
        commit: used.map_or_else(String::new, |l| l.report.atlas_commit.clone()),
        source: used.map_or_else(String::new, |l| l.file.clone()),
        detail: o.detail,
        quality: used.map_or_else(String::new, |l| quality_text(&l.report)),
        superseded: others
            .iter()
            .map(|l| format!("{} (started {})", l.file, l.report.started_utc))
            .collect(),
    }
}

/// Reports of `suite` from hosts whose role satisfies `keep`.
fn by_suite<'a>(
    inputs: &'a Inputs,
    suite: &str,
    keep: impl Fn(&Loaded) -> bool,
) -> Vec<&'a Loaded> {
    inputs
        .reports
        .iter()
        .filter(|l| l.report.suite == suite && keep(l))
        .collect()
}

/// Row for a frame or index measurement. `host_filter` selects the hosts.
fn judge_role_row(
    inputs: &Inputs,
    want: Want,
    keep: &dyn Fn(&Loaded) -> bool,
) -> (Outcome, Option<Loaded>, Vec<Loaded>) {
    let (suite, id, exp, vsync) = match want {
        Want::FrameP99 => ("frame", "frame_ms.window", &FRAME_P99, true),
        Want::FrameMax => ("frame", "frame_ms.window.max", &FRAME_MAX, true),
        Want::IndexTotal => ("index", "index_total_s", &INDEX, false),
        _ => unreachable!("not a role row"),
    };
    let mut cands = by_suite(inputs, suite, keep);
    let mut gate_less: Option<&Loaded> = None;
    if suite == "index" {
        // Only a run that carried the budget counts; warm and scaling runs
        // have none and are shown as informational rows.
        let has_budget = |l: &&Loaded| {
            l.report
                .measurements
                .iter()
                .any(|m| m.id == id && m.budget.is_some())
        };
        let (gated, rest): (Vec<_>, Vec<_>) = cands.iter().copied().partition(|l| has_budget(l));
        if gated.is_empty() {
            gate_less = newest(rest).0;
        }
        cands = gated;
    }
    let (first, mut rest) = newest(cands);
    // A newer report that is not valid must not hide an older one that gave a
    // verdict: prefer the newest report with a verdict.
    let mut used = first;
    if let Some(f) = first
        && judge(&f.report, id, exp, vsync).status == Status::NotValid
        && let Some(i) = rest
            .iter()
            .position(|l| judge(&l.report, id, exp, vsync).status != Status::NotValid)
    {
        let better = rest.remove(i);
        rest.insert(0, f);
        used = Some(better);
    }
    let others = rest;
    match used {
        Some(l) => (
            judge(&l.report, id, exp, vsync),
            Some(l.clone()),
            others.into_iter().cloned().collect(),
        ),
        None => match gate_less {
            Some(l) => (
                Outcome::new(
                    Status::NotValid,
                    format!(
                        "`{}` has no gate budget: needs the pinned linux commit, --cold and the default thread count",
                        l.file
                    ),
                ),
                Some(l.clone()),
                Vec::new(),
            ),
            None => (Outcome::new(Status::Missing, "no report"), None, Vec::new()),
        },
    }
}

// ------------------------------------------------------- hand-filled results

/// Text of the line that starts with `prefix` (after stripping `*` and `` ` ``).
fn line_after(text: &str, prefix: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let t = l.trim().replace(['*', '`'], "");
        t.trim().strip_prefix(prefix).map(|r| r.trim().to_owned())
    })
}

/// The value of a `| Item | value |` row of the machine table.
fn table_cell(text: &str, item: &str) -> String {
    for l in text.lines() {
        let cells: Vec<&str> = l.split('|').map(str::trim).collect();
        if cells.len() >= 3 && cells[1].eq_ignore_ascii_case(item) {
            return cells[2].replace('`', "");
        }
    }
    String::new()
}

fn judge_overlay_file(os: Os, text: Option<&String>) -> (Outcome, String, String) {
    let Some(text) = text else {
        return (
            Outcome::new(Status::Missing, "no result file"),
            String::new(),
            String::new(),
        );
    };
    let prefix = format!("Overlay works on {}:", os.name());
    let host = table_cell(text, "Host label");
    let commit = table_cell(text, "Commit");
    let Some(verdict) = line_after(text, &prefix) else {
        return (
            Outcome::new(Status::Missing, "no verdict line"),
            host,
            commit,
        );
    };
    let lower = verdict.to_ascii_lowercase();
    if lower.is_empty() || lower.contains("yes / no / partly") {
        return (
            Outcome::new(Status::Missing, "result file not filled in yet"),
            host,
            commit,
        );
    }
    let first = lower
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or("")
        .to_owned();
    let mut o = match first.as_str() {
        "yes" => Outcome::new(Status::Pass, "hand-filled result"),
        "partly" => Outcome::new(Status::Fail, "hand-filled result: partly"),
        "no" => Outcome::new(Status::Fail, "hand-filled result: no"),
        _ => Outcome::new(
            Status::NotValid,
            format!("verdict not understood: {verdict}"),
        ),
    };
    if o.status == Status::Pass && host.is_empty() {
        o = Outcome::new(
            Status::NotValid,
            "verdict is yes but the Host label is empty",
        );
    }
    o.value = verdict;
    (o, host, commit)
}

// --------------------------------------------------------------------- build

/// Builds the gate from the inputs. Pure: no clock, no file access.
pub fn build(inputs: &Inputs) -> Gate {
    let mut warnings = Vec::new();
    let mut machine_notes = Vec::new();
    if inputs.hosts_missing {
        warnings.push(
            "`hosts.toml` was not found: no report can be matched to a role, so every row is missing."
                .to_owned(),
        );
    }

    // A JSON file that cannot be read as a report must not look like a run
    // that never happened.
    for f in &inputs.skipped {
        warnings.push(format!(
            "`{f}` could not be read as a report (unreadable, truncated or not a report). Any rows it should fill read missing; re-run the benchmark or restore the file, or delete it if it is not a report."
        ));
    }

    // Reports that count: not a self-test, and from a host listed in hosts.toml.
    let mut ignored = Vec::new();
    let mut counted: Vec<&Loaded> = Vec::new();
    for l in &inputs.reports {
        if l.report.suite == "selftest" {
            continue;
        }
        // A diagnostic input run (non-default options, #50) never fills a row.
        if crate::suites::input::is_diagnostic(&l.report) {
            ignored.push(format!(
                "{} (diagnostic input run: {}; not a gate run)",
                l.file,
                l.report.params["diagnostic"]
                    .as_array()
                    .map(|d| d
                        .iter()
                        .filter_map(|v| v.as_str())
                        .collect::<Vec<_>>()
                        .join(", "))
                    .unwrap_or_default()
            ));
            continue;
        }
        if inputs.hosts.role(&l.report.host_label).is_some() {
            counted.push(l);
        } else {
            ignored.push(format!(
                "{} (host label `{}` is not in hosts.toml)",
                l.file, l.report.host_label
            ));
        }
    }
    let counted_inputs = Inputs {
        reports: counted.iter().map(|l| (*l).clone()).collect(),
        skipped: Vec::new(),
        hosts: inputs.hosts.clone(),
        notes_files: BTreeMap::new(),
        hosts_missing: inputs.hosts_missing,
    };
    let inputs_c = &counted_inputs;

    // Required rows.
    let mut required = Vec::new();
    for spec in required_specs() {
        let accepted = accepted_gap(spec.place);
        let place_text = match spec.place {
            Place::Role(r) => format!("{} machine", r.name()),
            Place::Os(os) => os.name().to_owned(),
        };
        let mut row = match (spec.want, spec.place) {
            (Want::FrameP99 | Want::FrameMax | Want::IndexTotal, Place::Role(role)) => {
                let keep =
                    move |l: &Loaded| inputs_c.hosts.role(&l.report.host_label) == Some(role);
                let (o, used, others) = judge_role_row(inputs_c, spec.want, &keep);
                let others_ref: Vec<&Loaded> = others.iter().collect();
                row_from(
                    spec.group,
                    spec.want,
                    place_text,
                    used.as_ref(),
                    &others_ref,
                    o,
                )
            }
            (Want::Input, Place::Os(os)) => {
                let cands = by_suite(inputs_c, "input", |l| Os::of(&l.report) == os);
                let (first, mut others) = newest(cands);
                // As for the frame rows: a newer report that is not valid
                // (for instance a hidden-window run, decision 0026) must not
                // hide an older one that gave a verdict.
                let mut used = first;
                if let Some(f) = first
                    && judge_input(&f.report).status == Status::NotValid
                    && let Some(i) = others
                        .iter()
                        .position(|l| judge_input(&l.report).status != Status::NotValid)
                {
                    let better = others.remove(i);
                    others.insert(0, f);
                    used = Some(better);
                }
                let o = used.map_or_else(
                    || Outcome::new(Status::Missing, "no report"),
                    |l| judge_input(&l.report),
                );
                row_from(spec.group, spec.want, place_text, used, &others, o)
            }
            (Want::Overlay, Place::Os(os)) => {
                let file = format!("overlay-{}.md", os.stem());
                let (o, host, commit) = if os == Os::Linux {
                    (
                        Outcome::new(Status::Missing, "no result file"),
                        String::new(),
                        String::new(),
                    )
                } else {
                    let mut r = judge_overlay_file(os, inputs.notes_files.get(&file));
                    if r.0.status == Status::Pass {
                        let listed = inputs.hosts.role(&r.1).is_some();
                        let other_os = inputs
                            .reports
                            .iter()
                            .find(|l| l.report.host_label == r.1)
                            .is_some_and(|l| Os::of(&l.report) != os);
                        if !listed {
                            r.0 = Outcome::new(
                                Status::NotValid,
                                format!("Host label `{}` is not in hosts.toml", r.1),
                            );
                        } else if other_os {
                            r.0 = Outcome::new(
                                Status::NotValid,
                                format!("host `{}` does not run {}", r.1, os.name()),
                            );
                        }
                    }
                    r
                };
                let mut row = row_from(spec.group, spec.want, place_text, None, &[], o);
                if !host.is_empty() {
                    row.machine = format!("host `{host}`");
                }
                row.commit = commit;
                row.source = if row.status == Status::Missing {
                    String::new()
                } else {
                    file
                };
                row
            }
            _ => unreachable!("required_specs pairs wants with places"),
        };
        if row.status == Status::Missing && accepted {
            row.status = Status::AcceptedMissing;
            row.detail = match (spec.place, spec.want) {
                (Place::Os(Os::Linux), Want::Overlay) => {
                    "no Linux desktop; the cloud container result in `overlay-linux.md` (overlay does not composite, Xvfb, software renderer) is not the required machine".into()
                }
                (Place::Os(Os::Linux), _) => "no Linux desktop".into(),
                _ => "no integrated-Intel reference laptop".into(),
            };
        }
        required.push(row);
    }

    // Machine notes: reference machine against SDD 19.
    let mut seen = BTreeSet::new();
    for l in &counted {
        let label = &l.report.host_label;
        if !seen.insert(label.clone()) {
            continue;
        }
        let role = inputs.hosts.role(label);
        let gib = l.report.host.memory_bytes as f64 / f64::from(1u32 << 30);
        if role == Some(Role::M1Reference) && (gib - 8.0).abs() > 0.6 {
            machine_notes.push(format!(
                "Host `{label}` (m1-reference) reports {gib:.0} GiB of memory; SDD 19 names an M1 MacBook Air with 8 GB. State the difference in the hand-written section on deviations."
            ));
        }
        if role == Some(Role::M1Reference)
            && !l.report.host.arch.to_ascii_lowercase().contains("arm")
            && !l.report.host.arch.to_ascii_lowercase().contains("aarch")
        {
            machine_notes.push(format!(
                "Host `{label}` (m1-reference) reports CPU architecture `{}`, not Apple silicon.",
                l.report.host.arch
            ));
        }
    }

    // Mixed commits.
    let mut commits: BTreeSet<&str> = counted
        .iter()
        .map(|l| l.report.atlas_commit.as_str())
        .collect();
    commits.extend(
        required
            .iter()
            .filter(|r| r.group == "Overlay and input" && r.source.ends_with(".md"))
            .map(|r| r.commit.as_str())
            .filter(|c| !c.is_empty()),
    );
    if commits.len() > 1 {
        warnings.push(format!(
            "Reports come from {} different commits ({}). Numbers from different commits are not directly comparable; re-run on one commit before judging the gate.",
            commits.len(),
            commits.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(", ")
        ));
    }

    // Additional machines (role other): the same measurements, never filling a reference row.
    let mut additional = Vec::new();
    let others: BTreeSet<&str> = counted
        .iter()
        .map(|l| l.report.host_label.as_str())
        .filter(|h| inputs.hosts.role(h) == Some(Role::Other))
        .collect();
    for host in others {
        let keep_host = |l: &Loaded| l.report.host_label == host;
        for want in [Want::FrameP99, Want::FrameMax, Want::IndexTotal] {
            let (o, used, others) = judge_role_row(inputs_c, want, &keep_host);
            if o.status == Status::Missing {
                continue;
            }
            let others_ref: Vec<&Loaded> = others.iter().collect();
            additional.push(row_from(
                "Additional",
                want,
                format!("`{host}` (other)"),
                used.as_ref(),
                &others_ref,
                o,
            ));
        }
        let (used, others) = newest(by_suite(inputs_c, "input", |l| l.report.host_label == host));
        if let Some(l) = used {
            let o = judge_input(&l.report);
            additional.push(row_from(
                "Additional",
                Want::Input,
                format!("`{host}` (other)"),
                Some(l),
                &others,
                o,
            ));
        }
    }

    // Informational rows.
    let mut informational = Vec::new();
    for l in &counted {
        let r = &l.report;
        let machine = format!("`{}`", r.host_label);
        let mut add = |m: &Measurement| {
            informational.push(InfoRow {
                machine: machine.clone(),
                what: format!("{}: {}", r.suite, m.id),
                quality: quality_text(r),
                value: format!(
                    "{}{}",
                    fmt_value(m.value, &m.unit),
                    m.stats
                        .as_ref()
                        .map_or_else(String::new, |s| format!(" (max {:.2})", s.max))
                ),
                source: l.file.clone(),
            });
        };
        match r.suite.as_str() {
            "frame" => r
                .measurements
                .iter()
                .filter(|m| {
                    matches!(
                        m.id.as_str(),
                        "frame_ms.offscreen"
                            | "gpu_pass_ms"
                            | "select_ms"
                            | "instances.max"
                            | "draw_calls.max"
                    )
                })
                .for_each(&mut add),
            "webmap-frame" => r.measurements.iter().for_each(&mut add),
            "shell-frame" => r
                .measurements
                .iter()
                .filter(|m| m.id.starts_with("frame_ms"))
                .for_each(&mut add),
            "index" => r
                .measurements
                .iter()
                .filter(|m| matches!(m.id.as_str(), "index_total_s" | "budget_share"))
                .for_each(&mut add),
            "input" => r
                .measurements
                .iter()
                .filter(|m| {
                    m.id.starts_with("latency.") && !m.id.starts_with("latency.invoke.synthetic.")
                })
                .for_each(&mut add),
            _ => {}
        }
    }

    // Input latency, the three transports side by side (synthetic events).
    let mut transports = Vec::new();
    for l in counted.iter().filter(|l| l.report.suite == "input") {
        for t in ["invoke", "post-message", "websocket"] {
            let parts: Vec<String> = KINDS
                .iter()
                .filter_map(|kind| {
                    let id = format!("latency.{t}.synthetic.{kind}");
                    let m = l.report.measurements.iter().find(|m| m.id == id)?;
                    let verdict = match m.verdict {
                        Verdict::Pass => "pass",
                        Verdict::Fail => "FAIL",
                        Verdict::Inconclusive => "INCONCLUSIVE",
                        Verdict::NoBudget => "no verdict",
                    };
                    Some(format!("{kind} {} ({verdict})", fmt_ms(m.value, &m.unit)))
                })
                .collect();
            transports.push(InfoRow {
                quality: String::new(),
                machine: format!("`{}`", l.report.host_label),
                what: if t == "invoke" {
                    "invoke (gate row)".into()
                } else {
                    t.to_owned()
                },
                value: if parts.is_empty() {
                    "not measured".into()
                } else {
                    parts.join("; ")
                },
                source: l.file.clone(),
            });
        }
    }

    // Docked layout (informational).
    let mut docked = Vec::new();
    for os in Os::ALL {
        let file = format!("docked-{}.md", os.stem());
        let text = inputs.notes_files.get(&file).map_or_else(
            || "no result file".to_owned(),
            |t| {
                let prefix = format!("Self-test on {}:", os.name());
                let line = line_after(t, &prefix).unwrap_or_default();
                if line.is_empty() || line.contains("measured / assumed / does not work") {
                    "not filled in yet".to_owned()
                } else {
                    line
                }
            },
        );
        docked.push((os.name().to_owned(), format!("{text} (`{file}`)")));
    }

    let used = counted
        .iter()
        .map(|l| {
            format!(
                "{} (host `{}`, suite `{}`, started {}, commit `{}`)",
                l.file,
                l.report.host_label,
                l.report.suite,
                l.report.started_utc,
                l.report.atlas_commit
            )
        })
        .collect();

    // Rows measured at different render qualities are not comparable: say so
    // and mark every quality cell (see `quality_cell`).
    let mut qualities: Vec<&str> = required
        .iter()
        .chain(&additional)
        .map(|r| r.quality.as_str())
        .chain(informational.iter().map(|r| r.quality.as_str()))
        .filter(|q| !q.is_empty())
        .collect();
    qualities.sort_unstable();
    qualities.dedup();
    if qualities.len() > 1 {
        warnings.push(format!(
            "Rows were measured at different render qualities ({}). Do not compare their numbers across rows; the Quality column is in bold.",
            qualities.join(", ")
        ));
    }
    let mixed = qualities.len() > 1;

    Gate {
        mixed_quality: mixed,
        required,
        additional,
        informational,
        docked,
        transports,
        warnings,
        machine_notes,
        used,
        ignored,
        skipped: inputs.skipped.clone(),
    }
}

/// The generated Markdown, without the markers.
pub fn render(gate: &Gate) -> String {
    let mut s = String::new();
    let c = gate.counts();
    let _ = writeln!(s, "## Summary\n");
    let _ = writeln!(s, "{}.\n", gate.summary());
    let _ = writeln!(
        s,
        "Rows that read `missing` were not measured. They are not passing. {}\n",
        if gate.is_complete() {
            "Nothing is failing, inconclusive, not valid or missing without being an accepted gap, and every JSON file was read."
        } else {
            "The gate is **not complete**: see the warnings and the rows marked in bold."
        }
    );
    if c.accepted_missing > 0 {
        let _ = writeln!(
            s,
            "Accepted gaps (decision 0017) are the integrated-Intel reference rows and all Linux rows. They are still missing and are owed before 1.0.\n"
        );
    }
    let _ = writeln!(
        s,
        "Host labels and roles come from `hosts.toml` in this folder. The labels there (`m1-mac`, `win-6700xt`) are examples that Jon may change; rename the label in `hosts.toml` to match the files, never the files to match the roles.\n"
    );
    for w in &gate.warnings {
        let _ = writeln!(s, "> **WARNING:** {w}\n");
    }
    for n in &gate.machine_notes {
        let _ = writeln!(s, "> **Machine note:** {n}\n");
    }

    let _ = writeln!(s, "## Required rows\n");
    let mut group = "";
    for r in &gate.required {
        if r.group != group {
            group = r.group;
            let _ = writeln!(s, "\n### {group}\n");
            let _ = writeln!(
                s,
                "| Measurement | Machine or system | Budget | Value | Statistics | Quality | Status | Detail | Machine facts | Commit | Report |"
            );
            let _ = writeln!(
                s,
                "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
            );
        }
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            cell(&r.what),
            cell(&r.place),
            cell(&r.budget),
            cell(&r.value),
            cell(&r.stats),
            quality_cell(&r.quality, gate.mixed_quality),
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

    let superseded: Vec<&Row> = gate
        .required
        .iter()
        .chain(&gate.additional)
        .filter(|r| !r.superseded.is_empty())
        .collect();
    if !superseded.is_empty() {
        let _ = writeln!(s, "\n### Older reports not used\n");
        for r in superseded {
            let _ = writeln!(
                s,
                "- {} ({}): used `{}`; also found {}",
                r.what,
                r.place,
                cell(&r.source),
                r.superseded.join(", ")
            );
        }
    }

    let _ = writeln!(s, "\n## Additional machines\n");
    if gate.additional.is_empty() {
        let _ = writeln!(s, "No report from a machine with role `other`.");
    } else {
        let _ = writeln!(
            s,
            "Machines with role `other` never fill a reference row. Their numbers are shown here for information, with the report's own verdict against the same budget.\n"
        );
        let _ = writeln!(
            s,
            "| Measurement | Machine | Value | Statistics | Quality | Status | Detail | Machine facts | Commit | Report |"
        );
        let _ = writeln!(
            s,
            "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
        );
        for r in &gate.additional {
            let _ = writeln!(
                s,
                "| {} | {} | {} | {} | {} | {} | {} | {} | `{}` | `{}` |",
                cell(&r.what),
                cell(&r.place),
                cell(&r.value),
                cell(&r.stats),
                quality_cell(&r.quality, gate.mixed_quality),
                r.status.text(),
                cell(&r.detail),
                cell(&r.machine),
                cell(&r.commit),
                cell(&r.source)
            );
        }
    }

    let _ = writeln!(s, "\n## Input latency by transport\n");
    if gate.transports.is_empty() {
        let _ = writeln!(s, "No input report.");
    } else {
        let _ = writeln!(
            s,
            "Synthetic events, 99th percentile, budget 4 ms. Only `invoke` is the gate row; the other transports are shown so a failing `invoke` next to a passing one is visible.\n"
        );
        let _ = writeln!(
            s,
            "| Machine | Transport | p99 per kind (verdict) | Report |\n| --- | --- | --- | --- |"
        );
        for r in &gate.transports {
            let _ = writeln!(
                s,
                "| {} | {} | {} | `{}` |",
                r.machine,
                r.what,
                cell(&r.value),
                cell(&r.source)
            );
        }
    }

    let _ = writeln!(s, "\n## Informational (no verdict)\n");
    if gate.informational.is_empty() {
        let _ = writeln!(s, "None measured.");
    } else {
        let _ = writeln!(
            s,
            "| Machine | Measurement | Value | Quality | Report |\n| --- | --- | --- | --- | --- |"
        );
        for r in &gate.informational {
            let _ = writeln!(
                s,
                "| {} | {} | {} | {} | `{}` |",
                r.machine,
                cell(&r.what),
                cell(&r.value),
                quality_cell(&r.quality, gate.mixed_quality),
                cell(&r.source)
            );
        }
    }

    let _ = writeln!(s, "\n## Docked layout (hand-filled, not a required row)\n");
    let _ = writeln!(s, "| System | Result |\n| --- | --- |");
    for (os, text) in &gate.docked {
        let _ = writeln!(s, "| {os} | {} |", cell(text));
    }

    let _ = writeln!(s, "\n## Files\n");
    if gate.used.is_empty() {
        let _ = writeln!(s, "No report files were used.");
    } else {
        let _ = writeln!(s, "Reports read:\n");
        for u in &gate.used {
            let _ = writeln!(s, "- {u}");
        }
    }
    if !gate.ignored.is_empty() {
        let _ = writeln!(s, "\nReports ignored (they fill no row):\n");
        for u in &gate.ignored {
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
        "# M0 gate report\n\nEvery gate number beside its budget (SDD 19 and 23.1), the machine it came from and whether it was measured or is still missing. The part between the markers is written by `atlas-bench gate` from the report files in this folder; the sections after it are written by hand and survive regeneration.\n\n",
    );
    s.push_str(BEGIN);
    s.push('\n');
    s.push_str(generated);
    s.push_str(END);
    s.push('\n');
    for h in HAND_SECTIONS {
        let _ = write!(s, "\n## {h}\n\n");
    }
    s
}

/// Writes `out`: a fresh file or the existing one with its generated part replaced.
pub fn write(gate: &Gate, out: &Path) -> Result<()> {
    write_with(out, &render(gate), skeleton)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_verdict_parsing() {
        let t = |v: &str| {
            format!("| Host label | m1-mac |\n\n## Verdict\n\nOverlay works on macOS: {v}\n")
        };
        let o = |v: &str| judge_overlay_file(Os::MacOs, Some(&t(v))).0.status;
        assert_eq!(
            o("yes / no / partly. If no layering mode works"),
            Status::Missing
        );
        assert_eq!(o("**yes**"), Status::Pass);
        assert_eq!(o("partly: child only"), Status::Fail);
        assert_eq!(o("no"), Status::Fail);
        assert_eq!(o("maybe"), Status::NotValid);
        let empty_host = "| Host label | |\n\nOverlay works on macOS: yes\n".to_owned();
        assert_eq!(
            judge_overlay_file(Os::MacOs, Some(&empty_host)).0.status,
            Status::NotValid
        );
    }
}
