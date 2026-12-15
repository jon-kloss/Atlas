//! Regression test for #462: `open --links` must print the links line, not
//! fail on the Off the driver publishes before the live index starts.

use std::path::PathBuf;
use std::process::Command;

fn example() -> PathBuf {
    // CARGO_TARGET_TMPDIR is <target>/tmp; examples sit in the profile folder.
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let name = if cfg!(windows) { "open.exe" } else { "open" };
    ["debug", "release"]
        .iter()
        .map(|p| tmp.parent().unwrap().join(p).join("examples").join(name))
        .find(|p| p.exists())
        .expect("the open example is not built (cargo build -p atlas-app --example open)")
}

#[test]
fn open_with_links_prints_the_links_line() {
    let bin = example();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    for f in 0..3 {
        std::fs::write(
            repo.join("src").join(format!("m{f}.rs")),
            format!("pub fn f{f}() -> u32 {{\n    {f}\n}}\n"),
        )
        .unwrap();
    }
    let child = Command::new(bin)
        .arg(&repo)
        .args(["--links", "--times", "1", "--cache"])
        .arg(dir.path().join("cache"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(child.wait_with_output()).ok());
    let out = rx
        .recv_timeout(std::time::Duration::from_secs(90))
        .unwrap_or_else(|_| {
            let _ = Command::new("kill").arg(pid.to_string()).status();
            panic!("the open example did not finish in 90 s");
        })
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "failed: {err}");
    assert!(text.contains("atlas links: links_ms="), "stdout: {text}");
}

#[test]
fn times_zero_is_a_usage_error_and_writes_no_report() {
    let bin = example();
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("r.json");
    let out = Command::new(bin)
        .arg(dir.path())
        .args(["--times", "0", "--host-label", "t", "--report"])
        .arg(&report)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--times must be at least 1"));
    assert!(!report.exists());
}
