//! The gate report command on fixture report sets (#15).

use std::path::{Path, PathBuf};
use std::process::Command;

use atlas_bench::gate::{self, Status};
use atlas_bench::{Budget, Comparison, GpuInfo, HostInfo, Measurement, Report, Stats, Verdict};

const HOSTS: &str = "\
[[host]]
label = 'm1-mac'
role = 'm1-reference'
[[host]]
label = 'win-6700xt'
role = 'other'
[[host]]
label = 'lin-box'
role = 'other'
";

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("atlas-gate-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("hosts.toml"), HOSTS).unwrap();
    d
}

fn report(suite: &str, label: &str, os: &str, commit: &str, started: &str) -> Report {
    Report {
        schema_version: 2,
        atlas_commit: commit.into(),
        suite: suite.into(),
        host_label: label.into(),
        started_utc: started.into(),
        host: HostInfo {
            os_name: os.into(),
            os_version: "1".into(),
            kernel: "1".into(),
            arch: "arm64".into(),
            cpu_brand: "cpu".into(),
            physical_cores: Some(8),
            logical_cores: 8,
            memory_bytes: 8 << 30,
        },
        gpu: Some(GpuInfo {
            name: "gpu".into(),
            vendor: 0,
            device: 0,
            device_type: "IntegratedGpu".into(),
            backend: "Metal".into(),
            driver: "d".into(),
            driver_info: String::new(),
            present_mode: "Immediate".into(),
            surface_width: 2560,
            surface_height: 1440,
        }),
        render: None,
        params: serde_json::json!({}),
        measurements: vec![],
        notes: vec![],
    }
}

fn budget(limit: f64) -> Option<Budget> {
    Some(Budget {
        limit,
        comparison: Comparison::Le,
        source: "t".into(),
    })
}

fn stats(p99: f64) -> Stats {
    Stats {
        count: 3600,
        mean: p99,
        p50: p99,
        p95: p99,
        p99,
        max: p99,
        min: p99,
    }
}

fn frame(label: &str, os: &str, p99: f64, max: f64, commit: &str, started: &str) -> Report {
    let mut r = report("frame", label, os, commit, started);
    r.measurements = vec![
        Measurement::new("frame_ms.window", "ms", p99, budget(16.6), Some(stats(p99))),
        Measurement::new("frame_ms.window.max", "ms", max, budget(33.3), None),
    ];
    r
}

fn index(label: &str, os: &str, secs: f64, gated: bool, commit: &str, started: &str) -> Report {
    let mut r = report("index", label, os, commit, started);
    r.measurements = vec![Measurement::new(
        "index_total_s",
        "s",
        secs,
        if gated { budget(45.0) } else { None },
        None,
    )];
    r
}

fn input(label: &str, os: &str, p99: f64, err: f64, commit: &str) -> Report {
    let mut r = report("input", label, os, commit, "2026-12-12T10:00:00Z");
    for kind in ["pointer", "wheel", "key"] {
        r.measurements.push(Measurement::with_error(
            &format!("latency.invoke.synthetic.{kind}"),
            "ms",
            p99,
            err,
            budget(4.0),
            Some(stats(p99)),
        ));
        r.measurements.push(Measurement::new(
            &format!("lost.invoke.synthetic.{kind}"),
            "count",
            0.0,
            budget(0.0),
            None,
        ));
    }
    r
}

fn put(d: &Path, name: &str, r: &Report) {
    std::fs::write(d.join(name), r.to_json().unwrap()).unwrap();
}

fn build(d: &Path) -> gate::Gate {
    gate::build(&gate::load(d, None).unwrap())
}

fn row<'a>(g: &'a gate::Gate, what: &str, place: &str) -> &'a gate::Row {
    g.required
        .iter()
        .find(|r| r.what.contains(what) && r.place.contains(place))
        .unwrap_or_else(|| panic!("no row {what} / {place}"))
}

#[test]
fn empty_folder_lists_every_required_row_as_missing() {
    let d = dir("empty");
    let g = build(&d);
    assert_eq!(g.required.len(), 12);
    assert!(
        g.required
            .iter()
            .all(|r| matches!(r.status, Status::Missing | Status::AcceptedMissing))
    );
    let c = g.counts();
    assert_eq!(c.pass, 0);
    // Intel (frame x2, index) and Linux (input, overlay) are accepted gaps.
    assert_eq!(c.accepted_missing, 5);
    assert_eq!(c.missing, 7);
    assert!(!g.is_complete());
    let md = gate::render(&g);
    assert!(md.contains("**MISSING**"));
    assert!(md.contains("missing (accepted for M0, decision 0017)"));
    assert!(md.contains("12 required rows: 0 pass"));
}

#[test]
fn one_machine_fills_only_its_own_rows_and_other_never_fills_a_reference_row() {
    let d = dir("roles");
    put(
        &d,
        "win-6700xt-frame.json",
        &frame(
            "win-6700xt",
            "Windows",
            5.0,
            9.0,
            "aaa",
            "2026-12-12T10:00:00Z",
        ),
    );
    put(
        &d,
        "win-6700xt-index-cold.json",
        &index(
            "win-6700xt",
            "Windows",
            20.0,
            true,
            "aaa",
            "2026-12-12T10:00:00Z",
        ),
    );
    let g = build(&d);
    for what in ["99th percentile, 1,000,000", "slowest frame"] {
        assert_eq!(row(&g, what, "m1-reference").status, Status::Missing);
        assert_eq!(
            row(&g, what, "intel-reference").status,
            Status::AcceptedMissing
        );
    }
    assert_eq!(
        row(&g, "Index the pinned", "m1-reference").status,
        Status::Missing
    );
    assert_eq!(g.counts().pass, 0);
    let md = gate::render(&g);
    assert!(md.contains("## Additional machines"));
    assert!(md.contains("`win-6700xt` (other)"));

    put(
        &d,
        "m1-mac-frame.json",
        &frame("m1-mac", "macOS", 12.0, 20.0, "aaa", "2026-12-12T10:00:00Z"),
    );
    let g = build(&d);
    assert_eq!(
        row(&g, "99th percentile, 1,000,000", "m1-reference").status,
        Status::Pass
    );
    assert_eq!(
        row(&g, "slowest frame", "m1-reference").status,
        Status::Pass
    );
    assert_eq!(
        row(&g, "Index the pinned", "m1-reference").status,
        Status::Missing
    );
}

#[test]
fn fail_not_valid_and_inconclusive_are_shown_and_counted() {
    let d = dir("bad");
    // Frame p99 over budget: fail. Index without a gate budget: not valid.
    let mut f = frame("m1-mac", "macOS", 20.0, 40.0, "aaa", "2026-12-12T10:00:00Z");
    f.measurements[0].verdict = Verdict::Fail;
    f.measurements[1].verdict = Verdict::Fail;
    put(&d, "m1-mac-frame.json", &f);
    put(
        &d,
        "m1-mac-index-warm.json",
        &index(
            "m1-mac",
            "macOS",
            10.0,
            false,
            "aaa",
            "2026-12-12T10:00:00Z",
        ),
    );
    // Input within its error of the limit: inconclusive (macOS). Windows: vsync is irrelevant, passes.
    put(
        &d,
        "m1-mac-input.json",
        &input("m1-mac", "macOS", 4.1, 0.5, "aaa"),
    );
    put(
        &d,
        "win-6700xt-input.json",
        &input("win-6700xt", "Windows", 1.0, 0.2, "aaa"),
    );
    let g = build(&d);
    assert_eq!(
        row(&g, "99th percentile, 1,000,000", "m1-reference").status,
        Status::Fail
    );
    assert_eq!(
        row(&g, "Index the pinned", "m1-reference").status,
        Status::NotValid
    );
    assert_eq!(
        row(&g, "Forwarded input", "macOS").status,
        Status::Inconclusive
    );
    assert_eq!(row(&g, "Forwarded input", "Windows").status, Status::Pass);
    let md = gate::render(&g);
    assert!(md.contains("## Input latency by transport"));
    assert!(md.contains("invoke (gate row)"));
    assert!(md.contains("post-message | not measured"));
    let c = g.counts();
    assert_eq!((c.fail, c.not_valid, c.inconclusive, c.pass), (2, 1, 1, 1));
    assert!(!g.is_complete());
}

#[test]
fn vsync_and_no_budget_frame_runs_are_not_valid() {
    let d = dir("vsync");
    let mut f = frame("m1-mac", "macOS", 5.0, 9.0, "aaa", "2026-12-12T10:00:00Z");
    f.gpu.as_mut().unwrap().present_mode = "Fifo".into();
    f.measurements[0].verdict = Verdict::Fail;
    f.measurements[1].verdict = Verdict::Fail;
    put(&d, "m1-mac-frame.json", &f);
    let g = build(&d);
    let r = row(&g, "99th percentile, 1,000,000", "m1-reference");
    assert_eq!(r.status, Status::NotValid);
    assert!(r.detail.contains("vsync"));

    let mut f = frame("m1-mac", "macOS", 5.0, 9.0, "aaa", "2026-12-12T10:00:00Z");
    f.measurements[0].budget = None;
    f.measurements[0].verdict = Verdict::NoBudget;
    f.notes
        .push("No gate verdict for the window: software adapter.".into());
    put(&d, "m1-mac-frame.json", &f);
    let r = build(&d);
    let r = row(&r, "99th percentile, 1,000,000", "m1-reference");
    assert_eq!(r.status, Status::NotValid);
    assert!(r.detail.contains("software adapter"));
}

#[test]
fn a_changed_budget_in_a_report_is_not_accepted() {
    let d = dir("budget");
    let mut f = frame("m1-mac", "macOS", 18.0, 9.0, "aaa", "2026-12-12T10:00:00Z");
    f.measurements[0].budget = budget(20.0);
    f.measurements[0].verdict = Verdict::Pass;
    put(&d, "m1-mac-frame.json", &f);
    let g = build(&d);
    assert_eq!(
        row(&g, "99th percentile, 1,000,000", "m1-reference").status,
        Status::NotValid
    );
}

#[test]
fn mixed_commits_warn_and_duplicates_use_the_newest() {
    let d = dir("mixed");
    put(
        &d,
        "m1-mac-frame.json",
        &frame("m1-mac", "macOS", 12.0, 20.0, "aaa", "2026-12-12T10:00:00Z"),
    );
    // A second frame report for the same host, newer, from another commit and failing.
    let mut newer = frame("m1-mac", "macOS", 30.0, 40.0, "bbb", "2026-12-13T10:00:00Z");
    newer.measurements[0].verdict = Verdict::Fail;
    put(&d, "m1-mac-frame-again.json", &newer);
    let g = build(&d);
    let r = row(&g, "99th percentile, 1,000,000", "m1-reference");
    assert_eq!(r.status, Status::Fail);
    assert_eq!(r.commit, "bbb");
    assert_eq!(r.superseded.len(), 1);
    let md = gate::render(&g);
    assert!(md.contains("**WARNING:** Reports come from 2 different commits"));
    assert!(md.contains("Older reports not used"));
}

#[test]
fn overlay_rows_come_from_the_filled_result_files() {
    let d = dir("overlay");
    let tpl = |os: &str, host: &str, v: &str| {
        format!(
            "| Host label | {host} |\n| Commit | abc |\n\n## Verdict\n\nOverlay works on {os}: {v}\n"
        )
    };
    std::fs::write(
        d.join("overlay-macos.md"),
        tpl("macOS", "m1-mac", "yes / no / partly. Jon decides."),
    )
    .unwrap();
    std::fs::write(
        d.join("overlay-windows.md"),
        tpl("Windows", "win-6700xt", "yes"),
    )
    .unwrap();
    // The Linux file never fills the Linux row, even filled in.
    std::fs::write(
        d.join("overlay-linux.md"),
        tpl("Linux", "cloud-linux", "yes"),
    )
    .unwrap();
    let g = build(&d);
    assert_eq!(row(&g, "Web layer", "macOS").status, Status::Missing);
    assert_eq!(row(&g, "Web layer", "Windows").status, Status::Pass);
    assert_eq!(row(&g, "Web layer", "Windows").value, "yes");
    assert_eq!(
        row(&g, "Web layer", "Linux").status,
        Status::AcceptedMissing
    );
}

#[test]
fn unlisted_hosts_fill_nothing() {
    let d = dir("unlisted");
    put(
        &d,
        "ci-frame.json",
        &frame("ci", "Ubuntu", 1.0, 1.0, "aaa", "2026-12-12T10:00:00Z"),
    );
    put(&d, "ci-input.json", &input("ci", "Ubuntu", 1.0, 0.1, "aaa"));
    let g = build(&d);
    assert_eq!(g.counts().pass, 0);
    assert!(gate::render(&g).contains("not in hosts.toml"));
}

#[test]
fn hand_written_sections_survive_regeneration_and_the_command_gates() {
    let d = dir("cli");
    let out = d.join("GATE.md");
    let bin = || Command::new(env!("CARGO_BIN_EXE_atlas-bench"));
    let run = |extra: &[&str]| {
        bin()
            .args(["gate", "--dir"])
            .arg(&d)
            .args(extra)
            .output()
            .unwrap()
    };
    assert!(run(&[]).status.success());
    let first = std::fs::read_to_string(&out).unwrap();
    for h in [
        "What was not verified",
        "Deviations from the SDD machines",
        "Recommendation",
        "Jon's decision",
    ] {
        assert!(first.contains(&format!("## {h}")), "{h}");
    }
    // Hand-write into a section, then regenerate with new data.
    let edited = format!("{first}\nJon wrote this line by hand.\n");
    std::fs::write(&out, &edited).unwrap();
    put(
        &d,
        "m1-mac-frame.json",
        &frame("m1-mac", "macOS", 12.0, 20.0, "aaa", "2026-12-12T10:00:00Z"),
    );
    assert!(run(&[]).status.success());
    let second = std::fs::read_to_string(&out).unwrap();
    assert!(second.contains("Jon wrote this line by hand."));
    assert!(second.contains("| pass |"));
    assert_ne!(first, second);
    // Regenerating again changes nothing.
    assert!(run(&[]).status.success());
    assert_eq!(second, std::fs::read_to_string(&out).unwrap());
    // Accepted gaps alone do not make --require-complete pass while rows are missing.
    assert!(!run(&["--require-complete"]).status.success());
    // A file with no markers is never overwritten.
    std::fs::write(&out, "my notes\n").unwrap();
    assert!(!run(&[]).status.success());
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "my notes\n");
}

#[test]
fn require_complete_ignores_accepted_gaps_only() {
    // Every non-accepted row measured and passing: --require-complete passes
    // and the accepted rows are still shown as missing.
    let d = dir("complete");
    put(
        &d,
        "m1-mac-frame.json",
        &frame("m1-mac", "macOS", 12.0, 20.0, "aaa", "2026-12-12T10:00:00Z"),
    );
    put(
        &d,
        "m1-mac-index-cold.json",
        &index("m1-mac", "macOS", 30.0, true, "aaa", "2026-12-12T10:00:00Z"),
    );
    put(
        &d,
        "m1-mac-input.json",
        &input("m1-mac", "macOS", 1.0, 0.1, "aaa"),
    );
    put(
        &d,
        "win-6700xt-input.json",
        &input("win-6700xt", "Windows", 1.0, 0.1, "aaa"),
    );
    for (os, host) in [("macOS", "m1-mac"), ("Windows", "win-6700xt")] {
        std::fs::write(
            d.join(format!("overlay-{}.md", os.to_lowercase())),
            format!("| Host label | {host} |\n\nOverlay works on {os}: yes\n"),
        )
        .unwrap();
    }
    let g = build(&d);
    assert!(g.is_complete());
    assert_eq!(g.counts().accepted_missing, 5);
    assert_eq!(g.counts().pass, 7);
    let out = Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
        .args(["gate", "--require-complete", "--dir"])
        .arg(&d)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(gate::render(&g).contains("missing (accepted for M0, decision 0017)"));
}

#[test]
fn newer_invalid_report_does_not_hide_an_older_valid_one() {
    let d = dir("older");
    put(
        &d,
        "m1-mac-frame.json",
        &frame("m1-mac", "macOS", 12.0, 20.0, "aaa", "2026-12-12T10:00:00Z"),
    );
    let mut off = frame("m1-mac", "macOS", 5.0, 9.0, "aaa", "2026-12-13T10:00:00Z");
    off.measurements.clear();
    put(&d, "m1-mac-frame-offscreen.json", &off);
    let g = build(&d);
    let r = row(&g, "99th percentile, 1,000,000", "m1-reference");
    assert_eq!(r.status, Status::Pass);
    assert_eq!(r.superseded.len(), 1);
}

#[test]
fn lost_events_and_unlisted_overlay_hosts_do_not_pass() {
    let d = dir("lost");
    let mut i = input("m1-mac", "macOS", 1.0, 0.1, "aaa");
    for m in &mut i.measurements {
        if m.id == "lost.invoke.synthetic.key" {
            m.value = 3.0;
            m.budget = None;
            m.verdict = Verdict::NoBudget;
        }
    }
    put(&d, "m1-mac-input.json", &i);
    std::fs::write(
        d.join("overlay-windows.md"),
        "| Host label | scratch-vm |\n\nOverlay works on Windows: yes\n",
    )
    .unwrap();
    let g = build(&d);
    assert_eq!(row(&g, "Forwarded input", "macOS").status, Status::Fail);
    assert_eq!(row(&g, "Web layer", "Windows").status, Status::NotValid);
}

/// A complete, passing set (the one of `require_complete_ignores_accepted_gaps_only`).
fn complete_set(tag: &str) -> PathBuf {
    let d = dir(tag);
    put(
        &d,
        "m1-mac-frame.json",
        &frame("m1-mac", "macOS", 12.0, 20.0, "aaa", "2026-12-12T10:00:00Z"),
    );
    put(
        &d,
        "m1-mac-index-cold.json",
        &index("m1-mac", "macOS", 30.0, true, "aaa", "2026-12-12T10:00:00Z"),
    );
    put(
        &d,
        "m1-mac-input.json",
        &input("m1-mac", "macOS", 1.0, 0.1, "aaa"),
    );
    put(
        &d,
        "win-6700xt-input.json",
        &input("win-6700xt", "Windows", 1.0, 0.1, "aaa"),
    );
    for (os, host) in [("macOS", "m1-mac"), ("Windows", "win-6700xt")] {
        std::fs::write(
            d.join(format!("overlay-{}.md", os.to_lowercase())),
            format!("| Host label | {host} |\n\nOverlay works on {os}: yes\n"),
        )
        .unwrap();
    }
    d
}

fn gate_cmd(d: &Path, extra: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
        .args(["gate", "--dir"])
        .arg(d)
        .args(extra)
        .output()
        .unwrap()
}

#[test]
fn a_broken_report_file_warns_and_fails_require_complete() {
    let d = complete_set("broken");
    assert!(gate_cmd(&d, &["--require-complete"]).status.success());
    // Truncate the frame report.
    let text = std::fs::read_to_string(d.join("m1-mac-frame.json")).unwrap();
    std::fs::write(d.join("m1-mac-frame.json"), &text[..text.len().min(300)]).unwrap();
    let g = build(&d);
    assert!(!g.is_complete());
    let top = gate::render(&g);
    let warn = top
        .lines()
        .find(|l| l.starts_with("> **WARNING:**") && l.contains("m1-mac-frame.json"))
        .expect("a warning names the file");
    assert!(top.find(warn).unwrap() < top.find("## Required rows").unwrap());
    let out = gate_cmd(&d, &["--require-complete"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("WARNING") && err.contains("m1-mac-frame.json"),
        "{err}"
    );
    // Without the flag the run still succeeds, but stderr carries the warning.
    let out = gate_cmd(&d, &[]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("m1-mac-frame.json"));
}

#[test]
fn webmap_measurements_reach_the_informational_table() {
    let d = dir("webmap");
    let mut r = report(
        "webmap-frame",
        "m1-mac",
        "macOS",
        "aaa",
        "2026-12-12T10:00:00Z",
    );
    r.measurements = vec![
        Measurement::new("frame_interval_ms", "ms", 16.7, None, Some(stats(17.0))),
        Measurement::new("cpu_frame_ms", "ms", 2.0, None, Some(stats(3.0))),
        Measurement::new("frames_over_16_7ms", "count", 4.0, None, None),
    ];
    put(&d, "m1-mac-webmap-frame.json", &r);
    let text = gate::render(&build(&d));
    for id in ["frame_interval_ms", "cpu_frame_ms", "frames_over_16_7ms"] {
        assert!(
            text.lines()
                .any(|l| l.contains(&format!("webmap-frame: {id}"))
                    && l.contains("m1-mac-webmap-frame.json")),
            "{id} missing from the informational table"
        );
    }
}

#[test]
fn a_hosts_path_that_does_not_exist_and_an_out_folder_that_does_not_exist_are_errors() {
    let d = complete_set("paths");
    let missing_hosts = d.join("nope.toml");
    let out = gate_cmd(&d, &["--hosts", missing_hosts.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("nope.toml"));
    assert!(!d.join("GATE.md").exists());
    // The default hosts.toml may be absent: still a warning, not an error.
    std::fs::remove_file(d.join("hosts.toml")).unwrap();
    assert!(gate_cmd(&d, &[]).status.success());
    // --out in a folder that does not exist: error, nothing created.
    let target = d.join("new").join("deep").join("G.md");
    let out = gate_cmd(&d, &["--out", target.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(!d.join("new").exists());
}

/// A diagnostic input run (#50: `--input-present-mode no-vsync`, newer and
/// passing) must never replace the gate run in the input row.
#[test]
fn a_diagnostic_input_run_never_fills_the_input_row() {
    let d = dir("diag");
    put(
        &d,
        "m1-mac-input.json",
        &input("m1-mac", "macOS", 8.3, 3.4, "aaa"),
    );
    let mut diag = input("m1-mac", "macOS", 0.2, 0.1, "aaa");
    diag.started_utc = "2026-12-13T10:00:00Z".into();
    diag.params = serde_json::json!({ "diagnostic": ["no-vsync"] });
    put(&d, "m1-mac-input-no-vsync.json", &diag);
    let g = build(&d);
    let r = row(&g, "Forwarded input", "macOS");
    assert_eq!(r.source, "m1-mac-input.json");
    assert_eq!(r.status, Status::Fail);
    let md = gate::render(&g);
    assert!(
        md.contains("m1-mac-input-no-vsync.json (diagnostic input run: no-vsync; not a gate run)"),
        "{md}"
    );
    // An empty list is a gate run.
    let mut plain = input("m1-mac", "macOS", 1.0, 0.1, "aaa");
    plain.started_utc = "2026-12-14T10:00:00Z".into();
    plain.params = serde_json::json!({ "diagnostic": [] });
    put(&d, "m1-mac-input-again.json", &plain);
    let g = build(&d);
    assert_eq!(
        row(&g, "Forwarded input", "macOS").source,
        "m1-mac-input-again.json"
    );
}

/// Decision 0026: an input report whose gate transport (invoke) carries the
/// hidden or occluded window warning is not valid for the gate row, whether
/// its numbers pass or fail; a warning on another transport changes nothing.
#[test]
fn a_hidden_window_input_run_is_not_valid() {
    use atlas_bench::suites::input::window_warning_prefix;
    let warn = |t: &str| {
        format!(
            "{}39% of render passes were skipped (see frames_skipped) and the page was hidden \
             for 13327 ms.",
            window_warning_prefix(t)
        )
    };
    let row_status = |tag: &str, r: &Report| {
        let d = dir(tag);
        put(&d, "m1-mac-input.json", r);
        let g = build(&d);
        let row = row(&g, "Forwarded input", "macOS").clone();
        (row.status, row.detail)
    };

    // Clean numbers, no warning: the row passes.
    let clean = input("m1-mac", "macOS", 1.0, 0.1, "aaa");
    assert_eq!(row_status("hidden-clean", &clean).0, Status::Pass);

    // The same numbers with the invoke warning: not valid, and it says why.
    let mut hidden = clean.clone();
    hidden.notes.push(warn("invoke"));
    let (status, detail) = row_status("hidden-pass", &hidden);
    assert_eq!(status, Status::NotValid);
    assert!(detail.contains("decision 0026"), "{detail}");

    // Failing numbers with the warning (the 2384492 run): not valid either.
    let mut failing = input("m1-mac", "macOS", 9.6, 2.7, "aaa");
    for m in &mut failing.measurements {
        if m.id.starts_with("latency.") {
            m.verdict = Verdict::Fail;
        }
    }
    assert_eq!(row_status("hidden-fail-plain", &failing).0, Status::Fail);
    failing.notes.push(warn("invoke"));
    assert_eq!(row_status("hidden-fail", &failing).0, Status::NotValid);

    // A warning on another transport does not touch the invoke row.
    let mut other = clean.clone();
    other.notes.push(warn("websocket"));
    assert_eq!(row_status("hidden-other", &other).0, Status::Pass);
}

/// Decision 0026 does not excuse lost events, and a newer hidden-window run
/// does not hide an older valid one.
#[test]
fn a_hidden_window_run_keeps_lost_events_and_does_not_hide_a_valid_run() {
    use atlas_bench::suites::input::window_warning_prefix;
    let warn = format!(
        "{}39% of render passes were skipped.",
        window_warning_prefix("invoke")
    );

    // Lost events with the warning: still a failure.
    let d = dir("hidden-lost");
    let mut lost = input("m1-mac", "macOS", 1.0, 0.1, "aaa");
    for m in &mut lost.measurements {
        if m.id == "lost.invoke.synthetic.key" {
            m.value = 5.0;
        }
    }
    lost.notes.push(warn.clone());
    put(&d, "m1-mac-input.json", &lost);
    assert_eq!(
        row(&build(&d), "Forwarded input", "macOS").status,
        Status::Fail
    );

    // An older clean run and a newer hidden-window run: the clean one counts.
    let d = dir("hidden-newer");
    let mut older = input("m1-mac", "macOS", 1.0, 0.1, "aaa");
    older.started_utc = "2026-12-11T10:00:00Z".into();
    put(&d, "m1-mac-input-old.json", &older);
    let mut newer = input("m1-mac", "macOS", 9.6, 2.7, "aaa");
    newer.started_utc = "2026-12-12T10:00:00Z".into();
    newer.notes.push(warn);
    put(&d, "m1-mac-input.json", &newer);
    let g = build(&d);
    let r = row(&g, "Forwarded input", "macOS");
    assert_eq!(r.status, Status::Pass);
    assert_eq!(r.source, "m1-mac-input-old.json");
    assert_eq!(r.superseded.len(), 1);

    // A hidden-window run alone is not valid.
    let d = dir("hidden-alone");
    put(&d, "m1-mac-input.json", &newer_alone());
    assert_eq!(
        row(&build(&d), "Forwarded input", "macOS").status,
        Status::NotValid
    );
}

fn newer_alone() -> Report {
    let mut r = input("m1-mac", "macOS", 9.6, 2.7, "aaa");
    r.notes.push(format!(
        "{}39% of render passes were skipped.",
        atlas_bench::suites::input::window_warning_prefix("invoke")
    ));
    r
}

fn with_quality(mut r: Report, aa: &str, hdr: bool) -> Report {
    r.render = Some(atlas_bench::RenderInfo {
        aa: aa.into(),
        samples: if aa == "off" { 1 } else { 4 },
        hdr,
        caps: atlas_bench::CapsInfo {
            hdr: true,
            msaa4: true,
            msaa4_ldr: true,
        },
        target_bytes: 1,
        bloom: None,
        reduced_from: None,
    });
    r
}

fn mac_frame() -> Report {
    frame("m1-mac", "macOS", 4.0, 8.0, "aaa", "2026-12-12T10:00:00Z")
}

#[test]
fn quality_column_shows_each_rows_quality_and_old_reports_read_unknown() {
    let d = dir("quality-old");
    put(&d, "m1-mac-frame.json", &mac_frame());
    let g = build(&d);
    assert_eq!(
        row(&g, "99th percentile, 1,000,000", "m1-reference").quality,
        "unknown (M0 path)"
    );
    // Rows with no report, and suites that draw nothing, have no quality.
    assert_eq!(
        row(&g, "99th percentile, 1,000,000", "intel-reference").quality,
        ""
    );
    let md = gate::render(&g);
    assert!(md.contains("| Statistics | Quality | Status |"), "{md}");
    assert!(md.contains("unknown (M0 path)"));
    assert!(
        !md.contains("different render qualities"),
        "one quality only"
    );
    assert!(
        !md.contains("**unknown (M0 path)**"),
        "no bold for a single quality"
    );
}

#[test]
fn rows_of_different_quality_are_marked_not_compared_silently() {
    let d = dir("quality-mixed");
    put(
        &d,
        "m1-mac-frame.json",
        &with_quality(mac_frame(), "msaa4", true),
    );
    put(
        &d,
        "win-6700xt-frame.json",
        &with_quality(
            frame(
                "win-6700xt",
                "Windows",
                5.0,
                9.0,
                "aaa",
                "2026-12-12T10:00:00Z",
            ),
            "off",
            false,
        ),
    );
    let g = build(&d);
    assert_eq!(
        row(&g, "slowest frame", "m1-reference").quality,
        "hdr+msaa4"
    );
    assert!(
        g.warnings()
            .iter()
            .any(|w| w.contains("different render qualities"))
    );
    let md = gate::render(&g);
    assert!(
        md.contains("**hdr+msaa4**") && md.contains("**ldr**"),
        "{md}"
    );
}

#[test]
fn a_reduced_quality_says_what_was_asked() {
    let d = dir("quality-reduced");
    let mut r = with_quality(mac_frame(), "off", true);
    r.render.as_mut().unwrap().reduced_from = Some("hdr+msaa4".into());
    put(&d, "m1-mac-frame.json", &r);
    let g = build(&d);
    let q = &row(&g, "slowest frame", "m1-reference").quality;
    assert!(q.starts_with("hdr (asked hdr+msaa4"), "{q}");
}

/// The M0 page written from the committed M0 reports is the page committed in
/// `docs/reports/m0/GATE.md` between its markers (#148: the gate code moved
/// into `gate/` and the M0 page must not change by one byte).
#[test]
fn m0_page_from_committed_reports_is_unchanged() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reports/m0");
    let g = gate::build(&gate::load(&dir, None).unwrap());
    let generated = gate::render(&g);
    let committed = std::fs::read_to_string(dir.join("GATE.md")).unwrap();
    let spliced = gate::splice(&committed, &generated).unwrap();
    assert_eq!(spliced, committed);
}

/// The message names the flag that was given: `--dir` for a missing report
/// folder, `--out` for a missing output folder (#480), for every milestone.
#[test]
fn a_missing_folder_error_names_the_flag_given() {
    let missing = std::env::temp_dir().join(format!("atlas-gate-missing-{}", std::process::id()));
    for m in ["m0", "m1", "m2"] {
        let out = Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
            .args(["gate", "--milestone", m, "--dir"])
            .arg(&missing)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{m}");
        assert!(
            err.contains("the folder for --dir does not exist"),
            "{m}: {err}"
        );
        assert!(!err.contains("--out"), "{m}: {err}");
    }
    let d = complete_set("flagname");
    let target = d.join("new").join("G.md");
    let out = gate_cmd(&d, &["--out", target.to_str().unwrap()]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("the folder for --out does not exist"));
}
