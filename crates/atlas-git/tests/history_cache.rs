//! The history walk's diff cache (story #613): a walk that reuses the diffs
//! of an earlier one gives the same history. Authors are made up, under
//! example.invalid.

#[allow(dead_code)]
mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use atlas_git::{CachedWalk, DiffCache, HistoryOptions, open, walk_history, walk_history_cached};
use common::*;

const T0: i64 = 1_700_000_000;

fn commit_as(dir: &Path, n: i64, who: &str, msg: &str) {
    git(dir, &["add", "-A"]);
    let date = format!("@{} +0000", T0 + n * 3600);
    let email = format!("{}@example.invalid", who.to_lowercase());
    git_env(
        dir,
        &["commit", "-q", "--allow-empty", "-m", msg],
        &[
            ("GIT_AUTHOR_DATE", &date),
            ("GIT_COMMITTER_DATE", &date),
            ("GIT_AUTHOR_NAME", who),
            ("GIT_AUTHOR_EMAIL", &email),
            ("GIT_COMMITTER_NAME", who),
            ("GIT_COMMITTER_EMAIL", &email),
        ],
    );
}

/// Edits, a rename, a delete and a merge.
fn build(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    let root = dir.canonicalize().unwrap();
    write(&root, "a.rs", "fn a() {}\n");
    write(&root, "old.rs", "fn old() {}\nfn more() {}\nfn most() {}\n");
    write(&root, "gone.rs", "fn gone() {}\n");
    commit_as(&root, 0, "Ann", "start");
    write(&root, "a.rs", "fn a() { 1 }\n");
    git(&root, &["mv", "old.rs", "new.rs"]);
    commit_as(&root, 1, "Bo", "rename");
    git(&root, &["checkout", "-q", "-b", "side"]);
    write(&root, "s.rs", "fn s() {}\n");
    commit_as(&root, 2, "Cy", "side");
    git(&root, &["checkout", "-q", "main"]);
    std::fs::remove_file(root.join("gone.rs")).unwrap();
    commit_as(&root, 3, "Ann", "delete");
    let date = format!("@{} +0000", T0 + 4 * 3600);
    git_env(
        &root,
        &["merge", "-q", "--no-ff", "-m", "merge", "side"],
        &[("GIT_AUTHOR_DATE", &date), ("GIT_COMMITTER_DATE", &date)],
    );
    root
}

fn cached(root: &Path, opts: &HistoryOptions, cache: &DiffCache) -> CachedWalk {
    let repo = open(root).unwrap().expect("repo");
    walk_history_cached(&repo, opts, cache, &|_| {}, &AtomicBool::new(false)).unwrap()
}

fn cache_of(w: &CachedWalk) -> DiffCache {
    w.new_diffs.iter().cloned().collect()
}

#[test]
fn a_walk_from_the_cache_equals_a_fresh_walk() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = build(&tmp.path().join("r"));
    let opts = HistoryOptions::default();
    let first = cached(&root, &opts, &DiffCache::new());
    let repo = open(&root).unwrap().unwrap();
    let plain = walk_history(&repo, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(first.history, plain);
    assert_eq!(first.reused, 0);
    // Every non-merge commit has a diff to keep, sorted by id.
    let ids: Vec<[u8; 20]> = first.new_diffs.iter().map(|(id, _)| *id).collect();
    let mut want: Vec<[u8; 20]> = plain.commits.iter().map(|c| c.id).collect();
    want.sort();
    assert_eq!(ids, want);

    let again = cached(&root, &opts, &cache_of(&first));
    assert_eq!(again.history, plain);
    assert_eq!(again.reused, plain.commits.len() as u64);
    assert!(again.new_diffs.is_empty());
}

#[test]
fn only_new_commits_are_diffed() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = build(&tmp.path().join("r"));
    let opts = HistoryOptions::default();
    let first = cached(&root, &opts, &DiffCache::new());
    // A rename of a file with history, and a new author.
    git(&root, &["mv", "new.rs", "newer.rs"]);
    write(&root, "a.rs", "fn a() { 2 }\n");
    commit_as(&root, 5, "Dee", "rename again");
    let second = cached(&root, &opts, &cache_of(&first));
    assert_eq!(second.reused, first.history.commits.len() as u64);
    assert_eq!(second.new_diffs.len(), 1);
    let fresh = cached(&root, &opts, &DiffCache::new());
    assert_eq!(second.history, fresh.history);
}

#[test]
fn entries_made_under_other_limits_or_damaged_are_not_used() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = build(&tmp.path().join("r"));
    let opts = HistoryOptions::default();
    let first = cached(&root, &opts, &DiffCache::new());
    let n = first.history.commits.len() as u64;

    let other = HistoryOptions {
        max_files_per_commit: 1,
        ..HistoryOptions::default()
    };
    let w = cached(&root, &other, &cache_of(&first));
    assert_eq!(w.reused, 0);
    assert_eq!(w.history, cached(&root, &other, &DiffCache::new()).history);

    let damaged: DiffCache = first
        .new_diffs
        .iter()
        .map(|(id, e)| (*id, e[..e.len() - 1].to_vec()))
        .collect();
    let w = cached(&root, &opts, &damaged);
    assert_eq!(w.reused, 0);
    assert_eq!(w.history, first.history);
    assert_eq!(w.new_diffs.len() as u64, n);
}
