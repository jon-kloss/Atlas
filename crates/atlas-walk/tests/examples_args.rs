//! The `watch` example refuses a file given as the folder, like `walk`.
use std::process::Command;

#[test]
fn watch_refuses_a_file() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.txt");
    std::fs::write(&f, "x").unwrap();
    let out = Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "atlas-walk", "--example", "watch", "--"])
        .arg(&f)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a folder"));
}
