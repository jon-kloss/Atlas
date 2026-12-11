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
