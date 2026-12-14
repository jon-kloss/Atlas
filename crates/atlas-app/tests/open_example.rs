//! Regression test for #462: `open --links` must print the links line, not
//! fail on the Off the driver publishes before the live index starts.

use std::path::PathBuf;
use std::process::Command;

fn example() -> Option<PathBuf> {
    // CARGO_TARGET_TMPDIR is <target>/tmp; the examples are built beside it
    // in the profile folder.
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let name = if cfg!(windows) { "open.exe" } else { "open" };
    let p = tmp.parent()?.join("debug/examples").join(name);
    p.exists().then_some(p)
}

#[test]
fn open_with_links_prints_the_links_line() {
    let Some(bin) = example() else {
        eprintln!("open example not built; skipped");
        return;
    };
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
    let out = Command::new(bin)
        .arg(&repo)
        .args(["--links", "--times", "1", "--cache"])
        .arg(dir.path().join("cache"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "failed: {err}");
    assert!(text.contains("atlas links: links_ms="), "stdout: {text}");
}
