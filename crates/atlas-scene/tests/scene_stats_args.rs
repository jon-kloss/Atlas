//! `scene_stats --store` on a missing store exits with an error, not a panic.
use std::process::Command;

#[test]
fn missing_store_is_an_error_not_a_panic() {
    let exe = std::env::current_exe().unwrap();
    let bin = exe
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples/scene_stats");
    assert!(
        bin.exists(),
        "example not built: run `cargo test -p <crate>` without a test filter"
    );
    let out = Command::new(bin)
        .args(["--store"])
        .arg(std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-such-store.sqlite"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains("cannot open store") && !err.contains("panicked"),
        "{err}"
    );
}
