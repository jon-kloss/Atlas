//! `layout-replay` on a scripted 30-commit repository built with the `git`
//! binary at test time (story #96). The expected numbers are worked out by
//! hand from the script below.

use std::path::Path;
use std::process::Command;

use atlas_bench::suites::layout_replay::{ReplayRun, replay_repo};

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn git(dir: &Path, secs: i64, args: &[&str]) {
    let date = format!("@{secs} +0000");
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", null)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// `n` lines of code.
fn code(n: usize) -> String {
    (0..n).map(|i| format!("let x{i} = {i};\n")).collect()
}

/// Commit 0 and 30 more. Returns the folder.
///
/// Commit 0: 8 indexed files: src/a.rs, src/b.rs, src/c.rs, src/util/u.rs,
/// docs/guide.md, docs/img.png, .gitignore, README.md; left out: vendor/v.rs
/// (walk rule), build/out.rs (force-added, matched by .gitignore).
///
/// Commits 1 to 30, by number:
/// - 1-10: edit src/a.rs, a few lines each (no bucket change).
/// - 11: add src/d.rs and src/e.rs.
/// - 12: rename src/b.rs to src/b2.rs (same folder).
/// - 13: move src/c.rs to src/util/c.rs (another directory).
/// - 14: delete docs/guide.md.
/// - 15: add tools/t.rs (a new district).
/// - 16-20: edit src/util/u.rs.
/// - 21: grow src/d.rs from 10 to 300 lines (bucket change).
/// - 22: add vendor/w.rs (left out).
/// - 23: move src/d.rs and src/e.rs to lib/ (a new district).
/// - 24-30: add one file each in src/ (f24.rs .. f30.rs).
fn build(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let mut t = 1_700_000_000i64;
    git(dir, t, &["init", "-q"]);
    write(dir, "src/a.rs", &code(20));
    write(dir, "src/b.rs", &code(30));
    write(dir, "src/c.rs", &code(40));
    write(dir, "src/util/u.rs", &code(5));
    write(dir, "docs/guide.md", "# Guide\n\ntext\n");
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(dir.join("docs/img.png"), [0u8, 1, 2, 3, 0, 255]).unwrap();
    write(dir, ".gitignore", "build/\n");
    write(dir, "README.md", "readme\n");
    write(dir, "vendor/v.rs", &code(3));
    write(dir, "build/out.rs", &code(3));
    git(dir, t, &["add", "-A"]);
    git(dir, t, &["add", "-f", "build/out.rs"]);
    git(dir, t, &["commit", "-q", "-m", "c0"]);

    for k in 1..=10 {
        write(dir, "src/a.rs", &code(20 + k / 5));
        commit(dir, &mut t, &format!("c{k}"));
    }
    write(dir, "src/d.rs", &code(10));
    write(dir, "src/e.rs", &code(10));
    commit(dir, &mut t, "c11");
    git(dir, 0, &["mv", "src/b.rs", "src/b2.rs"]);
    commit(dir, &mut t, "c12");
    git(dir, 0, &["mv", "src/c.rs", "src/util/c.rs"]);
    commit(dir, &mut t, "c13");
    git(dir, 0, &["rm", "-q", "docs/guide.md"]);
    commit(dir, &mut t, "c14");
    write(dir, "tools/t.rs", &code(8));
    commit(dir, &mut t, "c15");
    for k in 16..=20 {
        write(dir, "src/util/u.rs", &code(5 + k - 15));
        commit(dir, &mut t, &format!("c{k}"));
    }
    write(dir, "src/d.rs", &code(300));
    commit(dir, &mut t, "c21");
    write(dir, "vendor/w.rs", &code(3));
    commit(dir, &mut t, "c22");
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    git(dir, 0, &["mv", "src/d.rs", "lib/d.rs"]);
    git(dir, 0, &["mv", "src/e.rs", "lib/e.rs"]);
    commit(dir, &mut t, "c23");
    for k in 24..=30 {
        write(dir, &format!("src/f{k}.rs"), &code(4));
        commit(dir, &mut t, &format!("c{k}"));
    }
}

fn commit(dir: &Path, t: &mut i64, msg: &str) {
    *t += 60;
    git(dir, *t, &["add", "-A"]);
    git(dir, *t, &["commit", "-q", "--allow-empty", "-m", msg]);
}

fn fixture(tag: &str) -> Option<std::path::PathBuf> {
    if !git_available() {
        eprintln!("skipped: the git binary is not available");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("atlas-replay-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    build(&dir);
    Some(dir)
}

fn without_time(mut r: ReplayRun) -> ReplayRun {
    r.wall_s = 0.0;
    r
}

#[test]
fn replays_the_scripted_history() {
    let Some(dir) = fixture("main") else { return };
    let r = replay_repo(&dir, 30, 10).unwrap();
    let rep = &r.report;
    assert_eq!(r.history, 31);
    assert_eq!(rep.commits, 30);
    assert_eq!(rep.windows, 21);
    assert_eq!(
        r.files_start, 8,
        "vendor/ and the ignored build/ are left out"
    );
    assert_eq!(r.skipped_start.walk_rules, 1);
    assert_eq!(r.skipped_start.ignore_files, 1);
    assert_eq!(rep.plots_start, 8);
    // +2 (11) -1 (14) +1 (15) +7 (24-30); vendor/w.rs left out.
    assert_eq!(rep.plots_end, 8 + 2 - 1 + 1 + 7);
    assert_eq!(r.files_end, rep.plots_end);
    assert_eq!(rep.added, 2 + 1 + 7);
    assert_eq!(rep.removed, 1);
    // src/c.rs to src/util (13); src/d.rs and src/e.rs into the new lib
    // district (23).
    assert_eq!(rep.directory_moves, 3);
    assert_eq!(r.plan_moves, 0);
    // Nothing the layout itself moved: the gate share is 0 everywhere.
    assert_eq!(rep.worst_gate.unwrap().share.num, 0);
    assert_eq!(rep.gate_windows_over_budget, 0);
    assert_eq!(rep.pass(), Some(true));
    // Every-move share: no window of 10 holds both commit 13 and 23, so the
    // worst is the two files of commit 23 over the fewest plots at a window
    // start that still reaches commit 23: 9 plots, at commit 14.
    let worst = rep.worst.unwrap();
    assert_eq!((worst.share.num, worst.share.den, worst.start), (2, 9, 14));
    let detail = r.worst_every.as_ref().unwrap();
    assert_eq!(detail.top_commits.len(), 1);
    assert_eq!((detail.top_commits[0].0, detail.top_commits[0].2), (23, 2));
    assert!(r.invariants_ok);
    assert_eq!(r.boundary_files, 0, "the whole history is there");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replaying_twice_gives_the_same_run() {
    let Some(dir) = fixture("twice") else { return };
    let a = without_time(replay_repo(&dir, 30, 10).unwrap());
    let b = without_time(replay_repo(&dir, 30, 10).unwrap());
    assert_eq!(a, b);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn refuses_more_commits_than_the_history_holds() {
    let Some(dir) = fixture("short") else { return };
    let e = replay_repo(&dir, 31, 10).unwrap_err().to_string();
    assert!(e.contains("needs 32") && e.contains("--history"), "{e}");
    let e = replay_repo(&dir, 30, 31).unwrap_err().to_string();
    assert!(e.contains("--window"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_cli_writes_a_report_without_paths() {
    let Some(dir) = fixture("cli") else { return };
    let out = dir.with_extension("out");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
        .args(["layout-replay", "--host-label", "test", "--commits", "30"])
        .args(["--window", "10", "--repo"])
        .arg(&dir)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        st.status.success(),
        "{}",
        String::from_utf8_lossy(&st.stderr)
    );
    let files: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().collect();
    assert_eq!(files.len(), 1);
    let name = files[0].file_name().to_string_lossy().into_owned();
    assert!(
        name.starts_with("test-layout-replay-atlas-replay-cli-") && name.ends_with("-30.json"),
        "{name}"
    );
    let text = std::fs::read_to_string(files[0].path()).unwrap();
    assert!(text.contains("\"gate_windows_over_budget\""));
    assert!(!text.contains("src/"), "no file paths in the report");
    assert!(!text.contains(&*dir.to_string_lossy()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_unit_over_placed_files_waits_for_a_re_survey() {
    if !git_available() {
        eprintln!("skipped: the git binary is not available");
        return;
    }
    let dir = std::env::temp_dir().join(format!("atlas-replay-units-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut t = 1_700_000_000i64;
    git(&dir, t, &["init", "-q"]);
    write(&dir, "src/a.rs", &code(10));
    write(&dir, "tools/t.rs", &code(10));
    write(&dir, "tools/sub/s.rs", &code(10));
    commit(&dir, &mut t, "c0");
    // 1: a unit over tools/, whose files are already placed: deferred.
    write(&dir, "tools/Cargo.toml", "[package]\nname = \"tools\"\n");
    commit(&dir, &mut t, "c1");
    // 2: a unit over a new folder: a new district.
    write(&dir, "crates/x/Cargo.toml", "[package]\nname = \"x\"\n");
    write(&dir, "crates/x/src/lib.rs", &code(10));
    commit(&dir, &mut t, "c2");
    // 3: the deferred unit's manifest goes again.
    git(&dir, 0, &["rm", "-q", "tools/Cargo.toml"]);
    commit(&dir, &mut t, "c3");
    let r = replay_repo(&dir, 3, 1).unwrap();
    assert_eq!(r.deferred_units, 1);
    assert_eq!(r.plan_moves, 0);
    assert_eq!(r.report.moved, 0);
    assert_eq!(r.report.directory_moves, 0);
    let changes: Vec<_> = r
        .unit_changes
        .iter()
        .map(|u| (u.commit, u.added, u.removed, u.deferred))
        .collect();
    assert_eq!(changes, vec![(1, 0, 0, 1), (2, 1, 0, 0)]);
    assert!(r.invariants_ok);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_second_unit_that_would_regroup_the_plan_is_deferred() {
    if !git_available() {
        eprintln!("skipped: the git binary is not available");
        return;
    }
    let dir = std::env::temp_dir().join(format!("atlas-replay-regroup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut t = 1_700_000_000i64;
    git(&dir, t, &["init", "-q"]);
    // One unit at the root: its first-level folders are the districts.
    write(&dir, "Cargo.toml", "[package]\nname = \"root\"\n");
    write(&dir, "src/a.rs", &code(10));
    write(&dir, "benches/b.rs", &code(10));
    commit(&dir, &mut t, "c0");
    // 1: a second unit over a new folder would end the one-unit layout.
    write(&dir, "crates/x/Cargo.toml", "[package]\nname = \"x\"\n");
    write(&dir, "crates/x/src/lib.rs", &code(10));
    commit(&dir, &mut t, "c1");
    write(&dir, "src/c.rs", &code(10));
    commit(&dir, &mut t, "c2");
    let r = replay_repo(&dir, 2, 1).unwrap();
    assert_eq!(r.deferred_units, 1);
    assert_eq!(r.report.moved, 0);
    assert_eq!(r.report.added, 3);
    assert!(r.invariants_ok);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn files_older_than_a_shallow_history_are_counted() {
    let Some(dir) = fixture("shallow") else {
        return;
    };
    let clone = dir.with_extension("clone");
    let _ = std::fs::remove_dir_all(&clone);
    let url = format!("file://{}", dir.to_string_lossy().replace('\\', "/"));
    let st = Command::new("git")
        .args(["clone", "-q", "--depth", "15", &url])
        .arg(&clone)
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(st.success());
    let r = replay_repo(&clone, 10, 10).unwrap();
    assert_eq!(r.history, 15);
    // The start is commit 20 of the script and the oldest fetched commit is
    // 16, which names a parent that is not there. The 10 files at commit 20
    // all exist at commit 16, so all are older than the history.
    assert_eq!((r.files_start, r.boundary_files), (10, 10));
    let full = replay_repo(&dir, 10, 10).unwrap();
    assert_eq!(full.boundary_files, 0);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&clone);
}
