//! The M1 gate report on fixture folders (#148).

use std::path::{Path, PathBuf};
use std::process::Command;

use atlas_bench::gate::m1;
use atlas_bench::gate::{self, Status};
use atlas_bench::{HostInfo, Measurement, Report};

const REPOS: [&str; 5] = ["ripgrep", "tokio", "excalidraw", "django", "bevy"];
const HOSTS: &str = "\
[[host]]
label = 'm1-mac'
role = 'm1-reference'
[[host]]
label = 'cloud-linux'
role = 'other'
";
/// Slot to (3D set, 2D set), from `tasks.toml`.
const SLOTS: [(&str, &str, &str); 5] = [
    ("P1", "ripgrep", "excalidraw"),
    ("P2", "excalidraw", "ripgrep"),
    ("P3", "excalidraw", "ripgrep"),
    ("P4", "ripgrep", "excalidraw"),
    ("P5", "ripgrep", "excalidraw"),
];

fn kit() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reports/m1/findability")
}

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("atlas-gate-m1-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("hosts.toml"), HOSTS).unwrap();
    d
}

/// Copies the committed kit (tasks, sheets, blank template) into `d/findability`.
fn with_kit(d: &Path) {
    let k = d.join("findability");
    std::fs::create_dir_all(k.join("sheets")).unwrap();
    std::fs::create_dir_all(k.join("results")).unwrap();
    std::fs::copy(kit().join("tasks.toml"), k.join("tasks.toml")).unwrap();
    for (p, _, _) in SLOTS {
        let f = format!("sheets/{p}.md");
        std::fs::copy(kit().join(&f), k.join(&f)).unwrap();
    }
    std::fs::copy(
        kit().join("results/TEMPLATE.toml"),
        k.join("results/TEMPLATE.toml"),
    )
    .unwrap();
}

fn attempt(set: &str, target: &str, mode: &str, found: bool, seconds: u32) -> String {
    format!(
        "[[attempt]]\nset = \"{set}\"\ntarget = \"{target}\"\nmode = \"{mode}\"\nfound = {found}\nseconds = {seconds}\nwrong_selections = 0\nnote = \"\"\n\n"
    )
}

/// A participant file: `found3d` targets found in 3D, all three in 2D.
fn result(p: &str, found3d: usize) -> String {
    let (_, s3, s2) = SLOTS.iter().find(|s| s.0 == p).copied().unwrap();
    let mut t = format!(
        "participant = \"{p}\"\nhost_label = \"m1-mac\"\natlas_commit = \"2e7d256\"\ndate = \"2026-12-20\"\nfamiliar_with = []\nknows_languages = [\"Rust\"]\n\n"
    );
    for (i, k) in ["file", "module", "symbol"].iter().enumerate() {
        let found = i < found3d;
        t += &attempt(
            s3,
            &format!("{s3}-{k}"),
            "3d",
            found,
            if found { 40 + 10 * i as u32 } else { 180 },
        );
    }
    for k in ["file", "module", "symbol"] {
        t += &attempt(s2, &format!("{s2}-{k}"), "2d", true, 75);
    }
    t
}

fn put_result(d: &Path, p: &str, text: &str) {
    std::fs::write(d.join(format!("findability/results/{p}.toml")), text).unwrap();
}

fn report(suite: &str, label: &str, os: &str, arch: &str, started: &str) -> Report {
    Report {
        schema_version: 3,
        atlas_commit: "0123456789abcdef0123456789abcdef01234567".into(),
        suite: suite.into(),
        host_label: label.into(),
        started_utc: started.into(),
        host: HostInfo {
            os_name: os.into(),
            os_version: "1".into(),
            kernel: "1".into(),
            arch: arch.into(),
            cpu_brand: "cpu".into(),
            physical_cores: Some(8),
            logical_cores: 8,
            memory_bytes: 16 << 30,
        },
        gpu: None,
        render: None,
        params: serde_json::json!({}),
        measurements: vec![],
        notes: vec![],
    }
}

fn hash(c: char) -> String {
    c.to_string().repeat(64)
}

fn put(d: &Path, name: &str, r: &Report) {
    std::fs::write(d.join(name), r.to_json().unwrap()).unwrap();
}

/// A determinism report; `b` is the second run's hash, or none for one run.
fn det(
    label: &str,
    os: &str,
    arch: &str,
    repo: &str,
    a: char,
    b: Option<char>,
    flag: bool,
) -> Report {
    let mut r = report(
        "layout-determinism",
        label,
        os,
        arch,
        "2026-12-20T09:00:00Z",
    );
    r.params = serde_json::json!({
        "repo": repo,
        "repo_head": format!("{:0<40}", repo.len()),
        "lock_blake3": hash(a),
        "threads_a": 1,
        "threads_b": 3,
    });
    if let Some(b) = b {
        r.params["lock_blake3_b"] = hash(b).into();
    }
    r.measurements = vec![Measurement::new(
        "lock_identical",
        "bool",
        if flag { 1.0 } else { 0.0 },
        None,
        None,
    )];
    r
}

fn put_det_mac(d: &Path) {
    for (i, repo) in REPOS.iter().enumerate() {
        let c = char::from(b'a' + i as u8);
        put(
            d,
            &format!("m1-mac-layout-determinism-{repo}.json"),
            &det("m1-mac", "Darwin", "arm64", repo, c, Some(c), true),
        );
    }
}

/// A replay report whose worst window moved `moved` of `plots` plots.
fn replay(repo: &str, commits: u64, moved: u64, plots: u64) -> Report {
    let mut r = report(
        "layout-replay",
        "m1-mac",
        "Darwin",
        "arm64",
        "2026-12-20T10:00:00Z",
    );
    r.params = serde_json::json!({
        "repo": repo,
        "commits": commits,
        "window": 100,
        "worst_gate_window": {
            "moved": moved,
            "plots_at_start": plots,
            "start_commit": 200,
            "end_commit": 300,
            "start_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "end_sha": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        },
    });
    let over = f64::from(u8::from(moved * 100 >= 2 * plots));
    r.measurements = vec![Measurement::new(
        "gate_windows_over_budget",
        "count",
        over,
        None,
        None,
    )];
    r
}

fn put_replays(d: &Path, moved: u64, plots: u64) {
    for repo in REPOS {
        put(
            d,
            &format!("m1-mac-layout-replay-{repo}-500.json"),
            &replay(repo, 500, moved, plots),
        );
    }
}

/// Every input present and passing.
fn full(tag: &str) -> PathBuf {
    let d = dir(tag);
    put_det_mac(&d);
    put_replays(&d, 100, 10_000);
    with_kit(&d);
    for (p, _, _) in SLOTS {
        put_result(&d, p, &result(p, 3));
    }
    d
}

fn build(d: &Path) -> m1::Gate {
    m1::build(&m1::load(d, None).unwrap())
}

fn status(g: &m1::Gate, group: &str, place: &str) -> Status {
    g.required
        .iter()
        .find(|r| r.group.starts_with(group) && r.place == place)
        .unwrap_or_else(|| panic!("no row {group} / {place}"))
        .status
}

fn total(g: &m1::Gate) -> Status {
    status(
        g,
        "Findability",
        "P1 (1 participant, decision 0042; five at M3)",
    )
}

#[test]
fn empty_folder_is_all_missing_and_not_complete() {
    let d = dir("empty");
    let g = build(&d);
    let c = g.counts();
    assert_eq!(c.pass, 0);
    assert_eq!(c.fail + c.inconclusive + c.not_valid, 0);
    assert_eq!(c.missing, 1 + 1 + 5);
    assert_eq!((c.accepted_missing, c.deferred), (2, 1));
    assert!(!g.is_complete());
    let md = m1::render(&g);
    assert!(md.contains("**not complete**"));
    assert!(!md.contains("| pass |"));
}

#[test]
fn full_set_passes_and_is_complete() {
    let g = build(&full("full"));
    assert_eq!(g.counts().pass, 1 + 1 + 5);
    assert!(g.is_complete());
    assert_eq!(total(&g), Status::Pass);
}

#[test]
fn windows_linux_and_intel_never_pass() {
    let g = build(&full("places"));
    assert_eq!(
        status(&g, "Layout determinism", "Windows x64"),
        Status::Deferred
    );
    assert_eq!(
        status(&g, "Layout determinism", "Linux desktop"),
        Status::AcceptedMissing
    );
    assert_eq!(
        status(&g, "Layout determinism", "Intel laptop"),
        Status::AcceptedMissing
    );
    let md = m1::render(&g);
    assert!(md.contains("deferred (decision 0024)"));
    assert!(md.contains("missing (accepted, decision 0017)"));
}

const MAC: &str = "macOS arm64, the M1 reference Mac";

#[test]
fn determinism_one_run_is_not_valid_and_differing_hashes_fail() {
    let d = full("det-one-run");
    put(
        &d,
        "m1-mac-layout-determinism-tokio.json",
        &det("m1-mac", "Darwin", "arm64", "tokio", 'b', None, true),
    );
    let g = build(&d);
    assert_eq!(status(&g, "Layout determinism", MAC), Status::NotValid);
    assert!(m1::render(&g).contains("one run only"));

    let d = full("det-differ");
    put(
        &d,
        "m1-mac-layout-determinism-tokio.json",
        &det("m1-mac", "Darwin", "arm64", "tokio", 'b', Some('c'), false),
    );
    assert_eq!(status(&build(&d), "Layout determinism", MAC), Status::Fail);

    // The hashes and the measurement must agree.
    let d = full("det-disagree");
    put(
        &d,
        "m1-mac-layout-determinism-tokio.json",
        &det("m1-mac", "Darwin", "arm64", "tokio", 'b', Some('b'), false),
    );
    assert_eq!(
        status(&build(&d), "Layout determinism", MAC),
        Status::NotValid
    );
}

#[test]
fn determinism_needs_every_repository_on_the_mac() {
    let d = full("det-missing");
    std::fs::remove_file(d.join("m1-mac-layout-determinism-bevy.json")).unwrap();
    let g = build(&d);
    assert_eq!(status(&g, "Layout determinism", MAC), Status::Missing);
    assert!(m1::render(&g).contains("no report for bevy"));
}

#[test]
fn ci_runner_determinism_is_shown_not_counted() {
    let d = dir("det-linux");
    for (i, repo) in REPOS.iter().enumerate() {
        let c = char::from(b'a' + i as u8);
        put(
            &d,
            &format!("cloud-linux-layout-determinism-{repo}.json"),
            &det("cloud-linux", "Ubuntu", "x86_64", repo, c, Some(c), true),
        );
    }
    let g = build(&d);
    assert_eq!(status(&g, "Layout determinism", MAC), Status::Missing);
    assert!(m1::render(&g).contains("not counted"));
}

#[test]
fn a_mac_label_not_in_hosts_toml_fills_no_row() {
    let d = full("det-unlisted");
    std::fs::write(
        d.join("hosts.toml"),
        "[[host]]\nlabel = 'other-mac'\nrole = 'other'\n",
    )
    .unwrap();
    assert_eq!(
        status(&build(&d), "Layout determinism", MAC),
        Status::Missing
    );
}

#[test]
fn cross_system_hashes_are_compared_and_never_fail() {
    let d = full("det-cross");
    // The same commit on Linux with another hash: shown, not failed.
    let mut r = det(
        "cloud-linux",
        "Ubuntu",
        "x86_64",
        "tokio",
        'f',
        Some('f'),
        true,
    );
    r.params["repo_head"] = format!("{:0<40}", "tokio".len()).into();
    put(&d, "cloud-linux-layout-determinism-tokio.json", &r);
    let g = build(&d);
    assert_eq!(status(&g, "Layout determinism", MAC), Status::Pass);
    let md = m1::render(&g);
    assert!(md.contains("locks DIFFER between"), "{md}");
}

#[test]
fn stability_boundary_is_judged_on_counts() {
    let status_for = |moved: u64, plots: u64| {
        let d = full("stab");
        put(
            &d,
            "m1-mac-layout-replay-tokio-500.json",
            &replay("tokio", 500, moved, plots),
        );
        status(&build(&d), "Layout stability", "tokio")
    };
    assert_eq!(status_for(199, 10_000), Status::Pass); // 1.99%
    assert_eq!(status_for(200, 10_000), Status::Fail); // 2.00%
    assert_eq!(status_for(0, 796), Status::Pass);
    // 1.995% is shown as 1.99%, never as 2.00%.
    let d = full("stab-show");
    put(
        &d,
        "m1-mac-layout-replay-tokio-500.json",
        &replay("tokio", 500, 399, 20_000),
    );
    let md = m1::render(&build(&d));
    assert!(md.contains("1.99% (399 of 20000 plots)"), "{md}");
    assert!(md.contains("commits 200 to 300"));
}

#[test]
fn stability_short_replay_missing_and_inconsistent_reports() {
    let d = full("stab-short");
    put(
        &d,
        "m1-mac-layout-replay-tokio-500.json",
        &replay("tokio", 499, 0, 800),
    );
    assert_eq!(
        status(&build(&d), "Layout stability", "tokio"),
        Status::NotValid
    );

    let d = full("stab-missing");
    std::fs::remove_file(d.join("m1-mac-layout-replay-django-500.json")).unwrap();
    assert_eq!(
        status(&build(&d), "Layout stability", "django"),
        Status::Missing
    );

    // The report says over budget but its counts say pass.
    let d = full("stab-disagree");
    let mut r = replay("tokio", 500, 0, 800);
    r.measurements[0].value = 1.0;
    put(&d, "m1-mac-layout-replay-tokio-500.json", &r);
    assert_eq!(
        status(&build(&d), "Layout stability", "tokio"),
        Status::NotValid
    );
}

#[test]
fn findability_pass_fail_and_missing() {
    let g = build(&full("find-pass"));
    assert_eq!(total(&g), Status::Pass);
    let md = m1::render(&g);
    assert!(md.contains("decision 0042"), "{md}");
    assert!(md.contains("Risk stays open"), "{md}");

    // P1 misses one target: fails.
    let d = full("find-fail");
    put_result(&d, "P1", &result("P1", 2));
    let g = build(&d);
    assert_eq!(total(&g), Status::Fail);
    assert!(!g.is_complete());

    // No P1: missing, whatever else is recorded.
    let d = full("find-none");
    std::fs::remove_file(d.join("findability/results/P1.toml")).unwrap();
    let g = build(&d);
    assert_eq!(total(&g), Status::Missing);
    assert!(!g.is_complete());
}

#[test]
fn extra_participants_are_shown_and_never_required() {
    // P2 to P5 absent: still passes.
    let d = full("find-extra-none");
    for p in ["P2", "P3", "P4", "P5"] {
        std::fs::remove_file(d.join(format!("findability/results/{p}.toml"))).unwrap();
    }
    let g = build(&d);
    assert_eq!(total(&g), Status::Pass);
    assert!(g.is_complete());

    // An extra that missed targets does not fail the gate; it is shown.
    let d = full("find-extra-miss");
    put_result(&d, "P3", &result("P3", 2));
    let g = build(&d);
    assert_eq!(total(&g), Status::Pass);
    assert!(g.is_complete());
    assert!(m1::render(&g).contains("extra participant"));

    // An invalid extra is a warning, not a failure.
    let d = full("find-extra-bad");
    put_result(&d, "P2", "participant = \"P2\"\nthis is not toml");
    let g = build(&d);
    assert_eq!(total(&g), Status::Pass);
    assert!(g.is_complete());
    assert!(m1::render(&g).contains("results/P2.toml: cannot be read"));
}

#[test]
fn a_malformed_p1_file_is_not_valid_and_named() {
    let d = full("find-bad");
    put_result(&d, "P1", "participant = \"P1\"\nthis is not toml");
    let g = build(&d);
    assert_eq!(total(&g), Status::NotValid);
    assert!(m1::render(&g).contains("results/P1.toml: cannot be read"));
    assert!(!g.is_complete());

    // A file that parses but fails the check (a name instead of a number).
    let d = full("find-name");
    put_result(
        &d,
        "P1",
        &result("P1", 3).replace("participant = \"P1\"", "participant = \"Alice\""),
    );
    assert_eq!(total(&build(&d)), Status::NotValid);
}

#[test]
fn findability_2d_is_information_only() {
    let d = full("find-2d");
    let bad2d =
        result("P1", 3).replace("found = true\nseconds = 75", "found = false\nseconds = 180");
    put_result(&d, "P1", &bad2d);
    let g = build(&d);
    assert_eq!(total(&g), Status::Pass);
    assert!(m1::render(&g).contains("0 of 3, slowest 0 s"));
}

#[test]
fn page_has_no_participant_names_or_hostnames() {
    let md = m1::render(&build(&full("privacy")));
    assert!(md.contains("m1-mac"));
    assert!(!md.contains("Alice"));
}

#[test]
fn hand_written_sections_survive_regeneration() {
    let d = full("splice");
    let out = d.join("GATE.md");
    m1::write(&build(&d), &out).unwrap();
    let t = std::fs::read_to_string(&out).unwrap();
    assert!(t.starts_with("# M1 gate report"));
    let edited = t.replace(
        "## Recommendation\n",
        "## Recommendation\n\nHAND WRITTEN TEXT\n",
    );
    std::fs::write(&out, &edited).unwrap();
    std::fs::remove_file(d.join("m1-mac-layout-replay-tokio-500.json")).unwrap();
    m1::write(&build(&d), &out).unwrap();
    let t = std::fs::read_to_string(&out).unwrap();
    assert!(t.contains("HAND WRITTEN TEXT"));
    assert!(t.contains("no layout-replay report for this repository"));
    // A page without the markers is never overwritten.
    std::fs::write(&out, "no markers").unwrap();
    assert!(m1::write(&build(&d), &out).is_err());
}

#[test]
fn golden_page() {
    let d = full("golden");
    let md = m1::render(&build(&d));
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/m1/pass.md");
    if std::env::var_os("ATLAS_BLESS").is_some() {
        std::fs::write(&golden, &md).unwrap();
    }
    let want = std::fs::read_to_string(&golden).unwrap();
    assert_eq!(
        md, want,
        "regenerate with ATLAS_BLESS=1 and explain the change"
    );
    // The same text goes through the shared splice.
    let page = m1::skeleton(&md);
    assert_eq!(gate::splice(&page, &md).unwrap(), page);
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
        .arg("gate")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn command_writes_the_page_and_require_complete_gates_the_exit_code() {
    let d = dir("cli");
    let out = d.join("GATE.md");
    let (ds, os) = (d.to_str().unwrap(), out.to_str().unwrap());
    let o = run(&["--milestone", "m1", "--dir", ds, "--out", os]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        std::fs::read_to_string(&out)
            .unwrap()
            .contains("**MISSING**")
    );
    let o = run(&[
        "--milestone",
        "m1",
        "--dir",
        ds,
        "--out",
        os,
        "--require-complete",
    ]);
    assert!(!o.status.success());

    let d = full("cli-full");
    let out = d.join("GATE.md");
    let o = run(&[
        "--milestone",
        "m1",
        "--dir",
        d.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--require-complete",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn a_stray_or_misnamed_result_file_still_makes_the_total_not_valid() {
    let d = full("find-stray");
    std::fs::write(d.join("findability/results/foo.toml"), "not toml [").unwrap();
    let g = build(&d);
    assert_eq!(total(&g), Status::NotValid);
    assert!(m1::render(&g).contains("results/foo.toml"));
}

#[test]
fn a_kit_problem_makes_the_row_not_valid() {
    let d = full("find-kit");
    std::fs::write(d.join("findability/sheets/P1.md"), "wrong").unwrap();
    let g = build(&d);
    assert_eq!(total(&g), Status::NotValid);
}
