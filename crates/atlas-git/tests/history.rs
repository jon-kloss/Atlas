//! History walk: line counts, renames, merges, shallow clones, authors.
//! Expected numbers are `git log --numstat` values worked out by hand; git
//! only builds the repositories. Authors are made up.

#[allow(dead_code)]
mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use atlas_core::{AtlasError, RepoPath};
use atlas_git::{CANCELLED, CommitInfo, FileStat, History, HistoryOptions, open, walk_history};
use common::*;

fn rp(s: &str) -> RepoPath {
    RepoPath::from_bytes(s.as_bytes().to_vec()).unwrap()
}

fn init(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    dir.canonicalize().unwrap()
}

/// Commit everything at `secs` as `who` (`name <name@example.com>`).
fn commit_as(dir: &Path, secs: i64, who: &str, msg: &str) {
    git(dir, &["add", "-A"]);
    let date = format!("@{secs} +0000");
    let email = format!("{}@example.com", who.to_lowercase());
    git_env(
        dir,
        &["commit", "-q", "--allow-empty", "-m", msg],
        &[
            ("GIT_AUTHOR_DATE", &date),
            ("GIT_COMMITTER_DATE", &date),
            ("GIT_AUTHOR_NAME", who),
            ("GIT_AUTHOR_EMAIL", &email),
        ],
    );
}

fn lines(n: usize, tag: &str) -> String {
    (0..n).map(|i| format!("{tag} {i}\n")).collect()
}

fn walk_opts(root: &Path, opts: &HistoryOptions) -> History {
    let repo = open(root).unwrap().expect("repo");
    walk_history(&repo, opts, &|_| {}, &AtomicBool::new(false)).unwrap()
}

fn walk(root: &Path) -> History {
    walk_opts(root, &HistoryOptions::default())
}

fn stat(path: &str, added: u32, removed: u32) -> FileStat {
    FileStat {
        path: rp(path),
        at_head: true,
        added,
        removed,
    }
}

fn gone(path: &str, added: u32, removed: u32) -> FileStat {
    FileStat {
        at_head: false,
        ..stat(path, added, removed)
    }
}

/// Files of each commit, newest first.
fn files(h: &History) -> Vec<Vec<FileStat>> {
    h.commits.iter().map(|c| c.files.clone()).collect()
}

#[test]
fn line_counts_match_numstat() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    // Root commit: a.txt 3 lines, b.txt 2 lines without a final newline.
    write(&r, "a.txt", "one\ntwo\nthree\n");
    write(&r, "b.txt", "x\ny");
    commit_as(&r, 1_000, "Ada", "root");
    // Change one line and append two: numstat 3 1. b.txt gains its
    // newline: 1 1.
    write(&r, "a.txt", "one\nTWO\nthree\nfour\nfive\n");
    write(&r, "b.txt", "x\ny\n");
    commit_as(&r, 2_000, "Ada", "edit");
    // Delete b.txt: 0 2.
    std::fs::remove_file(r.join("b.txt")).unwrap();
    commit_as(&r, 3_000, "Ada", "delete");
    // An empty commit lists nothing.
    commit_as(&r, 4_000, "Ada", "empty");

    let h = walk(&r);
    assert!(h.complete);
    assert_eq!(h.merges, 0);
    assert_eq!(h.oldest_time, 1_000);
    assert_eq!(
        h.commits.iter().map(|c| c.time).collect::<Vec<_>>(),
        [4_000, 3_000, 2_000, 1_000]
    );
    assert_eq!(
        files(&h),
        vec![
            vec![],
            vec![gone("b.txt", 0, 2)],
            vec![stat("a.txt", 3, 1), gone("b.txt", 1, 1)],
            vec![stat("a.txt", 3, 0), gone("b.txt", 2, 0)],
        ]
    );
    assert!(h.commits.iter().all(|c| c.lines_counted));
    assert_eq!(h.head, hex_to_bytes(&head_hex(&r)));
}

fn hex_to_bytes(s: &str) -> [u8; 20] {
    let mut out = [0u8; 20];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

#[test]
fn history_before_a_rename_goes_to_the_current_path() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    write(&r, "old/a.rs", &lines(20, "a"));
    commit_as(&r, 1_000, "Ada", "add");
    write(&r, "old/a.rs", &(lines(20, "a") + "x\n"));
    commit_as(&r, 2_000, "Ada", "edit before");
    std::fs::create_dir_all(r.join("new")).unwrap();
    git(&r, &["mv", "old/a.rs", "new/b.rs"]);
    commit_as(&r, 3_000, "Ada", "pure rename");
    write(&r, "new/b.rs", &(lines(20, "a") + "x\ny\n"));
    commit_as(&r, 4_000, "Ada", "edit after");
    // A file re-created at the old path is another file.
    write(&r, "old/a.rs", "fresh\n");
    commit_as(&r, 5_000, "Ada", "reuse old path");

    let h = walk(&r);
    assert_eq!(
        files(&h),
        vec![
            vec![stat("old/a.rs", 1, 0)],
            vec![stat("new/b.rs", 1, 0)],
            vec![stat("new/b.rs", 0, 0)],
            vec![stat("new/b.rs", 1, 0)],
            vec![stat("new/b.rs", 20, 0)],
        ]
    );
}

#[test]
fn rename_with_an_edit_counts_the_edit() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    write(&r, "a.txt", &lines(10, "l"));
    commit_as(&r, 1_000, "Ada", "add");
    git(&r, &["mv", "a.txt", "b.txt"]);
    // Replace one line: still 90% similar, numstat 1 1 on the rename.
    let mut body = lines(10, "l");
    body = body.replace("l 4\n", "changed\n");
    write(&r, "b.txt", &body);
    commit_as(&r, 2_000, "Ada", "rename and edit");
    let h = walk(&r);
    assert_eq!(
        files(&h),
        vec![vec![stat("b.txt", 1, 1)], vec![stat("b.txt", 10, 0)]]
    );
}

#[test]
fn merge_commits_contribute_nothing() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    write(&r, "a.txt", "a\n");
    commit_as(&r, 1_000, "Ada", "root");
    git(&r, &["checkout", "-q", "-b", "side"]);
    write(&r, "b.txt", "b\nb\n");
    commit_as(&r, 2_000, "Bo", "side");
    git(&r, &["checkout", "-q", "main"]);
    write(&r, "a.txt", "a\nmore\n");
    commit_as(&r, 3_000, "Ada", "main");
    git_env(
        &r,
        &["merge", "-q", "--no-ff", "-m", "merge", "side"],
        &[
            ("GIT_AUTHOR_DATE", "@4000 +0000"),
            ("GIT_COMMITTER_DATE", "@4000 +0000"),
        ],
    );
    let h = walk(&r);
    assert_eq!(h.merges, 1);
    assert_eq!(h.commits.len(), 3);
    assert_eq!(
        files(&h),
        vec![
            vec![stat("a.txt", 1, 0)],
            vec![stat("b.txt", 2, 0)],
            vec![stat("a.txt", 1, 0)],
        ]
    );
    assert_eq!(h.oldest_time, 1_000);
}

#[test]
fn binary_and_lfs_pointer_files_count_nothing() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    std::fs::write(r.join("img.bin"), b"PNG\0\x01\x02\nmore\n").unwrap();
    write(
        &r,
        "big.psd",
        "version https://git-lfs.github.com/spec/v1\noid sha256:00\nsize 12\n",
    );
    write(&r, "c.txt", "c\n");
    commit_as(&r, 1_000, "Ada", "add");
    std::fs::write(r.join("img.bin"), b"PNG\0\x09\nmore\nlines\n").unwrap();
    commit_as(&r, 2_000, "Ada", "edit");
    let h = walk(&r);
    assert_eq!(
        files(&h),
        vec![
            vec![stat("img.bin", 0, 0)],
            vec![
                stat("big.psd", 0, 0),
                stat("c.txt", 1, 0),
                stat("img.bin", 0, 0)
            ],
        ]
    );
    assert_eq!(h.blobs_skipped, 0);
}

#[test]
fn size_and_file_count_limits() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    write(&r, "big.txt", &lines(100, "b"));
    write(&r, "small.txt", "s\n");
    commit_as(&r, 1_000, "Ada", "add");
    for i in 0..3 {
        write(&r, &format!("many/{i}.txt"), "m\n");
    }
    commit_as(&r, 2_000, "Ada", "three files");
    let opts = HistoryOptions {
        max_blob_bytes: 100,
        max_files_per_commit: 2,
        ..HistoryOptions::default()
    };
    let h = walk_opts(&r, &opts);
    assert_eq!(h.blobs_skipped, 1);
    assert_eq!(
        h.commits
            .iter()
            .map(|c| (c.lines_counted, c.files.clone()))
            .collect::<Vec<_>>(),
        vec![
            (
                false,
                vec![
                    stat("many/0.txt", 0, 0),
                    stat("many/1.txt", 0, 0),
                    stat("many/2.txt", 0, 0)
                ]
            ),
            (true, vec![stat("big.txt", 0, 0), stat("small.txt", 1, 0)]),
        ]
    );
}

#[test]
fn shallow_clone_is_incomplete_with_the_oldest_time() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let src = init(&t.path().join("src"));
    for (i, secs) in [1_000, 2_000, 3_000].into_iter().enumerate() {
        write(&src, "a.txt", &lines(i + 1, "a"));
        commit_as(&src, secs, "Ada", "c");
    }
    assert!(walk(&src).complete);
    let url = format!("file:///{}", plain(&src).trim_start_matches('/'));
    let dst = t.path().join("shallow");
    git(
        t.path(),
        &["clone", "-q", "--depth", "2", &url, dst.to_str().unwrap()],
    );
    let h = walk(&dst);
    assert!(!h.complete);
    assert_eq!(h.oldest_time, 2_000);
    // The boundary commit counts as a root: everything in it is added.
    assert_eq!(
        files(&h),
        vec![vec![stat("a.txt", 1, 0)], vec![stat("a.txt", 2, 0)]]
    );
}

#[test]
fn mailmap_maps_authors() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    write(&r, "a.txt", "a\n");
    commit_as(&r, 1_000, "Ada", "one");
    write(&r, "a.txt", "a\nb\n");
    commit_as(&r, 2_000, "Ada-Old", "two");
    write(&r, "a.txt", "a\nb\nc\n");
    commit_as(&r, 3_000, "Bo", "three");
    write(
        &r,
        ".mailmap",
        "Ada Person <ada@example.com> <ada-old@example.com>\nAda Person <ada@example.com>\n",
    );
    commit_as(&r, 4_000, "Bo", "mailmap");
    let h = walk(&r);
    assert!(h.mailmap);
    let names: Vec<(&str, &str)> = h
        .authors
        .iter()
        .map(|a| (a.name.as_str(), a.email.as_str()))
        .collect();
    assert_eq!(
        names,
        [("Ada Person", "ada@example.com"), ("Bo", "bo@example.com")]
    );
    let by: Vec<u32> = h.commits.iter().map(|c| c.author).collect();
    assert_eq!(by, [1, 1, 0, 0]);
}

#[test]
fn no_mailmap_keeps_authors_as_written() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    write(&r, "a.txt", "a\n");
    commit_as(&r, 1_000, "Zed", "one");
    write(&r, "a.txt", "b\n");
    commit_as(&r, 2_000, "Ada", "two");
    let h = walk(&r);
    assert!(!h.mailmap);
    assert_eq!(h.authors.len(), 2);
    assert_eq!(h.authors[0].name, "Ada");
    assert_eq!(h.authors[1].email, "zed@example.com");
    assert_eq!(
        h.commits.iter().map(|c| c.author).collect::<Vec<_>>(),
        [0, 1]
    );
}

#[test]
fn opened_subfolder_scopes_paths() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    write(&r, "sub/a.txt", "a\n");
    write(&r, "top.txt", "t\n");
    commit_as(&r, 1_000, "Ada", "add");
    let h = walk(&r.join("sub"));
    assert_eq!(files(&h), vec![vec![stat("a.txt", 1, 0)]]);
}

fn busy_repo(dir: &Path) -> PathBuf {
    let r = init(dir);
    for i in 0..40u32 {
        for f in 0..(i % 5 + 1) {
            let path = format!("d{}/f{}.txt", f % 3, (i + f) % 9);
            write(&r, &path, &lines((i + f) as usize % 7 + 1, &format!("{i}")));
        }
        if i % 7 == 3 {
            let from = format!("d0/f{}.txt", i % 9);
            if r.join(&from).exists() {
                git(&r, &["add", "-A"]);
                std::fs::create_dir_all(r.join("moved")).unwrap();
                git(&r, &["mv", &from, &format!("moved/m{i}.txt")]);
            }
        }
        // Some commits share a time, to exercise the id tie-break.
        commit_as(
            &r,
            1_000 + i64::from(i / 2) * 10,
            ["Ada", "Bo", "Cy"][i as usize % 3],
            "c",
        );
    }
    r
}

#[test]
fn thread_count_does_not_change_the_output() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = busy_repo(&t.path().join("r"));
    let one = walk_opts(
        &r,
        &HistoryOptions {
            threads: 1,
            ..HistoryOptions::default()
        },
    );
    let eight = walk_opts(
        &r,
        &HistoryOptions {
            threads: 8,
            ..HistoryOptions::default()
        },
    );
    assert_eq!(one, eight);
    assert_eq!(one.commits.len(), 40);
    // Sorted newest first, ties by id.
    assert!(one.commits.windows(2).all(|w| {
        let (a, b): (&CommitInfo, &CommitInfo) = (&w[0], &w[1]);
        a.time > b.time || (a.time == b.time && a.id < b.id)
    }));
}

#[test]
fn cancel_stops_with_the_cancelled_error() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = busy_repo(&t.path().join("r"));
    let repo = open(&r).unwrap().unwrap();
    let cancel = AtomicBool::new(true);
    let err = walk_history(&repo, &HistoryOptions::default(), &|_| {}, &cancel).unwrap_err();
    assert!(
        matches!(err, AtlasError::Git(ref m) if m == CANCELLED),
        "{err}"
    );
    // Cancelling from the progress callback.
    let cancel = AtomicBool::new(false);
    let err = walk_history(
        &repo,
        &HistoryOptions::default(),
        &|_| cancel.store(true, Ordering::Relaxed),
        &cancel,
    );
    // 40 commits fit in one chunk, so the walk may already be done.
    if let Err(e) = err {
        assert!(matches!(e, AtlasError::Git(ref m) if m == CANCELLED), "{e}");
    }
}

#[test]
fn empty_repository_is_an_error() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    let repo = open(&r).unwrap().unwrap();
    assert!(
        walk_history(
            &repo,
            &HistoryOptions::default(),
            &|_| {},
            &AtomicBool::new(false)
        )
        .is_err()
    );
}

// macOS file systems refuse names that are not UTF-8.
#[cfg(target_os = "linux")]
#[test]
fn non_utf8_paths_survive() {
    need_git!();
    use std::os::unix::ffi::OsStrExt;
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
    std::fs::write(r.join(name), "x\n").unwrap();
    commit_as(&r, 1_000, "Ada", "add");
    let h = walk(&r);
    assert_eq!(h.commits[0].files[0].path.as_bytes(), b"caf\xe9.txt");
}

#[test]
fn submodule_history_is_prefixed() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let sub = init(&t.path().join("lib"));
    write(&sub, "x.rs", "x\ny\n");
    commit_as(&sub, 1_000, "Ada", "lib");
    let r = init(&t.path().join("r"));
    write(&r, "a.txt", "a\n");
    commit_as(&r, 2_000, "Bo", "root");
    let url = format!("file:///{}", plain(&sub).trim_start_matches('/'));
    git(&r, &["submodule", "add", "-q", &url, "vendor/lib"]);
    commit_as(&r, 3_000, "Bo", "add submodule");
    let h = walk(&r);
    assert!(h.complete);
    assert_eq!(
        files(&h),
        vec![
            vec![stat(".gitmodules", 3, 0)],
            vec![stat("a.txt", 1, 0)],
            vec![stat("vendor/lib/x.rs", 2, 0)],
        ]
    );
}

#[cfg(unix)]
#[test]
fn no_configured_program_runs() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    write(&r, ".gitattributes", "* filter=x diff=x\n");
    write(&r, "a.txt", &lines(10, "a"));
    commit_as(&r, 1_000, "Ada", "add");
    git(&r, &["mv", "a.txt", "b.txt"]);
    write(&r, "b.txt", &(lines(10, "a") + "x\n"));
    commit_as(&r, 2_000, "Ada", "rename with an edit");
    let marker = make_hostile(&r, t.path());
    let h = walk(&r);
    assert_eq!(h.commits[0].files, vec![stat("b.txt", 1, 0)]);
    let repo = open(&r).unwrap().unwrap();
    let b = atlas_git::blame_file(&repo, &rp("b.txt"), &h.authors).unwrap();
    assert_eq!(b, vec![(0, 11)]);
    assert!(!marker.exists(), "a configured program ran");
}

#[test]
fn file_limit_counts_only_files_under_the_opened_folder() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let r = init(&t.path().join("r"));
    write(&r, "app/a.txt", "a\n");
    for i in 0..5 {
        write(&r, &format!("vendor/{i}.txt"), "v\n");
    }
    commit_as(&r, 1_000, "Ada", "add");
    let repo = open(&r.join("app")).unwrap().unwrap();
    let opts = HistoryOptions {
        max_files_per_commit: 2,
        ..HistoryOptions::default()
    };
    let h = walk_history(&repo, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert!(h.commits[0].lines_counted);
    assert_eq!(h.commits[0].files, vec![stat("a.txt", 1, 0)]);
}
