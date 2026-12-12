mod common;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use atlas_core::{AtlasError, RepoPath};
use atlas_git::{
    CANCELLED, FirstCommits, MAX_THREADS, NO_COMMIT_TIME, clamp_threads, first_commit_times,
    first_commit_times_threads, open,
};
use common::*;

fn rp(s: &str) -> RepoPath {
    RepoPath::from_bytes(s.as_bytes().to_vec()).unwrap()
}

fn run(root: &Path) -> FirstCommits {
    let repo = open(root).unwrap().expect("repo");
    first_commit_times(&repo, &|_| {}, &AtomicBool::new(false)).unwrap()
}

fn time_of(fc: &FirstCommits, path: &str) -> i64 {
    fc.times
        .iter()
        .find(|(p, _)| *p == rp(path))
        .unwrap_or_else(|| panic!("{path} missing from {:?}", fc.times))
        .1
}

fn init(dir: &Path) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    dir.canonicalize().unwrap()
}

fn commit_all(dir: &Path, secs: i64, msg: &str) {
    git(dir, &["add", "-A"]);
    git_at(dir, secs, &["commit", "-q", "--allow-empty", "-m", msg]);
}

/// Text long enough for rename detection to recognise small edits.
fn body(tag: &str) -> String {
    (0..40).map(|i| format!("{tag} line {i}\n")).collect()
}

#[test]
fn added_edited_renamed_moved_keeps_first_time() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "a.txt", &body("a"));
    commit_all(&root, 1_000, "add a");
    write(&root, "c.txt", &body("c"));
    commit_all(&root, 1_500, "add c");
    write(&root, "a.txt", &(body("a") + "edited\n"));
    commit_all(&root, 2_000, "edit a");
    git(&root, &["mv", "a.txt", "b.txt"]);
    commit_all(&root, 3_000, "rename a to b");
    std::fs::create_dir_all(root.join("dir")).unwrap();
    git(&root, &["mv", "b.txt", "dir/b.txt"]);
    write(&root, "dir/b.txt", &(body("a") + "edited\nagain\n"));
    commit_all(&root, 4_000, "move b into dir and edit");

    let fc = run(&root);
    assert_eq!(
        fc.times,
        vec![(rp("c.txt"), 1_500), (rp("dir/b.txt"), 1_000)]
    );
    assert_eq!(fc.commits_walked, 5);
    assert!(fc.complete);
    assert_eq!(hex(fc.head), head_hex(&root));
}

#[test]
fn deleted_and_re_added_takes_the_earlier_time() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "keep.txt", "k\n");
    write(&root, "x.txt", "first\n");
    commit_all(&root, 1_000, "add x");
    std::fs::remove_file(root.join("x.txt")).unwrap();
    commit_all(&root, 2_000, "delete x");
    write(&root, "x.txt", "second, different\n");
    commit_all(&root, 3_000, "re-add x");
    let fc = run(&root);
    assert_eq!(time_of(&fc, "x.txt"), 1_000);
    assert_eq!(time_of(&fc, "keep.txt"), 1_000);
}

#[test]
fn file_from_a_merged_side_branch_takes_the_side_commit_time() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "main.txt", "m\n");
    commit_all(&root, 1_000, "init");
    git(&root, &["checkout", "-q", "-b", "side"]);
    write(&root, "side.txt", "s\n");
    commit_all(&root, 2_000, "side adds");
    git(&root, &["checkout", "-q", "main"]);
    write(&root, "later.txt", "l\n");
    commit_all(&root, 3_000, "main moves on");
    git_at(
        &root,
        4_000,
        &["merge", "-q", "--no-ff", "-m", "merge", "side"],
    );
    let fc = run(&root);
    assert_eq!(time_of(&fc, "main.txt"), 1_000);
    assert_eq!(time_of(&fc, "side.txt"), 2_000);
    assert_eq!(time_of(&fc, "later.txt"), 3_000);
    assert_eq!(fc.commits_walked, 4);
}

/// A history long enough to span several chunks, with renames, deletions,
/// branches and merges.
fn busy_history(root: &Path) {
    let mut secs = 10_000;
    for i in 0..300 {
        secs += 7;
        let f = format!("d{}/f{i}.txt", i % 5);
        write(root, &f, &body(&format!("f{i}")));
        if i % 11 == 3 {
            let old = format!("d{}/f{}.txt", (i - 3) % 5, i - 3);
            if root.join(&old).exists() {
                std::fs::create_dir_all(root.join("moved")).unwrap();
                git(root, &["mv", &old, &format!("moved/f{}.txt", i - 3)]);
            }
        }
        if i % 17 == 5 {
            let gone = format!("d{}/f{}.txt", (i - 5) % 5, i - 5);
            let _ = std::fs::remove_file(root.join(gone));
        }
        if i % 50 == 25 {
            git(root, &["checkout", "-q", "-b", &format!("b{i}")]);
            write(root, &format!("branch/b{i}.txt"), "b\n");
            commit_all(root, secs, "branch");
            git(root, &["checkout", "-q", "main"]);
            secs += 1;
            commit_all(root, secs, "main");
            secs += 1;
            git_at(
                root,
                secs,
                &["merge", "-q", "--no-ff", "-m", "m", &format!("b{i}")],
            );
            // Same author time on two commits: ties must not matter.
            continue;
        }
        commit_all(root, secs - (i % 3), "c");
    }
}

#[test]
fn identical_for_any_thread_count_and_with_or_without_commit_graph() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    busy_history(&root);
    let no = AtomicBool::new(false);
    let at = |threads| {
        let repo = open(&root).unwrap().unwrap();
        first_commit_times_threads(&repo, threads, &|_| {}, &no).unwrap()
    };
    assert!(!root.join(".git/objects/info/commit-graph").exists());
    let base = at(1);
    assert!(base.commits_walked > 300);
    assert!(base.times.iter().all(|(_, t)| *t != NO_COMMIT_TIME));
    // f0 was added at 10_007 and moved at i = 3.
    assert_eq!(time_of(&base, "moved/f0.txt"), 10_007);
    for threads in [2, 8] {
        assert_eq!(at(threads), base, "{threads} threads");
    }
    git(&root, &["commit-graph", "write", "--reachable"]);
    assert!(root.join(".git/objects/info/commit-graph").exists());
    for threads in [1, 2, 8] {
        assert_eq!(at(threads), base, "{threads} threads with a commit-graph");
    }
}

#[test]
fn thread_count_is_clamped_and_a_huge_count_does_not_panic() {
    need_git!();
    assert_eq!(clamp_threads(0), 1);
    assert_eq!(clamp_threads(1), 1);
    assert_eq!(clamp_threads(MAX_THREADS), MAX_THREADS);
    assert_eq!(clamp_threads(MAX_THREADS + 1), MAX_THREADS);
    assert_eq!(clamp_threads(usize::MAX), MAX_THREADS);
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    std::fs::write(root.join("a.txt"), "a").unwrap();
    commit_all(&root, 1_000, "a");
    let repo = open(&root).unwrap().unwrap();
    let no = AtomicBool::new(false);
    for threads in [0, 100_000, usize::MAX] {
        let fc = first_commit_times_threads(&repo, threads, &|_| {}, &no).unwrap();
        assert_eq!(time_of(&fc, "a.txt"), 1_000, "{threads} threads");
    }
}

#[test]
fn shallow_clone_gives_boundary_time_and_is_incomplete() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let src = init(&t.path().join("src"));
    for (i, secs) in [1_000, 2_000, 3_000].into_iter().enumerate() {
        write(&src, &format!("f{i}.txt"), &format!("{i}\n"));
        commit_all(&src, secs, "c");
    }
    let url = format!("file:///{}", plain(&src).trim_start_matches('/'));
    let full = run(&src);
    assert!(full.complete);
    assert_eq!(
        full.times.iter().map(|x| x.1).collect::<Vec<_>>(),
        [1_000, 2_000, 3_000]
    );

    for (depth, want) in [(1, [3_000, 3_000, 3_000]), (2, [2_000, 2_000, 3_000])] {
        let dst = t.path().join(format!("d{depth}"));
        git(
            t.path(),
            &[
                "clone",
                "-q",
                "--depth",
                &depth.to_string(),
                &url,
                dst.to_str().unwrap(),
            ],
        );
        let fc = run(&dst);
        assert!(!fc.complete, "depth {depth}");
        assert_eq!(fc.commits_walked, depth as u64);
        assert_eq!(fc.times.iter().map(|x| x.1).collect::<Vec<_>>(), want);
    }
}

#[test]
fn no_git_is_none() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("plain");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    assert!(open(&root).unwrap().is_none());
}

#[test]
fn repository_without_a_commit_is_an_error() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    let repo = open(&root).unwrap().unwrap();
    assert!(first_commit_times(&repo, &|_| {}, &AtomicBool::new(false)).is_err());
}

#[test]
fn subfolder_and_submodule() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let sub = init(&t.path().join("sub"));
    write(&sub, "s/one.txt", "1\n");
    commit_all(&sub, 500, "sub first");
    write(&sub, "two.txt", "2\n");
    commit_all(&sub, 600, "sub second");

    let root = init(&t.path().join("r"));
    write(&root, "libs/top.txt", "t\n");
    write(&root, "other.txt", "o\n");
    commit_all(&root, 1_000, "init");
    git(
        &root,
        &["submodule", "add", "-q", plain(&sub).as_str(), "libs/sub"],
    );
    commit_all(&root, 2_000, "add submodule");

    let fc = run(&root);
    assert_eq!(
        fc.times,
        vec![
            (rp(".gitmodules"), 2_000),
            (rp("libs/sub/s/one.txt"), 500),
            (rp("libs/sub/two.txt"), 600),
            (rp("libs/top.txt"), 1_000),
            (rp("other.txt"), 1_000),
        ]
    );
    assert_eq!(fc.commits_walked, 4);
    assert!(fc.complete);

    // Opened at a subfolder: only its files, relative to it.
    let fc = run(&root.join("libs"));
    assert_eq!(
        fc.times,
        vec![
            (rp("sub/s/one.txt"), 500),
            (rp("sub/two.txt"), 600),
            (rp("top.txt"), 1_000),
        ]
    );
}

#[test]
fn progress_counts_and_cancel_stops() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = repo_with_commits(&t.path().join("r"), 3);
    let repo = open(&root).unwrap().unwrap();
    let last = AtomicU64::new(0);
    let fc = first_commit_times(
        &repo,
        &|n| last.store(n, Ordering::Relaxed),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(fc.commits_walked, 3);
    assert_eq!(last.load(Ordering::Relaxed), 3);

    match first_commit_times(&repo, &|_| {}, &AtomicBool::new(true)) {
        Err(AtlasError::Git(m)) => assert_eq!(m, CANCELLED),
        other => panic!("expected cancellation, got {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn hostile_config_runs_nothing() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    // History first, with the attributes committed, then the hostile
    // configuration (real git would run the filters while committing).
    write(&root, ".gitattributes", "* filter=x diff=x\n");
    write(&root, "a.txt", &body("a"));
    commit_all(&root, 1_000, "add");
    git(&root, &["mv", "a.txt", "b.txt"]);
    write(&root, "b.txt", &(body("a") + "x\n"));
    commit_all(&root, 2_000, "rename with an edit: blobs are compared");
    let marker = make_hostile(&root, t.path());
    assert!(!marker.exists(), "set-up itself must not run the script");

    let fc = run(&root);
    assert_eq!(time_of(&fc, "b.txt"), 1_000);
    assert!(!marker.exists(), "a configured program ran");

    // Control: real git does run the script.
    let _ = std::process::Command::new("git")
        .current_dir(&root)
        .args(["status", "--porcelain"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output();
    assert!(marker.exists(), "control: the script was never wired up");
}

/// Two merged histories each had a `src/lib.rs`: both files at HEAD follow
/// their renames back to that path and neither loses its time.
#[test]
fn merged_histories_sharing_an_old_path() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "src/lib.rs", &body("main"));
    commit_all(&root, 1_000, "main root");
    git(&root, &["checkout", "-q", "--orphan", "other"]);
    git(&root, &["rm", "-q", "-r", "--cached", "."]);
    std::fs::remove_dir_all(root.join("src")).unwrap();
    write(&root, "src/lib.rs", &body("other"));
    commit_all(&root, 1_100, "other root");
    std::fs::create_dir_all(root.join("sig")).unwrap();
    git(&root, &["mv", "src/lib.rs", "sig/lib.rs"]);
    commit_all(&root, 1_200, "other moves into sig");
    git(&root, &["checkout", "-q", "main"]);
    git_at(
        &root,
        1_300,
        &[
            "merge",
            "-q",
            "--allow-unrelated-histories",
            "-m",
            "merge other",
            "other",
        ],
    );
    std::fs::create_dir_all(root.join("core")).unwrap();
    git(&root, &["mv", "src/lib.rs", "core/lib.rs"]);
    commit_all(&root, 1_400, "main moves into core");

    let fc = run(&root);
    // The rule is by path, like `git log --follow`: both files had the path
    // `src/lib.rs`, whose earliest addition is the main root.
    assert_eq!(
        fc.times,
        vec![(rp("core/lib.rs"), 1_000), (rp("sig/lib.rs"), 1_000)]
    );
}

/// A submodule recorded at HEAD whose checkout has no such commit (here an
/// empty repository) leaves its files out; the rest keeps its times.
#[test]
fn broken_submodule_keeps_the_parent_result() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "a.txt", "a\n");
    commit_all(&root, 1_000, "init");
    let missing = "1111111111111111111111111111111111111111";
    git(
        &root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{missing},libs/sub"),
        ],
    );
    git_at(&root, 2_000, &["commit", "-q", "-m", "gitlink"]);
    init(&root.join("libs/sub")); // checked out, but without that commit
    let fc = run(&root);
    assert_eq!(fc.times, vec![(rp("a.txt"), 1_000)]);
    assert!(!fc.complete);
}

/// A submodule path that leads back to the repository itself is not walked
/// again.
#[cfg(unix)]
#[test]
fn submodule_loop_is_not_followed() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "a.txt", "a\n");
    commit_all(&root, 1_000, "init");
    let head = head_hex(&root);
    git(
        &root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{head},loop"),
        ],
    );
    git_at(&root, 2_000, &["commit", "-q", "-m", "loop"]);
    std::os::unix::fs::symlink(".", root.join("loop")).unwrap();
    let fc = run(&root);
    assert_eq!(fc.times, vec![(rp("a.txt"), 1_000)]);
    assert!(!fc.complete);
}

/// A blobless clone cannot compare old contents: renames in such commits
/// count as additions and the result says it is incomplete.
#[test]
fn partial_clone_without_old_blobs() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let src = init(&t.path().join("src"));
    write(&src, "a.txt", &body("a"));
    commit_all(&src, 1_000, "add");
    git(&src, &["mv", "a.txt", "b.txt"]);
    write(&src, "b.txt", &(body("a") + "x\n"));
    commit_all(&src, 2_000, "rename with an edit");
    git(&src, &["config", "uploadpack.allowFilter", "true"]);
    let dst = t.path().join("dst");
    let url = format!("file:///{}", plain(&src).trim_start_matches('/'));
    git(
        t.path(),
        &[
            "clone",
            "-q",
            "--filter=blob:none",
            &url,
            dst.to_str().unwrap(),
        ],
    );
    let fc = run(&dst);
    assert_eq!(fc.commits_walked, 2);
    assert_eq!(fc.times, vec![(rp("b.txt"), 2_000)]);
    assert!(!fc.complete);
}
