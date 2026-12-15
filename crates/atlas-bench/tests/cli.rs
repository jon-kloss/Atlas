//! End-to-end tests of the binary and the privacy rule.

use std::process::Command;

use atlas_bench::{Report, SCHEMA_VERSION};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("atlas-bench-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn selftest_writes_report_that_round_trips() {
    let out = temp_dir("rt");
    let status = bin()
        .args(["selftest", "--host-label", "test", "--out"])
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    let text = std::fs::read_to_string(out.join("test-selftest.json")).unwrap();
    let r: Report = serde_json::from_str(&text).unwrap();
    assert_eq!(r.schema_version, SCHEMA_VERSION);
    assert_eq!(r.suite, "selftest");
    assert_eq!(r.host_label, "test");
    assert!(!r.host.os_name.is_empty());
    assert!(!r.host.cpu_brand.is_empty());
    assert!(r.host.logical_cores >= 1);
    assert!(r.host.memory_bytes > 0);
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn report_contains_no_user_name_hostname_or_home_path() {
    let out = temp_dir("privacy");
    // Known fake identity injected into the child, so the scan is deterministic.
    let fakes = [
        "zz-fake-user-qx",
        "/home/zz-fake-home-qx",
        "zz-fake-host-qx",
    ];
    assert!(
        bin()
            .args(["selftest", "--host-label", "test", "--out"])
            .arg(&out)
            .env("USER", fakes[0])
            .env("USERNAME", fakes[0])
            .env("LOGNAME", fakes[0])
            .env("HOME", fakes[1])
            .env("USERPROFILE", fakes[1])
            .env("HOSTNAME", fakes[2])
            .env("COMPUTERNAME", fakes[2])
            .status()
            .unwrap()
            .success()
    );
    let text = std::fs::read_to_string(out.join("test-selftest.json")).unwrap();
    let lower = text.to_lowercase();
    for f in fakes {
        assert!(!lower.contains(f), "report contains {f:?}");
    }
    // Real values: only long, path-like or hostname strings, never a short bare
    // user name that could match words such as "Ubuntu" or "macOS".
    let mut real: Vec<String> = Vec::new();
    for var in ["HOME", "USERPROFILE"] {
        real.extend(std::env::var(var).ok());
    }
    real.extend(std::fs::read_to_string("/etc/hostname").ok());
    for r in real {
        let r = r.trim().to_lowercase();
        if r.len() >= 6 {
            assert!(!lower.contains(&r), "report contains {r:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn bad_host_label_is_a_clear_error() {
    let out = temp_dir("bad");
    let o = bin()
        .args(["selftest", "--host-label", "Bad Label!", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("invalid host label"), "{err}");
    assert!(!out.exists(), "nothing should be written");
}

#[test]
fn unknown_suite_lists_available() {
    let o = bin()
        .args(["nope", "--host-label", "test"])
        .output()
        .unwrap();
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("unknown suite") && err.contains("selftest"),
        "{err}"
    );
}

#[test]
fn frame_rejects_bad_arguments_before_running() {
    for args in [
        ["--size", "100"],
        ["--size", "0x10"],
        ["--mode", "fast"],
        ["--frames", "0"],
        ["--seed", "zz"],
        ["--buildings", "-1"],
    ] {
        let out = temp_dir("frame-bad");
        let o = bin()
            .args(["frame", "--host-label", "test", "--out"])
            .arg(&out)
            .args(args)
            .output()
            .unwrap();
        assert!(!o.status.success(), "{args:?}");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(
            err.contains(args[0]) || err.contains("frames") || err.contains(args[1]),
            "{args:?}: {err}"
        );
        assert!(!out.join("test-frame.json").exists(), "{args:?}");
    }
}

/// The CI smoke run, small. Without an adapter the report says so.
#[test]
fn frame_offscreen_writes_report_and_csv() {
    let out = temp_dir("frame");
    let o = bin()
        .args([
            "frame",
            "--host-label",
            "test",
            "--buildings",
            "3000",
            "--frames",
            "20",
            "--mode",
            "offscreen",
            "--size",
            "64x36",
            "--seed",
            "0x2a",
            "--out",
        ])
        .arg(&out)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let r: Report =
        serde_json::from_str(&std::fs::read_to_string(out.join("test-frame.json")).unwrap())
            .unwrap();
    assert_eq!(r.suite, "frame");
    assert_eq!(r.params["frames"], 20);
    assert_eq!(r.params["seed"], "0x000000000000002a");
    assert_eq!(r.params["mode"], "offscreen");
    let csv = std::fs::read_to_string(out.join("test-frame-times.csv")).unwrap();
    if r.notes.iter().any(|n| n.contains("skipped: no adapter")) {
        assert!(r.gpu.is_none());
    } else {
        assert_eq!(csv.lines().count(), 21);
        let gpu = r.gpu.as_ref().unwrap();
        assert_eq!((gpu.surface_width, gpu.surface_height), (64, 36));
        assert!(r.measurements.iter().any(|m| m.id == "frame_ms.offscreen"));
        assert!(r.measurements.iter().all(|m| m.id != "frame_ms.window"));
    }
    let _ = std::fs::remove_dir_all(&out);
}

/// A small offscreen frame run with extra arguments; the report it wrote
/// (`<label>-frame<variant>.json`) and whether the machine had an adapter.
fn small_frame_run(out: &std::path::Path, extra: &[&str]) -> std::process::Output {
    bin()
        .args([
            "frame",
            "--host-label",
            "test",
            "--buildings",
            "3000",
            "--frames",
            "12",
            "--mode",
            "offscreen",
            "--size",
            "64x36",
            "--seed",
            "0x2a",
            "--out",
        ])
        .arg(out)
        .args(extra)
        .output()
        .unwrap()
}

fn read_report(path: std::path::PathBuf) -> Report {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn has_adapter(r: &Report) -> bool {
    r.gpu.is_some()
}

/// `--features all` (the default) and `--features m0` both run and write
/// valid reports that say what was on (#118).
#[test]
fn frame_features_all_and_m0_write_valid_reports() {
    let out = temp_dir("frame-features");
    for (features, file) in [("all", "test-frame.json"), ("m0", "test-frame-m0.json")] {
        let o = small_frame_run(&out, &["--features", features]);
        assert!(
            o.status.success(),
            "{features}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let r = read_report(out.join(file));
        assert_eq!(r.params["m1"]["features"], features, "{features}");
        let m1 = &r.params["m1"];
        assert_eq!(m1["low_power"]["in_force"], false);
        assert_eq!(
            m1["governor"]["mode"].as_str().unwrap().split(':').next(),
            Some("observe-only")
        );
        if !has_adapter(&r) {
            continue;
        }
        let id = |id: &str| r.measurements.iter().find(|m| m.id == id);
        assert_eq!(m1["labels_on"], features == "all");
        assert_eq!(m1["governor"]["renderer_rung_pinned"], true);
        // The renderer's own governor is fed nothing, so it stays where it
        // started (the top of what the device can draw: `full` on a GPU
        // with HDR and MSAA).
        assert_eq!(
            m1["governor"]["renderer_rung_start"],
            m1["governor"]["renderer_rung_end"]
        );
        let render = r.render.as_ref().unwrap();
        if features == "all" {
            // Bloom, labels, picks and the 2D pass are in the report.
            assert!(render.bloom.is_some());
            for needed in [
                "label_place_ms",
                "labels.max",
                "pick_draw_calls.max",
                "popped_fade_share",
                "frame_ms.offscreen.2d",
                "instances.max.2d",
            ] {
                assert!(id(needed).is_some(), "{needed}");
            }
            assert!(id("labels.max").unwrap().value <= 60.0);
            assert!(id("instances.max").unwrap().value <= 4_000.0);
            assert!(id("draw_calls.max").unwrap().value <= 200.0);
        } else {
            assert_eq!(render.bloom.as_deref(), Some("off"));
            assert_eq!(render.label(), "ldr");
            assert!(id("label_place_ms").is_none());
            assert!(id("frame_ms.offscreen.2d").is_none());
        }
    }
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn frame_rejects_bad_features() {
    for bad in [
        "",
        "nope",
        "shapes,",
        "bloom",
        "theme-night,theme-blueprint",
        "all,m0",
    ] {
        let out = temp_dir("frame-bad-features");
        let o = bin()
            .args(["frame", "--host-label", "test", "--out"])
            .arg(&out)
            .args(["--features", bad])
            .output()
            .unwrap();
        assert!(!o.status.success(), "{bad:?}");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("--features"), "{bad:?}: {err}");
        assert!(!out.join("test-frame.json").exists(), "{bad:?}");
    }
}

/// `--ablate` runs each switch off beside the main run, offscreen, and
/// refuses a window-only run (a window cannot be opened twice).
#[test]
fn frame_ablate_writes_one_report_per_variant() {
    let out = temp_dir("frame-ablate");
    let o = small_frame_run(
        &out,
        &["--features", "shapes,labels,hdr,bloom,2d", "--ablate"],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let main = read_report(out.join("test-frame-shapes-labels-hdr-bloom-2d.json"));
    let variants = [
        "no-shapes",
        "no-labels",
        "no-hdr",
        "no-bloom",
        "blueprint",
        "m0",
    ];
    let mut gpu = has_adapter(&main);
    for v in variants {
        let r = read_report(out.join(format!("test-frame-{v}.json")));
        assert_eq!(r.params["m1"]["ablation"], v);
        assert_eq!(r.params["mode"], "offscreen");
        assert!(
            out.join(format!("test-frame-{v}-times.csv")).is_file(),
            "{v}"
        );
        gpu &= has_adapter(&r);
    }
    if gpu {
        let bloom = |name: &str| {
            let r = read_report(out.join(format!("test-frame-{name}.json")));
            r.params["m1"]["bloom_in_force"]
                .as_str()
                .map(str::to_string)
        };
        assert_eq!(bloom("no-bloom").as_deref(), Some("off"));
        assert_eq!(
            bloom("blueprint").as_deref(),
            Some("off"),
            "Blueprint has no bloom"
        );
        assert_eq!(bloom("m0").as_deref(), Some("off"));
        assert_eq!(main.params["m1"]["bloom_in_force"], "full");
    }
    let _ = std::fs::remove_dir_all(&out);

    let out = temp_dir("frame-ablate-window");
    let o = bin()
        .args([
            "frame",
            "--host-label",
            "test",
            "--ablate",
            "--mode",
            "window",
            "--out",
        ])
        .arg(&out)
        .output()
        .unwrap();
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("--ablate") && err.contains("offscreen"),
        "{err}"
    );
    assert!(!out.join("test-frame.json").exists());
}

#[test]
fn huge_counts_are_refused_with_exit_2() {
    for args in [
        ["--buildings", "4294967295"],
        ["--buildings", "100000001"],
        ["--buildings", "0"],
        ["--frames", "4294967295"],
        ["--frames", "10000001"],
    ] {
        let o = bin()
            .args(["frame", "--host-label", "test"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        let e = String::from_utf8_lossy(&o.stderr);
        assert!(e.contains(" to "), "{args:?}: {e}");
    }
}

#[test]
fn unwritable_out_fails_before_the_run() {
    let base = temp_dir("badout");
    std::fs::create_dir_all(&base).unwrap();
    let file = base.join("file");
    std::fs::write(&file, "x").unwrap();
    let o = bin()
        .args(["selftest", "--host-label", "test", "--out"])
        .arg(file.join("sub"))
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    let e = String::from_utf8_lossy(&o.stderr);
    assert!(e.contains("output folder"), "{e}");
    assert!(!String::from_utf8_lossy(&o.stdout).contains("wrote"));
    let _ = std::fs::remove_dir_all(&base);
}

fn fixture_repo(tag: &str) -> std::path::PathBuf {
    let d = temp_dir(tag);
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(d.join("src/a.rs"), "fn a() {}\n").unwrap();
    std::fs::write(d.join("src/b.rs"), "fn b() {}\nfn c() {}\n").unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&d)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "one"]);
    d
}

#[test]
fn layout_determinism_smoke_passes_and_writes_a_report() {
    let repo = fixture_repo("ld-repo");
    let out = temp_dir("ld-out");
    let status = bin()
        .args(["layout-determinism", "--host-label", "test", "--repo"])
        .arg(&repo)
        .args(["--threads-a", "1", "--threads-b", "2", "--out"])
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    let text = std::fs::read_to_string(out.join(format!(
        "test-layout-determinism-{}.json",
        repo.file_name().unwrap().to_string_lossy().to_lowercase()
    )))
    .unwrap();
    let r: Report = serde_json::from_str(&text).unwrap();
    assert_eq!(r.schema_version, SCHEMA_VERSION);
    let m = |id: &str| r.measurements.iter().find(|m| m.id == id).unwrap();
    assert_eq!(m("lock_identical").value, 1.0);
    assert!(m("plots").value >= 2.0);
    assert_eq!(r.params["lock_blake3"].as_str().unwrap().len(), 64);
    assert!(!text.contains(&repo.to_string_lossy().into_owned()));
}

#[test]
fn layout_determinism_exits_non_zero_on_a_difference() {
    let repo = fixture_repo("ld-bad-repo");
    let out = temp_dir("ld-bad-out");
    let status = bin()
        .env("ATLAS_LAYOUT_DETERMINISM_PERTURB", "1")
        .args(["layout-determinism", "--host-label", "test", "--repo"])
        .arg(&repo)
        .arg("--out")
        .arg(&out)
        .status()
        .unwrap();
    assert!(!status.success());
    let text = std::fs::read_to_string(out.join(format!(
        "test-layout-determinism-{}.json",
        repo.file_name().unwrap().to_string_lossy().to_lowercase()
    )))
    .unwrap();
    assert!(text.contains("\"fail\""));
}

#[test]
fn layout_determinism_needs_a_repo() {
    let out = temp_dir("ld-norepo");
    let status = bin()
        .args(["layout-determinism", "--host-label", "test", "--out"])
        .arg(&out)
        .status()
        .unwrap();
    assert!(!status.success());
}

#[test]
fn blast_radius_smoke_writes_a_report() {
    let out = temp_dir("blast");
    let status = bin()
        .args([
            "blast-radius",
            "--host-label",
            "test",
            "--files",
            "2000",
            "--queries",
            "50",
            "--out",
        ])
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    let text = std::fs::read_to_string(out.join("test-blast-radius.json")).unwrap();
    let r: Report = serde_json::from_str(&text).unwrap();
    assert_eq!(r.suite, "blast-radius");
    assert_eq!(r.params["files"], 2000);
    assert_eq!(r.params["depth"], 3);
    let ids: Vec<&str> = r.measurements.iter().map(|m| m.id.as_str()).collect();
    assert!(ids.contains(&"high_in_degree.p99_ms"));
    assert!(ids.contains(&"random.p99_ms"));
    // Not 100,000 files: no gate budget.
    assert!(r.measurements.iter().all(|m| m.budget.is_none()));
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn blast_radius_edge_options_still_exit_zero() {
    let out = temp_dir("blast-edge");
    for extra in [["--depth", "0"], ["--depth", "4000000000"]] {
        let status = bin()
            .args([
                "blast-radius",
                "--host-label",
                "test",
                "--files",
                "300",
                "--queries",
                "5",
                "--out",
            ])
            .arg(&out)
            .args(extra)
            .status()
            .unwrap();
        assert!(status.success(), "{extra:?}");
    }
    let status = bin()
        .args([
            "blast-radius",
            "--host-label",
            "test",
            "--files",
            "1",
            "--queries",
            "5",
            "--out",
        ])
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    let _ = std::fs::remove_dir_all(&out);
}

// ---- accuracy (#308) ----

fn scip_fixture(lang: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../atlas-resolve/tests/fixtures/scip")
        .join(lang)
}

/// A copy of a fixture project in a fresh temporary folder named `name`.
fn copy_fixture(lang: &str, name: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let t = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &t);
            } else {
                std::fs::copy(e.path(), t).unwrap();
            }
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let dst = tmp.path().join(name);
    copy(&scip_fixture(lang), &dst);
    (tmp, dst)
}

fn accuracy(
    repo: &std::path::Path,
    scip: &std::path::Path,
    out: &std::path::Path,
    extra: &[&str],
) -> std::process::Output {
    bin()
        .args(["accuracy", "--host-label", "test", "--repo"])
        .arg(repo)
        .arg("--scip")
        .arg(scip)
        .arg("--out")
        .arg(out)
        .args(extra)
        .output()
        .unwrap()
}

fn stderr(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn accuracy_without_a_store_indexes_with_links() {
    // Bug #407: the temporary index had no resolve stage, so every recall was 0.
    let out = tempfile::tempdir().unwrap();
    let repo = scip_fixture("rust");
    let o = accuracy(
        &repo,
        &repo.join("index.scip"),
        out.path(),
        &["--misses", "50"],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    let text = std::fs::read_to_string(out.path().join("test-accuracy-rust.json")).unwrap();
    let r: Report = serde_json::from_str(&text).unwrap();
    assert_eq!(r.suite, "accuracy");
    let get = |id: &str| r.measurements.iter().find(|m| m.id == id);
    for (id, want) in [
        ("rust.imports.recall_resolved", 1.0),
        ("rust.imports.precision_resolved", 1.0),
        ("rust.calls.recall_resolved", 0.5),
        ("rust.calls.precision_resolved", 1.0),
    ] {
        assert_eq!(get(id).unwrap().value, want, "{id}");
    }
    assert!(!r.notes.iter().any(|n| n.starts_with("no edges in store")));
    assert_eq!(get("rust.mapping.callable_rate").unwrap().value, 1.0);
    assert_eq!(
        get("rust.mapping.documents_matched_rate").unwrap().value,
        1.0
    );
    assert_eq!(get("index.name_check_rate").unwrap().value, 1.0);
    assert!(String::from_utf8_lossy(&o.stdout).contains("3 of 3 documents match a file"));
    assert_eq!(r.params["repository"], "rust");
    assert_eq!(r.params["scip_tool"], "rust-analyzer");
    assert_eq!(r.params["scip_bytes"], 5345);
    // No absolute path: neither the repository's nor the temporary folder's.
    let root = std::fs::canonicalize(&repo).unwrap();
    assert!(!text.contains(root.to_str().unwrap()));
    assert!(!text.contains(out.path().to_str().unwrap()));
    assert!(!text.contains("file:///"));
    // The miss list is sorted by path and line.
    let misses = std::fs::read_to_string(out.path().join("test-accuracy-rust-misses.txt")).unwrap();
    let fns: Vec<&str> = misses.lines().filter(|l| l.starts_with("FN ")).collect();
    assert_eq!(
        fns,
        ["FN src/util.rs:10  src/util.rs::total -> src/shape.rs::area [possible]"]
    );
    assert!(misses.contains("## rust calls: 0 false positives, 1 false negatives"));
}

#[test]
fn accuracy_reports_are_identical_apart_from_the_start_time() {
    let repo = scip_fixture("python");
    let scip = repo.join("index.scip");
    let mut texts = Vec::new();
    for _ in 0..2 {
        let out = tempfile::tempdir().unwrap();
        let o = accuracy(&repo, &scip, out.path(), &[]);
        assert!(o.status.success(), "{}", stderr(&o));
        let t = std::fs::read_to_string(out.path().join("test-accuracy-python.json")).unwrap();
        let kept: Vec<String> = t
            .lines()
            .filter(|l| !l.contains("\"started_utc\""))
            .map(str::to_string)
            .collect();
        texts.push(kept);
    }
    assert_eq!(texts[0], texts[1]);
}

#[test]
fn accuracy_refuses_bad_inputs_with_the_cause() {
    let out = tempfile::tempdir().unwrap();
    let rust = scip_fixture("rust");
    let scip = rust.join("index.scip");

    // A truncated index.
    let cut = out.path().join("cut.scip");
    let bytes = std::fs::read(&scip).unwrap();
    std::fs::write(&cut, &bytes[..bytes.len() / 2]).unwrap();
    let o = accuracy(&rust, &cut, out.path(), &[]);
    assert!(!o.status.success());
    assert!(
        stderr(&o).contains("not a readable SCIP index"),
        "{}",
        stderr(&o)
    );

    // An index of another repository.
    let o = accuracy(
        &rust,
        &scip_fixture("python").join("index.scip"),
        out.path(),
        &[],
    );
    assert!(!o.status.success());
    assert!(stderr(&o).contains("root mismatch"), "{}", stderr(&o));

    // An index of another commit: every line moved down by one.
    let (_tmp, moved) = copy_fixture("rust", "moved");
    for f in ["lib.rs", "shape.rs", "util.rs"] {
        let p = moved.join("src").join(f);
        let t = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p, format!("\n{t}")).unwrap();
    }
    let o = accuracy(&moved, &scip, out.path(), &[]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("stale index"), "{}", stderr(&o));

    // A store of another repository.
    let store = out.path().join("python.sqlite");
    {
        let mut s = atlas_graph::Store::create(&store).unwrap();
        let opts = atlas_index::IndexOptions::new(scip_fixture("python"));
        atlas_index::index_cold(
            &opts,
            &mut s,
            &|_| {},
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
    }
    let store_arg = store.to_str().unwrap();
    let o = accuracy(&rust, &scip, out.path(), &["--store", store_arg]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("root mismatch"), "{}", stderr(&o));

    // The same store with its own index is accepted.
    let py = scip_fixture("python");
    let o = accuracy(
        &py,
        &py.join("index.scip"),
        out.path(),
        &["--store", store_arg],
    );
    assert!(o.status.success(), "{}", stderr(&o));

    // Over the size limit, a bad language, a missing --scip.
    let o = accuracy(&rust, &scip, out.path(), &["--scip-max-bytes", "100"]);
    assert!(
        stderr(&o).contains("over the limit of 100 bytes"),
        "{}",
        stderr(&o)
    );
    let o = accuracy(&rust, &scip, out.path(), &["--lang", "cobol"]);
    assert!(stderr(&o).contains("--lang must be rust, python or typescript"));
    let o = accuracy(&rust, &scip, out.path(), &["--lang", "python"]);
    assert!(stderr(&o).contains("no documents"), "{}", stderr(&o));
    let o = bin()
        .args(["accuracy", "--host-label", "test", "--repo"])
        .arg(&rust)
        .arg("--out")
        .arg(out.path())
        .output()
        .unwrap();
    assert!(stderr(&o).contains("accuracy needs --scip"));
}

/// #389: a stderr that cannot be written (/dev/full, every write fails) ends the run quietly
/// with 141, not a panic. Linux only; the failure is there from the first write, so no race.
#[cfg(target_os = "linux")]
#[test]
fn unwritable_stderr_does_not_panic() {
    use std::process::Stdio;
    let out = temp_dir("closed-stderr");
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    // An unknown suite fails after printing its error to stderr.
    let res = bin()
        .args(["no-such-suite", "--host-label", "test", "--out"])
        .arg(&out)
        .stdout(Stdio::piped())
        .stderr(full)
        .output()
        .unwrap();
    assert_eq!(res.status.code(), Some(141));
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn index_links_refuses_zero_threads() {
    let repo = fixture_repo("il-zero");
    let out = temp_dir("il-zero-out");
    let o = bin()
        .args([
            "index-links",
            "--host-label",
            "test",
            "--threads",
            "0",
            "--repo",
        ])
        .arg(&repo)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("at least 1"));
}
