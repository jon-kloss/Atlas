//! Blame: lines per author across a rename, the parallel driver, limits,
//! cancellation and determinism. Authors are made up.

#[allow(dead_code)]
mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use atlas_core::{AtlasError, RepoPath};
use atlas_git::{
    Author, BlameOptions, CANCELLED, HistoryOptions, UNKNOWN_AUTHOR, blame_file, blame_files, open,
    walk_history,
};
use common::*;

fn rp(s: &str) -> RepoPath {
    RepoPath::from_bytes(s.as_bytes().to_vec()).unwrap()
}

fn init(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    dir.canonicalize().unwrap()
}

fn commit_as(dir: &Path, secs: i64, who: &str) {
    git(dir, &["add", "-A"]);
    let date = format!("@{secs} +0000");
    let email = format!("{}@example.com", who.to_lowercase());
    git_env(
        dir,
        &["commit", "-q", "-m", "c"],
        &[
            ("GIT_AUTHOR_DATE", &date),
            ("GIT_COMMITTER_DATE", &date),
            ("GIT_AUTHOR_NAME", who),
            ("GIT_AUTHOR_EMAIL", &email),
        ],
    );
}

fn lines(range: std::ops::Range<usize>, tag: &str) -> String {
    range.map(|i| format!("{tag} line {i}\n")).collect()
}

fn authors(root: &Path) -> Vec<Author> {
    let repo = open(root).unwrap().unwrap();
    walk_history(
        &repo,
        &HistoryOptions::default(),
        &|_| {},
        &AtomicBool::new(false),
    )
    .unwrap()
    .authors
}

fn index_of(authors: &[Author], name: &str) -> u32 {
    authors.iter().position(|a| a.name == name).unwrap() as u32
}

/// Ada writes 10 lines in `old.rs`; Bo renames it to `new.rs` and appends
/// 5; Cy rewrites lines 2 and 3 and appends 1. Also `other.rs` by Cy.
fn three_authors(dir: &Path) -> PathBuf {
    let r = init(dir);
    write(&r, "old.rs", &lines(0..10, "ada"));
    commit_as(&r, 1_000, "Ada");
    git(&r, &["mv", "old.rs", "new.rs"]);
    write(&r, "new.rs", &(lines(0..10, "ada") + &lines(0..5, "bo")));
    commit_as(&r, 2_000, "Bo");
    let mut body = lines(0..10, "ada") + &lines(0..5, "bo") + "cy end\n";
    body = body.replace("ada line 2\nada line 3\n", "cy 2\ncy 3\n");
    write(&r, "new.rs", &body);
    write(&r, "other.rs", "one\ntwo\n");
    commit_as(&r, 3_000, "Cy");
    r
}

#[test]
fn lines_per_author_across_a_rename() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = three_authors(&t.path().join("r"));
    let a = authors(&r);
    let repo = open(&r).unwrap().unwrap();
    let got = blame_file(&repo, &rp("new.rs"), &a).unwrap();
    let mut want = vec![
        (index_of(&a, "Ada"), 8),
        (index_of(&a, "Bo"), 5),
        (index_of(&a, "Cy"), 3),
    ];
    want.sort();
    assert_eq!(got, want);
    assert_eq!(got.iter().map(|x| x.1).sum::<u32>(), 16);
}

#[test]
fn unknown_authors_and_missing_files() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = three_authors(&t.path().join("r"));
    let repo = open(&r).unwrap().unwrap();
    assert_eq!(
        blame_file(&repo, &rp("other.rs"), &[]).unwrap(),
        vec![(UNKNOWN_AUTHOR, 2)]
    );
    assert!(blame_file(&repo, &rp("nope.rs"), &[]).is_err());
}

#[test]
fn driver_sorts_skips_and_matches_single_blames() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = three_authors(&t.path().join("r"));
    std::fs::write(r.join("bin.dat"), b"a\0b\n").unwrap();
    write(&r, "big.txt", &lines(0..200, "big"));
    write(&r, "empty.txt", "");
    commit_as(&r, 4_000, "Ada");
    let a = authors(&r);
    let repo = open(&r).unwrap().unwrap();
    let paths = [
        rp("other.rs"),
        rp("big.txt"),
        rp("new.rs"),
        rp("bin.dat"),
        rp("missing.rs"),
        rp("empty.txt"),
    ];
    let opts = BlameOptions {
        threads: 3,
        max_blob_bytes: 1_000,
        ..BlameOptions::default()
    };
    let res = blame_files(&repo, &paths, &a, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
    let names: Vec<String> = res
        .files
        .iter()
        .map(|f| f.path.display().to_string())
        .collect();
    assert_eq!(names, ["empty.txt", "new.rs", "other.rs"]);
    assert_eq!(res.skipped, [rp("big.txt"), rp("bin.dat")]);
    assert_eq!(res.failed, [rp("missing.rs")]);
    assert!(res.timed_out.is_empty());
    for f in &res.files {
        assert_eq!(f.by_author, blame_file(&repo, &f.path, &a).unwrap());
        assert_eq!(f.lines, f.by_author.iter().map(|x| x.1).sum::<u32>());
    }
    let one = blame_files(
        &repo,
        &paths,
        &a,
        &BlameOptions {
            threads: 1,
            ..opts.clone()
        },
        &|_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    let eight = blame_files(
        &repo,
        &paths,
        &a,
        &BlameOptions { threads: 8, ..opts },
        &|_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(one, eight);
    assert_eq!(one, res);
}

#[test]
fn time_limit_and_cancel() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = three_authors(&t.path().join("r"));
    let repo = open(&r).unwrap().unwrap();
    let paths = [rp("new.rs"), rp("other.rs")];
    let opts = BlameOptions {
        time_limit: Duration::ZERO,
        ..BlameOptions::default()
    };
    let res = blame_files(&repo, &paths, &[], &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(res.timed_out, paths);
    let err = blame_files(
        &repo,
        &paths,
        &[],
        &BlameOptions::default(),
        &|_| {},
        &AtomicBool::new(true),
    )
    .unwrap_err();
    assert!(
        matches!(err, AtlasError::Git(ref m) if m == CANCELLED),
        "{err}"
    );
}

#[test]
fn mailmap_applies_to_blame() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    write(&r, "a.txt", "one\n");
    commit_as(&r, 1_000, "Ada-Old");
    write(&r, "a.txt", "one\ntwo\n");
    write(
        &r,
        ".mailmap",
        "Ada Person <ada@example.com> <ada-old@example.com>\n",
    );
    commit_as(&r, 2_000, "Bo");
    let a = authors(&r);
    assert_eq!(a.len(), 2);
    let repo = open(&r).unwrap().unwrap();
    assert_eq!(
        blame_file(&repo, &rp("a.txt"), &a).unwrap(),
        vec![(index_of(&a, "Ada Person"), 1), (index_of(&a, "Bo"), 1)]
    );
}

#[test]
fn shallow_clone_credits_the_boundary_commit() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let src = init(&t.path().join("src"));
    write(&src, "a.txt", "one\n");
    commit_as(&src, 1_000, "Ada");
    write(&src, "a.txt", "one\ntwo\n");
    commit_as(&src, 2_000, "Bo");
    write(&src, "a.txt", "one\ntwo\nthree\n");
    commit_as(&src, 3_000, "Cy");
    let url = format!("file:///{}", plain(&src).trim_start_matches('/'));
    let dst = t.path().join("shallow");
    git(
        t.path(),
        &["clone", "-q", "--depth", "2", &url, dst.to_str().unwrap()],
    );
    let a = authors(&dst);
    let repo = open(&dst).unwrap().unwrap();
    assert_eq!(
        blame_file(&repo, &rp("a.txt"), &a).unwrap(),
        vec![(index_of(&a, "Bo"), 2), (index_of(&a, "Cy"), 1)]
    );
}
