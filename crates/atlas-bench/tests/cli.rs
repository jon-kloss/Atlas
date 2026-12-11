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
    assert!(
        bin()
            .args(["selftest", "--host-label", "test", "--out"])
            .arg(&out)
            .status()
            .unwrap()
            .success()
    );
    let text = std::fs::read_to_string(out.join("test-selftest.json")).unwrap();
    let lower = text.to_lowercase();
    let mut forbidden: Vec<String> = Vec::new();
    for var in ["USER", "USERNAME", "LOGNAME"] {
        if let Ok(v) = std::env::var(var) {
            forbidden.push(v);
        }
    }
    for var in ["HOME", "USERPROFILE"] {
        if let Ok(v) = std::env::var(var) {
            forbidden.push(v);
        }
    }
    for var in ["HOSTNAME", "COMPUTERNAME"] {
        if let Ok(v) = std::env::var(var) {
            forbidden.push(v);
        }
    }
    if let Ok(h) = std::fs::read_to_string("/etc/hostname") {
        forbidden.push(h);
    }
    let mut checked = 0;
    for f in forbidden {
        let f = f.trim().to_lowercase();
        // A path like "/" or a one-character name would match everything.
        if f.len() < 3 {
            continue;
        }
        checked += 1;
        assert!(!lower.contains(&f), "report contains {f:?}");
    }
    assert!(checked > 0, "no user, home or host value to scan for");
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
