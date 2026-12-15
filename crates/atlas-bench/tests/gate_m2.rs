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
        "Memory with the webview, 100,000",
        "Memory with the webview, 1,000,000",
    ] {
        assert_eq!(status(&g, what), Status::Missing, "{what}");
    }
    let c = g.counts();
    assert_eq!(c.fail + c.not_valid + c.inconclusive, 0);
    // The four rows with a report format are missing too until a report is there.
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
    put(
        &d,
        "m1-mac/open.json",
        &open_rep("m1-mac", Some(900.0), 0.0, true),
    );
    let g = build(&d);
    assert_eq!(status(&g, "Blast radius p99"), Status::Missing);
    assert_eq!(status(&g, "Ribbons per frame"), Status::Missing);
    assert_eq!(status(&g, "Imports recall, rust"), Status::Pass);
    assert!(
        m2::render(&g).contains("host label not in hosts.toml"),
        "unlisted label not told apart"
    );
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

// ------------------------------------------------ index, open and save rows

fn idx(label: &str, repo: &str, files: u64, source: u64, secs: f64, size: f64) -> Report {
    let mac = label == "m1-mac";
    let mut r = report("index-links", label, mac, "2026-12-15T09:00:00Z");
    let rule = if source >= 100_000_000 {
        "share_15pct"
    } else {
        "absolute_100mb"
    };
    r.params = json!({
        "repo": repo, "repo_head": "a".repeat(40), "files": files,
        "source_bytes": source, "size_rule": rule, "peak_method": "VmHWM",
    });
    let limit = if source >= 100_000_000 {
        source as f64 * 0.15
    } else {
        100e6
    };
    r.measurements = vec![
        m("cold_index_links_s", "s", secs, Some((5.0, LE))),
        m(
            "index_bytes_without_parse_cache",
            "bytes",
            size,
            Some((limit, LE)),
        ),
        m(
            "index_share_without_parse_cache",
            "ratio",
            size / source as f64,
            None,
        ),
        m("parse_cache_bytes", "bytes", 1e6, None),
        m("peak_rss_mb", "MB", 700.0, None),
    ];
    r
}

fn put_sizes(d: &Path, sizes: [f64; 4]) {
    for (repo, size) in ["ripgrep", "tokio", "django", "excalidraw"]
        .iter()
        .zip(sizes)
    {
        put(
            d,
            &format!("m1-mac/idx-{repo}.json"),
            &idx("m1-mac", repo, 7000, 20_000_000, 4.0, size),
        );
    }
}

fn open_rep(label: &str, warm_ms: Option<f64>, parsed: f64, links: bool) -> Report {
    let mut r = report("open", label, label == "m1-mac", "2026-12-15T10:00:00Z");
    r.params = json!({"repo": "django", "files": 7000, "links": links});
    r.measurements = vec![m("cold.ready_ms", "ms", 9000.0, None)];
    if let Some(w) = warm_ms {
        r.measurements
            .push(m("warm.ready_ms", "ms", w, Some((1000.0, LE))));
        r.measurements
            .push(m("warm.first_plots_ms", "ms", 300.0, None));
        r.measurements.push(m("warm.parsed", "count", parsed, None));
    }
    r
}

fn live_rep(label: &str, p95: f64, links: bool) -> Report {
    let mut r = report(
        "live-update",
        label,
        label == "m1-mac",
        "2026-12-15T11:00:00Z",
    );
    r.params = json!({"repo": "ripgrep", "files": 200, "links": links, "saves": 50});
    let mut x = m("save_to_map_ms", "ms", p95, Some((150.0, LE)));
    x.stats = Some(atlas_bench::Stats {
        count: 50,
        mean: 1.0,
        p50: 1.0,
        p95,
        p99: p95,
        max: p95 + 10.0,
        min: 1.0,
    });
    r.measurements = vec![x];
    r
}

#[test]
fn cold_index_row_passes_fails_and_picks_the_report_nearest_to_10000_files() {
    let d = full("cold");
    put(
        &d,
        "m1-mac/a.json",
        &idx("m1-mac", "ripgrep", 200, 1_000_000, 0.1, 1e6),
    );
    put(
        &d,
        "m1-mac/b.json",
        &idx("m1-mac", "django", 7000, 20_000_000, 4.9, 1e6),
    );
    let g = build(&d);
    assert_eq!(status(&g, "Cold index with links"), Status::Pass);
    let row = g
        .required
        .iter()
        .find(|r| r.what.contains("Cold index"))
        .unwrap();
    assert_eq!(row.value, "4.90 s");
    assert!(row.detail.contains("django, 7000 files"), "{}", row.detail);
    assert!(
        row.detail.contains("peak memory 700 MB (VmHWM)"),
        "{}",
        row.detail
    );
    put(
        &d,
        "m1-mac/b.json",
        &idx("m1-mac", "django", 7000, 20_000_000, 5.1, 1e6),
    );
    assert_eq!(status(&build(&d), "Cold index with links"), Status::Fail);
}

#[test]
fn cold_index_row_is_not_valid_for_a_tiny_repository_and_missing_off_the_mac() {
    let d = full("cold-small");
    put(
        &d,
        "m1-mac/a.json",
        &idx("m1-mac", "ripgrep", 200, 1_000_000, 0.1, 1e6),
    );
    let g = build(&d);
    assert_eq!(status(&g, "Cold index with links"), Status::NotValid);
    let d = full("cold-linux");
    put(
        &d,
        "x/a.json",
        &idx("cloud-linux", "django", 7000, 20_000_000, 1.0, 1e6),
    );
    let g = build(&d);
    assert_eq!(status(&g, "Cold index with links"), Status::Missing);
    assert_eq!(status(&g, "Index size"), Status::Missing);
    assert!(
        g.required.iter().all(|r| r.source != "x/a.json"),
        "a container report filled a row"
    );
}

#[test]
fn index_size_needs_all_four_repositories_under_the_ceiling() {
    let d = full("size");
    put_sizes(&d, [50e6, 60e6, 70e6, 5e6]);
    let g = build(&d);
    assert_eq!(status(&g, "Index size"), Status::Pass);
    let row = g
        .required
        .iter()
        .find(|r| r.what.contains("Index size"))
        .unwrap();
    assert!(row.value.contains("tokio 60.0 MB (ok)"), "{}", row.value);
    // One over the ceiling fails; a missing one alone is missing.
    put_sizes(&d, [50e6, 160e6, 70e6, 5e6]);
    assert_eq!(status(&build(&d), "Index size"), Status::Fail);
    put_sizes(&d, [50e6, 60e6, 70e6, 5e6]);
    std::fs::remove_file(d.join("m1-mac/idx-tokio.json")).unwrap();
    assert_eq!(status(&build(&d), "Index size"), Status::Missing);
}

#[test]
fn index_size_from_100_mb_of_source_is_decided_by_that_report() {
    let d = full("size-linux");
    put_sizes(&d, [50e6, 60e6, 70e6, 5e6]);
    put(
        &d,
        "m1-mac/linux.json",
        &idx("m1-mac", "linux", 80_000, 1_000_000_000, 4.0, 120e6),
    );
    let g = build(&d);
    assert_eq!(status(&g, "Index size"), Status::Pass);
    put(
        &d,
        "m1-mac/linux.json",
        &idx("m1-mac", "linux", 80_000, 1_000_000_000, 4.0, 160e6),
    );
    assert_eq!(status(&build(&d), "Index size"), Status::Fail);
}

#[test]
fn a_size_report_without_its_measurement_is_not_valid() {
    let d = full("size-bad");
    put_sizes(&d, [50e6, 60e6, 70e6, 5e6]);
    let mut r = idx("m1-mac", "tokio", 7000, 20_000_000, 4.0, 1e6);
    r.measurements
        .retain(|x| x.id != "index_bytes_without_parse_cache");
    put(&d, "m1-mac/idx-tokio.json", &r);
    assert_eq!(status(&build(&d), "Index size"), Status::NotValid);
}

#[test]
fn warm_start_passes_fails_and_is_not_valid_unless_it_was_warm() {
    let d = full("warm");
    put(
        &d,
        "m1-mac/open.json",
        &open_rep("m1-mac", Some(900.0), 0.0, true),
    );
    assert_eq!(status(&build(&d), "Warm start"), Status::Pass);
    put(
        &d,
        "m1-mac/open.json",
        &open_rep("m1-mac", Some(1200.0), 0.0, true),
    );
    assert_eq!(status(&build(&d), "Warm start"), Status::Fail);
    put(
        &d,
        "m1-mac/open.json",
        &open_rep("m1-mac", Some(500.0), 12.0, true),
    );
    let g = build(&d);
    assert_eq!(status(&g, "Warm start"), Status::NotValid);
    let row = g.required.iter().find(|r| r.what == "Warm start").unwrap();
    assert!(row.detail.contains("not a warm start"), "{}", row.detail);
    put(&d, "m1-mac/open.json", &open_rep("m1-mac", None, 0.0, true));
    assert_eq!(status(&build(&d), "Warm start"), Status::NotValid);
    let mut bare = open_rep("m1-mac", None, 0.0, true);
    bare.params = json!({"repo": "django", "files": 7000});
    put(&d, "m1-mac/open.json", &bare);
    let g = build(&d);
    assert_eq!(status(&g, "Warm start"), Status::NotValid);
    let row = g.required.iter().find(|r| r.what == "Warm start").unwrap();
    assert!(row.detail.contains("links not recorded"), "{}", row.detail);
    assert!(!row.detail.contains("links were off"), "{}", row.detail);
    let mut bare = open_rep("m1-mac", Some(900.0), 0.0, true);
    bare.params = json!({"repo": "django", "files": 7000});
    put(&d, "m1-mac/open.json", &bare);
    let g = build(&d);
    assert_eq!(status(&g, "Warm start"), Status::NotValid);
    let row = g.required.iter().find(|r| r.what == "Warm start").unwrap();
    assert!(row.detail.contains("links not recorded"), "{}", row.detail);
    assert!(!row.detail.contains("links were off"), "{}", row.detail);
    assert!(!row.detail.contains("links off"), "{}", row.detail);
    assert_eq!(row.detail.matches("links").count(), 2, "{}", row.detail);
    put(
        &d,
        "m1-mac/open.json",
        &open_rep("m1-mac", Some(900.0), 0.0, false),
    );
    let g = build(&d);
    assert_eq!(status(&g, "Warm start"), Status::NotValid);
    let row = g.required.iter().find(|r| r.what == "Warm start").unwrap();
    assert!(row.detail.contains("links were off"), "{}", row.detail);
    put(
        &d,
        "m1-mac/open.json",
        &open_rep("cloud-linux", Some(10.0), 0.0, true),
    );
    assert_eq!(status(&build(&d), "Warm start"), Status::Missing);
}

#[test]
fn save_to_map_passes_fails_and_needs_links_on() {
    let d = full("save");
    put(&d, "m1-mac/live.json", &live_rep("m1-mac", 120.0, true));
    let g = build(&d);
    assert_eq!(status(&g, "Save to map"), Status::Pass);
    let row = g
        .required
        .iter()
        .find(|r| r.what.contains("Save to map"))
        .unwrap();
    assert!(row.detail.contains("maximum 130.00 ms"), "{}", row.detail);
    put(&d, "m1-mac/live.json", &live_rep("m1-mac", 151.0, true));
    assert_eq!(status(&build(&d), "Save to map"), Status::Fail);
    put(&d, "m1-mac/live.json", &live_rep("m1-mac", 20.0, false));
    assert_eq!(status(&build(&d), "Save to map"), Status::NotValid);
    put(&d, "m1-mac/live.json", &live_rep("cloud-linux", 20.0, true));
    assert_eq!(status(&build(&d), "Save to map"), Status::Missing);
}

#[test]
fn an_unreadable_new_report_is_named_and_blocks() {
    let d = full("new-truncated");
    let r = live_rep("m1-mac", 20.0, true).to_json().unwrap();
    std::fs::write(d.join("m1-mac/live.json"), &r[..r.len() - 30]).unwrap();
    let g = build(&d);
    assert!(g.warnings().iter().any(|w| w.contains("m1-mac/live.json")));
    assert!(!g.is_complete());
}

#[test]
fn every_row_with_a_report_passing_still_leaves_the_gate_incomplete() {
    let d = full("most");
    put_sizes(&d, [50e6, 60e6, 70e6, 5e6]);
    put(
        &d,
        "m1-mac/cold.json",
        &idx("m1-mac", "django", 7000, 20_000_000, 4.0, 1e6),
    );
    put(
        &d,
        "m1-mac/open.json",
        &open_rep("m1-mac", Some(900.0), 0.0, true),
    );
    put(&d, "m1-mac/live.json", &live_rep("m1-mac", 20.0, true));
    let g = build(&d);
    assert_eq!(g.counts().missing, 4);
    assert!(!g.is_complete());
    let out = d.join("GATE.md");
    let o = run(&[
        "--milestone",
        "m2",
        "--dir",
        d.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--require-complete",
    ]);
    assert!(!o.status.success());
}

#[test]
fn a_small_repository_over_its_ceiling_still_fails_beside_a_passing_linux() {
    let d = full("size-both");
    put_sizes(&d, [150e6, 60e6, 70e6, 5e6]);
    put(
        &d,
        "m1-mac/linux.json",
        &idx("m1-mac", "linux", 80_000, 1_000_000_000, 4.0, 120e6),
    );
    assert_eq!(status(&build(&d), "Index size"), Status::Fail);
}

#[test]
fn a_real_fail_is_not_hidden_by_a_validity_note_and_a_links_off_run_does_not_hide_a_good_one() {
    let d = full("keep-fail");
    put(
        &d,
        "m1-mac/a.json",
        &idx("m1-mac", "ripgrep", 3000, 1_000_000, 12.0, 1e6),
    );
    assert_eq!(status(&build(&d), "Cold index with links"), Status::Fail);
    put(&d, "m1-mac/live.json", &live_rep("m1-mac", 120.0, true));
    let mut off = live_rep("m1-mac", 20.0, false);
    off.started_utc = "2026-12-15T12:00:00Z".into();
    put(&d, "m1-mac/live-off.json", &off);
    assert_eq!(status(&build(&d), "Save to map"), Status::Pass);
    put(
        &d,
        "m1-mac/open.json",
        &open_rep("m1-mac", Some(1500.0), 3.0, true),
    );
    assert_eq!(status(&build(&d), "Warm start"), Status::Fail);
}
