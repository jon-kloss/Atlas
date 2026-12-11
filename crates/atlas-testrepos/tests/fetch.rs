//! Fetch and state detection against a tiny local repository.

use atlas_testrepos::manifest::Repo;
use atlas_testrepos::repo::{Outcome, State, counts, fetch, state};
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
