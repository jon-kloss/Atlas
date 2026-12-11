//! Fetch and state detection against a tiny local repository.

use atlas_testrepos::manifest::Repo;
use atlas_testrepos::repo::{
    Depth, Outcome, State, counts, fetch, fetch_at, present, state, state_at,
};
use std::path::Path;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn file_url(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

/// A source repository with two commits; returns (url, first commit, second commit).
fn source(root: &Path) -> (String, String, String) {
    let src = root.join("src");
    std::fs::create_dir_all(&src).unwrap();
    git(&src, &["init", "--quiet"]);
    std::fs::write(src.join("a.txt"), "one").unwrap();
    git(&src, &["add", "."]);
    git(&src, &["commit", "--quiet", "-m", "one"]);
    let first = git(&src, &["rev-parse", "HEAD"]);
    std::fs::write(src.join("b.txt"), "two").unwrap();
    git(&src, &["add", "."]);
    git(&src, &["commit", "--quiet", "-m", "two"]);
    let second = git(&src, &["rev-parse", "HEAD"]);
    (file_url(&src), first, second)
}

fn repo(url: &str, commit: &str) -> Repo {
    Repo {
        name: "tiny".into(),
        url: url.into(),
        tag: "t".into(),
        commit: commit.into(),
        covers: "test".into(),
        m0: false,
        large: None,
        history: None,
    }
}

#[test]
fn fetch_is_idempotent_and_refetches_other_commits() {
    let tmp = tempfile::tempdir().unwrap();
    let (url, first, second) = source(tmp.path());
    let dest = tmp.path().join("out").join("tiny");

    let r1 = repo(&url, &first);
    assert_eq!(state(&r1, &dest).unwrap(), State::Missing);
    assert_eq!(fetch(&r1, &dest).unwrap(), Outcome::Fetched);
    assert_eq!(git(&dest, &["rev-parse", "HEAD"]), first);
    assert!(!dest.join("b.txt").exists());
    assert_eq!(state(&r1, &dest).unwrap(), State::Ok);
    // Shallow: one commit only.
    assert_eq!(git(&dest, &["rev-list", "--count", "HEAD"]), "1");

    // Second run does no network work: prove it by pointing the remote at nothing.
    let mut offline = r1.clone();
    offline.url = file_url(&tmp.path().join("does-not-exist"));
    assert_eq!(fetch(&offline, &dest).unwrap(), Outcome::UpToDate);

    // The manifest now pins another commit: state is wrong, fetch moves to it.
    let r2 = repo(&url, &second);
    assert_eq!(
        state(&r2, &dest).unwrap(),
        State::WrongCommit {
            actual: first.clone()
        }
    );
    assert_eq!(fetch(&r2, &dest).unwrap(), Outcome::Fetched);
    assert_eq!(git(&dest, &["rev-parse", "HEAD"]), second);
    assert_eq!(counts(&dest).unwrap().files, 2);
    assert_eq!(counts(&dest).unwrap().case_colliding_paths, 0);
}

#[test]
fn modified_checkout_is_detected_and_repaired() {
    let tmp = tempfile::tempdir().unwrap();
    let (url, first, _) = source(tmp.path());
    let dest = tmp.path().join("tiny");
    let r = repo(&url, &first);
    fetch(&r, &dest).unwrap();
    std::fs::write(dest.join("a.txt"), "edited").unwrap();
    assert_eq!(state(&r, &dest).unwrap(), State::Dirty);
    assert_eq!(fetch(&r, &dest).unwrap(), Outcome::Fetched);
    assert_eq!(std::fs::read_to_string(dest.join("a.txt")).unwrap(), "one");
}

#[test]
fn unknown_commit_fails_and_names_the_expected_id() {
    let tmp = tempfile::tempdir().unwrap();
    let (url, _, _) = source(tmp.path());
    let bogus = "0123456789abcdef0123456789abcdef01234567";
    let err = fetch(&repo(&url, bogus), &tmp.path().join("tiny")).unwrap_err();
    assert!(format!("{err:#}").contains(bogus), "{err:#}");
}

#[test]
fn refuses_a_non_empty_folder_that_is_not_a_checkout() {
    let tmp = tempfile::tempdir().unwrap();
    let (url, first, _) = source(tmp.path());
    let dest = tmp.path().join("occupied");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("precious.txt"), "keep").unwrap();
    assert_eq!(state(&repo(&url, &first), &dest).unwrap(), State::NotARepo);
    assert!(fetch(&repo(&url, &first), &dest).is_err());
    assert!(dest.join("precious.txt").exists());
}

/// A source repository with `n` commits on one branch; returns (url, tip commit).
fn long_source(root: &Path, n: usize) -> (String, String) {
    let src = root.join("long");
    std::fs::create_dir_all(&src).unwrap();
    git(&src, &["init", "--quiet"]);
    for i in 0..n {
        std::fs::write(src.join("f.txt"), format!("{i}")).unwrap();
        git(&src, &["add", "."]);
        git(&src, &["commit", "--quiet", "-m", &format!("c{i}")]);
    }
    (file_url(&src), git(&src, &["rev-parse", "HEAD"]))
}

#[test]
fn depth_is_honoured_and_deepened_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let (url, tip) = long_source(tmp.path(), 12);
    let dest = tmp.path().join("out").join("long");
    let r = repo(&url, &tip);

    assert_eq!(
        fetch_at(&r, &dest, Depth::Commits(3)).unwrap(),
        Outcome::Fetched
    );
    assert_eq!(git(&dest, &["rev-parse", "HEAD"]), tip);
    assert_eq!(present(&dest).unwrap().commits, 3);
    assert!(present(&dest).unwrap().shallow);
    assert_eq!(state_at(&r, &dest, Depth::Commits(3)).unwrap(), State::Ok);
    // Shallower requests are satisfied by a deeper checkout.
    assert_eq!(state_at(&r, &dest, Depth::Commits(1)).unwrap(), State::Ok);
    assert_eq!(state(&r, &dest).unwrap(), State::Ok);
    assert_eq!(
        state_at(&r, &dest, Depth::Commits(8)).unwrap(),
        State::TooShallow { have: 3 }
    );
    assert_eq!(
        state_at(&r, &dest, Depth::Full).unwrap(),
        State::TooShallow { have: 3 }
    );

    // Same depth again: up to date, no network (remote pointed at nothing).
    let mut offline = r.clone();
    offline.url = file_url(&tmp.path().join("gone"));
    assert_eq!(
        fetch_at(&offline, &dest, Depth::Commits(3)).unwrap(),
        Outcome::UpToDate
    );

    // Deepen in place: the same .git, a marker file survives (no re-clone).
    std::fs::write(dest.join(".git").join("marker"), "x").unwrap();
    assert_eq!(
        fetch_at(&r, &dest, Depth::Commits(8)).unwrap(),
        Outcome::Fetched
    );
    assert!(dest.join(".git").join("marker").exists());
    assert_eq!(present(&dest).unwrap().commits, 8);
    assert_eq!(state_at(&r, &dest, Depth::Commits(8)).unwrap(), State::Ok);

    // Full history.
    assert_eq!(fetch_at(&r, &dest, Depth::Full).unwrap(), Outcome::Fetched);
    let p = present(&dest).unwrap();
    assert_eq!((p.commits, p.shallow), (12, false));
    assert_eq!(state_at(&r, &dest, Depth::Full).unwrap(), State::Ok);
    assert_eq!(
        fetch_at(&offline, &dest, Depth::Full).unwrap(),
        Outcome::UpToDate
    );
}

#[test]
fn full_on_a_fresh_folder_and_depth_beyond_history() {
    let tmp = tempfile::tempdir().unwrap();
    let (url, tip) = long_source(tmp.path(), 5);
    let r = repo(&url, &tip);

    let full = tmp.path().join("full");
    fetch_at(&r, &full, Depth::Full).unwrap();
    let p = present(&full).unwrap();
    assert_eq!((p.commits, p.shallow), (5, false));

    // Asking for more commits than exist leaves everything and counts as satisfied.
    let deep = tmp.path().join("deep");
    fetch_at(&r, &deep, Depth::Commits(2500)).unwrap();
    assert_eq!(present(&deep).unwrap().commits, 5);
    assert_eq!(
        state_at(&r, &deep, Depth::Commits(2500)).unwrap(),
        State::Ok
    );
}

#[test]
fn depth_parses_from_text() {
    assert_eq!("full".parse::<Depth>().unwrap(), Depth::Full);
    assert_eq!("600".parse::<Depth>().unwrap(), Depth::Commits(600));
    assert!("0".parse::<Depth>().is_err());
    assert!("-1".parse::<Depth>().is_err());
    assert!("lots".parse::<Depth>().is_err());
}

#[test]
fn depth_request_does_not_truncate_a_full_checkout() {
    let tmp = tempfile::tempdir().unwrap();
    let (url, tip) = long_source(tmp.path(), 6);
    let dest = tmp.path().join("full");
    let r = repo(&url, &tip);
    fetch_at(&r, &dest, Depth::Full).unwrap();
    std::fs::write(dest.join("f.txt"), "edited").unwrap();
    assert_eq!(
        fetch_at(&r, &dest, Depth::Commits(2)).unwrap(),
        Outcome::Fetched
    );
    let p = present(&dest).unwrap();
    assert_eq!((p.commits, p.shallow), (6, false));
}
