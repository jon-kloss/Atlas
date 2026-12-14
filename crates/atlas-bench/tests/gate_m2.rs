//! The M2 gate report on fixture folders (#459).

use std::path::{Path, PathBuf};
use std::process::Command;

use atlas_bench::gate::m2;
use atlas_bench::gate::{self, Status};
use atlas_bench::report::{Budget, Comparison, Verdict};
use atlas_bench::{HostInfo, Measurement, Report};
use serde_json::json;

const HOSTS: &str = "\
[[host]]
label = 'm1-mac'
role = 'm1-reference'
[[host]]
label = 'cloud-linux'
role = 'other'
";

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("atlas-gate-m2-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("hosts.toml"), HOSTS).unwrap();
    d
}

fn report(suite: &str, label: &str, mac: bool, started: &str) -> Report {
    Report {
        schema_version: 3,
        atlas_commit: "0123456789abcdef0123456789abcdef01234567".into(),
        suite: suite.into(),
        host_label: label.into(),
        started_utc: started.into(),
        host: HostInfo {
            os_name: if mac { "macOS" } else { "Ubuntu" }.into(),
            os_version: "1".into(),
            kernel: "1".into(),
            arch: if mac { "arm64" } else { "x86_64" }.into(),
            cpu_brand: "cpu".into(),
            physical_cores: Some(8),
            logical_cores: 8,
            memory_bytes: 16 << 30,
        },
        gpu: None,
        render: None,
        params: json!({}),
        measurements: vec![],
        notes: vec![],
    }
}

fn m(id: &str, unit: &str, value: f64, limit: Option<(f64, Comparison)>) -> Measurement {
    let budget = limit.map(|(limit, comparison)| Budget {
        limit,
        comparison,
        source: "test".into(),
    });
    let verdict = match &budget {
        Some(b) if b.is_met(value) => Verdict::Pass,
        Some(_) => Verdict::Fail,
        None => Verdict::NoBudget,
    };
    Measurement {
        id: id.into(),
        unit: unit.into(),
        value,
        budget,
        stats: None,
        verdict,
        error: None,
    }
}

fn put(d: &Path, rel: &str, r: &Report) {
    let p = d.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, r.to_json().unwrap()).unwrap();
}

const LE: Comparison = Comparison::Le;
const GE: Comparison = Comparison::Ge;

fn accuracy(repo: &str, lang: &str, recall: f64) -> Report {
    let mut r = report("accuracy", "cloud-linux", false, "2026-12-13T10:00:00Z");
    r.params = json!({"repository": repo, "language": lang});
    for (k, v, lim) in [
        ("imports.precision_resolved", 0.995, 0.99),
        ("imports.recall_resolved", recall, 0.99),
        ("calls.precision_resolved", 0.95, 0.9),
        ("calls.recall_resolved", 0.85, 0.8),
    ] {
        r.measurements
            .push(m(&format!("{lang}.{k}"), "ratio", v, Some((lim, GE))));
    }
    r.measurements.push(m(
        &format!("{lang}.imports.truth_edges"),
        "count",
        296.0,
        None,
    ));
    r
}

fn blast(mac: bool, p99: f64) -> Report {
    let label = if mac { "m1-mac" } else { "cloud-linux" };
    let mut r = report("blast-radius", label, mac, "2026-12-14T10:00:00Z");
    r.params = json!({"source": "synthetic", "files": 100000, "depth": 3});
    r.measurements
        .push(m("high_in_degree.p99_ms", "ms", p99, Some((100.0, LE))));
    r
}

fn frame(
    ribbons: bool,
    software: bool,
    ablation: Option<&str>,
    off: f64,
    ribbon_cap: f64,
) -> Report {
    let mut r = report("frame", "m1-mac", true, "2026-12-14T11:00:00Z");
    r.params = json!({
        "buildings": 1000000, "size": "2560x1440", "mode": "both",
        "software_adapter": software,
        "m1": {"ablation": ablation, "switches": {"ribbons": ribbons, "two_d": true}},
    });
    for (id, v, lim) in [
        ("frame_ms.window", 6.5, 16.6),
        ("frame_ms.window.2d", 7.0, 16.6),
        ("instances.max", 4000.0, 4000.0),
        ("instances.max.2d", 4000.0, 4000.0),
        ("draw_calls.max", 190.0, 200.0),
        ("draw_calls.max.2d", 190.0, 200.0),
        ("labels.max", 60.0, 60.0),
        ("labels.max.2d", 60.0, 60.0),
        ("ribbons.max", 150.0, 150.0),
        ("ribbons.max.2d", ribbon_cap, 150.0),
    ] {
        let unit = if id.starts_with("frame") {
            "ms"
        } else {
            "count"
        };
        r.measurements.push(m(id, unit, v, Some((lim, LE))));
    }
    r.measurements
        .push(m("frame_ms.offscreen", "ms", off, None));
    r
}

fn det(label: &str, mac: bool, a: &str, b: &str, head: &str, repo: &str) -> Report {
    let mut r = report("links-determinism", label, mac, "2026-12-14T09:00:00Z");
    r.params = json!({
        "repo": repo, "repo_head": head,
        "dump_blake3": a.repeat(64), "dump_blake3_b": b.repeat(64),
    });
    r.measurements.push(m(
        "dump_identical",
        "bool",
        f64::from(u8::from(a == b)),
        Some((1.0, GE)),
    ));
    r
}

fn full(tag: &str) -> PathBuf {
    let d = dir(tag);
    for (repo, lang) in [
        ("ripgrep", "rust"),
        ("excalidraw", "typescript"),
        ("django", "python"),
    ] {
        put(
            &d,
            &format!("accuracy/{repo}.json"),
            &accuracy(repo, lang, 0.995),
        );
    }
    put(&d, "blast-radius/mac.json", &blast(true, 1.0));
    put(
        &d,
        "m1-mac/frame.json",
        &frame(true, false, None, 2.4, 150.0),
    );
    for repo in ["ripgrep", "django"] {
        put(
            &d,
            &format!("m1-mac/{repo}.json"),
            &det("m1-mac", true, "a", "a", "h1", repo),
        );
    }
    d
}

fn build(d: &Path) -> m2::Gate {
    m2::build(&m2::load(d, None).unwrap())
}

fn status(g: &m2::Gate, what: &str) -> Status {
    let v: Vec<&gate::Row> = g
        .required
        .iter()
        .filter(|r| r.what.contains(what))
        .collect();
    assert!(!v.is_empty(), "no row {what}");
    v.iter().fold(
        v[0].status,
        |a, r| if a == Status::Pass { r.status } else { a },
    )
}

#[test]
fn empty_folder_is_all_missing_and_not_complete() {
    let g = build(&dir("empty"));
    let c = g.counts();
    assert_eq!(c.pass, 0);
    assert_eq!(c.missing, g.required.len());
    assert!(!g.is_complete());
}

#[test]
fn rows_without_a_report_format_stay_missing_whatever_else_is_there() {
    let g = build(&full("pending"));
    for what in [
        "Selection to lit",
        "Search: first results",
        "Save to map",
        "Cold index with links",
        "Warm start",
        "Memory with the webview, 100,000",
        "Memory with the webview, 1,000,000",
        "Index size",
    ] {
        assert_eq!(status(&g, what), Status::Missing, "{what}");
    }
    let c = g.counts();
    assert_eq!(c.fail + c.not_valid + c.inconclusive, 0);
    assert_eq!(c.missing, 8);
    assert!(!g.is_complete());
    assert!(g.summary().contains("8 missing"));
}

#[test]
fn accuracy_takes_the_verdict_in_the_report_from_any_host() {
    let d = full("acc");
    put(
        &d,
        "accuracy/ripgrep.json",
        &accuracy("ripgrep", "rust", 0.92),
    );
    let g = build(&d);
    assert_eq!(status(&g, "Imports recall, python"), Status::Pass);
    assert_eq!(status(&g, "Imports recall, rust"), Status::Fail);
    let row = g
        .required
        .iter()
        .find(|r| r.what == "Imports recall, rust")
        .unwrap();
    assert_eq!(row.value, "92.0%");
    assert!(row.detail.contains("truth edges 296"));
}

#[test]
fn accuracy_without_a_budget_or_a_measurement_is_not_valid() {
    let d = full("acc-bad");
    let mut r = accuracy("django", "python", 0.999);
    r.measurements
        .retain(|x| x.id != "python.calls.recall_resolved");
    r.measurements[1] = m("python.imports.recall_resolved", "ratio", 0.999, None);
    put(&d, "accuracy/django.json", &r);
    let g = build(&d);
    assert_eq!(status(&g, "Imports recall, python"), Status::NotValid);
    assert_eq!(status(&g, "Calls recall, python"), Status::NotValid);
}

#[test]
fn blast_radius_counts_from_the_mac_only() {
    let d = dir("blast");
    put(&d, "blast-radius/cloud.json", &blast(false, 0.8));
    let g = build(&d);
    assert_eq!(status(&g, "Blast radius p99"), Status::Missing);
    assert!(m2::render(&g).contains("not the M1 Mac or not the gate graph"));
    put(&d, "blast-radius/mac.json", &blast(true, 130.0));
    assert_eq!(status(&build(&d), "Blast radius p99"), Status::Fail);
    put(&d, "blast-radius/mac.json", &blast(true, 2.0));
    assert_eq!(status(&build(&d), "Blast radius p99"), Status::Pass);
}

#[test]
fn frame_and_caps_pass_on_a_gate_run() {
    let g = build(&full("frame"));
    for what in [
        "Frame time p99, window, 3D",
        "Frame time p99, window, 2D",
        "Building instances",
        "Draw calls",
        "Labels per frame",
        "Ribbons per frame",
    ] {
        assert_eq!(status(&g, what), Status::Pass, "{what}");
    }
}

#[test]
fn a_cap_fails_when_either_3d_or_2d_is_over() {
    let d = full("caps");
    put(
        &d,
        "m1-mac/frame.json",
        &frame(true, false, None, 2.4, 151.0),
    );
    let g = build(&d);
    assert_eq!(status(&g, "Ribbons per frame"), Status::Fail);
    assert_eq!(status(&g, "Labels per frame"), Status::Pass);
    let row = g
        .required
        .iter()
        .find(|r| r.what == "Ribbons per frame")
        .unwrap();
    assert_eq!(row.value, "3D 150, 2D 151");
}

#[test]
fn a_frame_report_that_is_not_a_gate_run_is_not_valid_and_says_why() {
    for (ribbons, software, why) in [
        (false, false, "ribbons were not on"),
        (true, true, "software adapter"),
    ] {
        let d = full("frame-bad");
        put(
            &d,
            "m1-mac/frame.json",
            &frame(ribbons, software, None, 2.4, 150.0),
        );
        let g = build(&d);
        assert_eq!(status(&g, "Ribbons per frame"), Status::NotValid);
        assert_eq!(status(&g, "Frame time p99, window, 3D"), Status::NotValid);
        assert!(m2::render(&g).contains(why), "{why}");
    }
}

#[test]
fn an_ablation_run_never_fills_a_row_and_shows_its_difference() {
    let d = full("ablation");
    let mut a = frame(false, false, Some("no-ribbons"), 1.9, 0.0);
    a.started_utc = "2026-12-15T00:00:00Z".into();
    put(&d, "ablation/no-ribbons.json", &a);
    let g = build(&d);
    assert_eq!(status(&g, "Ribbons per frame"), Status::Pass);
    let md = m2::render(&g);
    assert!(md.contains("Frame ablation `no-ribbons` (no budget)"));
    assert!(md.contains("difference +0.50 ms"));
    assert!(!md.contains("missing: no report from the M1 Mac"));
    // Without the ablation the page says so.
    assert!(
        m2::render(&build(&full("ablation-none"))).contains("missing: no report from the M1 Mac")
    );
}

#[test]
fn links_determinism_judges_the_mac_and_compares_systems_without_failing() {
    let d = full("det");
    assert_eq!(
        status(&build(&d), "identical graph dump, ripgrep"),
        Status::Pass
    );
    put(
        &d,
        "m1-mac/ripgrep.json",
        &det("m1-mac", true, "a", "b", "h1", "ripgrep"),
    );
    assert_eq!(
        status(&build(&d), "identical graph dump, ripgrep"),
        Status::Fail
    );
    // Same commit on Linux, a different hash: a warning, not a verdict.
    let d = full("det-cross");
    put(
        &d,
        "links/linux-ripgrep.json",
        &det("cloud-linux", false, "c", "c", "h1", "ripgrep"),
    );
    let g = build(&d);
    assert_eq!(status(&g, "identical graph dump, ripgrep"), Status::Pass);
    assert!(g.warnings().iter().any(|w| w.contains("differs")));
    // A different commit is not compared.
    let d = full("det-head");
    put(
        &d,
        "links/linux-ripgrep.json",
        &det("cloud-linux", false, "c", "c", "h2", "ripgrep"),
    );
    assert!(build(&d).warnings().is_empty());
    // Equal hashes are noted.
    let d = full("det-same");
    put(
        &d,
        "links/linux-ripgrep.json",
        &det("cloud-linux", false, "a", "a", "h1", "ripgrep"),
    );
    assert!(m2::render(&build(&d)).contains("same dump hash as cloud-linux"));
}

#[test]
fn a_mac_label_not_in_hosts_toml_fills_no_timing_row() {
    let d = full("unlisted");
    std::fs::write(
        d.join("hosts.toml"),
        "[[host]]\nlabel='cloud-linux'\nrole='other'\n",
    )
    .unwrap();
    let g = build(&d);
    assert_eq!(status(&g, "Blast radius p99"), Status::Missing);
    assert_eq!(status(&g, "Ribbons per frame"), Status::Missing);
    assert_eq!(status(&g, "Imports recall, rust"), Status::Pass);
}

#[test]
fn files_that_are_not_reports_are_listed_and_do_not_block_and_nothing_leaks() {
    let d = full("skip");
    std::fs::write(d.join("accuracy/notes.json"), "{\"a\":1}").unwrap();
    let g = build(&d);
    let md = m2::render(&g);
    assert!(md.contains("accuracy/notes.json"));
    assert!(g.counts().not_valid == 0);
    assert!(!md.contains("/home/") && !md.contains("/Users/"));
}

#[test]
fn hand_written_sections_survive_regeneration() {
    let d = full("hand");
    let out = d.join("GATE.md");
    m2::write(&build(&d), &out).unwrap();
    let mut t = std::fs::read_to_string(&out).unwrap();
    t = t.replace("## Recommendation\n", "## Recommendation\n\nKEEP ME\n");
    std::fs::write(&out, &t).unwrap();
    m2::write(&build(&d), &out).unwrap();
    assert!(std::fs::read_to_string(&out).unwrap().contains("KEEP ME"));
    std::fs::write(&out, "no markers").unwrap();
    assert!(m2::write(&build(&d), &out).is_err());
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
        .arg("gate")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn command_writes_the_page_and_require_complete_fails_while_a_row_is_missing() {
    let d = full("cli");
    let out = d.join("GATE.md");
    let (ds, os) = (d.to_str().unwrap(), out.to_str().unwrap());
    let o = run(&["--milestone", "m2", "--dir", ds, "--out", os]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        std::fs::read_to_string(&out)
            .unwrap()
            .contains("**MISSING**")
    );
    let o = run(&[
        "--milestone",
        "m2",
        "--dir",
        ds,
        "--out",
        os,
        "--require-complete",
    ]);
    assert!(!o.status.success());
}

#[test]
fn the_committed_reports_build_a_page_with_no_failure_to_read_them() {
    let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reports/m2");
    let g = m2::build(&m2::load(&d, None).unwrap());
    // The container's accuracy reports are read; nothing from it fills a Mac row.
    assert_ne!(status(&g, "Imports recall, rust"), Status::Missing);
    assert_eq!(status(&g, "Blast radius p99"), Status::Missing);
    assert_eq!(g.counts().not_valid, 0);
}

#[test]
fn a_cap_without_its_2d_value_is_not_valid() {
    let d = full("caps-2d");
    let mut f = frame(true, false, None, 2.4, 150.0);
    f.measurements.retain(|x| x.id != "labels.max.2d");
    put(&d, "m1-mac/frame.json", &f);
    let g = build(&d);
    assert_eq!(status(&g, "Labels per frame"), Status::NotValid);
    assert_eq!(status(&g, "Ribbons per frame"), Status::Pass);
}

#[test]
fn a_truncated_report_is_named_and_blocks() {
    let d = full("truncated");
    let r = frame(true, false, None, 2.4, 150.0).to_json().unwrap();
    std::fs::write(d.join("m1-mac/frame.json"), &r[..r.len() - 40]).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&r).unwrap();
    v["schema_version"] = json!("three");
    std::fs::write(d.join("m1-mac/other.json"), v.to_string()).unwrap();
    let g = build(&d);
    assert!(
        g.warnings()
            .iter()
            .any(|w| w.contains("other.json") && w.contains("m1-mac/frame.json"))
    );
    assert!(!g.is_complete());
}
