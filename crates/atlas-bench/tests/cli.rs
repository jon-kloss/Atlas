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
