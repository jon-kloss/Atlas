//! The watcher on real folders. Bounds are loose on purpose: these run on
//! loaded CI machines on three operating systems. The exact batching logic is
//! tested with a fake clock in `src/watch.rs`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use atlas_core::{RepoConfig, RepoPath};
use atlas_walk::{BATCH_WINDOW, ChangeBatch, WalkRules, WatchMode, Watcher};

/// Generous upper bound for "a batch should have arrived by now".
const PATIENCE: Duration = Duration::from_secs(20);

struct Rig {
    root: std::path::PathBuf,
    _dir: tempfile::TempDir,
    rx: Receiver<(Instant, ChangeBatch)>,
    w: Option<Watcher>,
}

fn rig_with(config: RepoConfig, skip: &[&str], mode: WatchMode, setup: impl FnOnce(&Path)) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    setup(&root);
    let skip: Vec<String> = skip.iter().map(|s| s.to_string()).collect();
    let (rules, problems) = WalkRules::new(&root, &skip, &config);
    assert!(problems.is_empty());
    let (tx, rx) = mpsc::channel();
    let w = Watcher::start(&root, Arc::new(rules), mode, move |b| {
        let _ = tx.send((Instant::now(), b));
    })
    .expect("watcher starts");
    // Let slow backends (FSEvents) settle before the first write.
    std::thread::sleep(Duration::from_millis(300));
    Rig {
        root,
        _dir: dir,
        rx,
        w: Some(w),
    }
}

fn rig() -> Rig {
    rig_with(RepoConfig::default(), &[], WatchMode::Native, |_| {})
}

fn rp(s: &str) -> RepoPath {
    RepoPath::try_from(s).unwrap()
}

impl Rig {
    /// Collect batches until `done` says the union is complete.
    fn collect(
        &self,
        mut done: impl FnMut(&[(Instant, ChangeBatch)]) -> bool,
    ) -> Vec<(Instant, ChangeBatch)> {
        let mut got = Vec::new();
        let end = Instant::now() + PATIENCE;
        while !done(&got) {
            let left = end.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(b) => got.push(b),
                Err(_) => panic!("timed out; batches so far: {got:#?}"),
            }
        }
        got
    }

    fn changed_union(got: &[(Instant, ChangeBatch)]) -> BTreeSet<RepoPath> {
        got.iter()
            .flat_map(|(_, b)| b.changed.iter().cloned())
            .collect()
    }

    /// Write a marker file and wait for it; whatever arrived before it is returned too.
    fn until_seen(&self, name: &str) -> Vec<(Instant, ChangeBatch)> {
        let p = rp(name);
        self.collect(|g| Self::changed_union(g).contains(&p))
    }
}

#[test]
fn a_save_gives_one_batch_after_the_window() {
    let r = rig();
    let t0 = Instant::now();
    fs::write(r.root.join("a.txt"), "x").unwrap();
    let got = r.until_seen("a.txt");
    let (at, b) = &got[0];
    assert_eq!(got.len(), 1, "{got:#?}");
    assert_eq!(b.changed, vec![rp("a.txt")]);
    assert!(b.removed.is_empty() && b.rescan.is_empty() && !b.git_changed);
    let took = at.duration_since(t0);
    assert!(took >= BATCH_WINDOW - Duration::from_millis(5), "{took:?}");
    let bound = if cfg!(target_os = "linux") { 500 } else { 5000 };
    assert!(took < Duration::from_millis(bound), "{took:?}");
}

#[test]
fn a_burst_of_1000_files_arrives_exactly_once() {
    let r = rig();
    let names: Vec<String> = (0..1000).map(|i| format!("f{i:04}.txt")).collect();
    for n in &names {
        fs::write(r.root.join(n), "x").unwrap();
    }
    let want: BTreeSet<RepoPath> = names.iter().map(|n| rp(n)).collect();
    let got = r.collect(|g| Rig::changed_union(g).len() >= want.len());
    assert_eq!(Rig::changed_union(&got), want);
    for (_, b) in &got {
        let set: BTreeSet<_> = b.changed.iter().collect();
        assert_eq!(set.len(), b.changed.len(), "a path twice in one batch");
        let mut sorted = b.changed.clone();
        sorted.sort();
        assert_eq!(sorted, b.changed, "sorted");
    }
}

#[test]
fn write_temp_then_rename_gives_the_final_name() {
    let r = rig();
    fs::write(r.root.join("doc.txt"), "old").unwrap();
    r.until_seen("doc.txt");
    while r.rx.recv_timeout(Duration::from_millis(300)).is_ok() {}
    fs::write(r.root.join(".doc.txt.swp"), "new").unwrap();
    fs::rename(r.root.join(".doc.txt.swp"), r.root.join("doc.txt")).unwrap();
    let got = r.until_seen("doc.txt");
    let all: Vec<_> = got.iter().flat_map(|(_, b)| b.changed.iter()).collect();
    assert_eq!(all, vec![&rp("doc.txt")], "{got:#?}");
    // macOS keeps old flags on events, so the temp name may be reported
    // removed there (harmless: the index never had it). Nothing else may be.
    assert!(
        got.iter()
            .all(|(_, b)| b.removed.iter().all(|p| *p == rp(".doc.txt.swp"))),
        "{got:#?}"
    );
}

#[test]
fn ignored_and_pruned_changes_make_no_batch() {
    let mut cfg = RepoConfig::default();
    cfg.index.ignore = vec!["*.generated".to_string()];
    let r = rig_with(cfg, &["vendor"], WatchMode::Native, |root| {
        fs::create_dir_all(root.join(".git/objects/ab")).unwrap();
        fs::create_dir_all(root.join("vendor")).unwrap();
        fs::create_dir_all(root.join("out")).unwrap();
        fs::write(root.join(".gitignore"), "out/\n").unwrap();
    });
    // FSEvents may replay the setup (the `.gitignore` write) after the start.
    while r.rx.recv_timeout(Duration::from_millis(500)).is_ok() {}
    fs::write(r.root.join(".git/objects/ab/cd"), "x").unwrap();
    fs::write(r.root.join(".git/index"), "x").unwrap();
    fs::write(r.root.join("vendor/lib.js"), "x").unwrap();
    fs::write(r.root.join("out/o.bin"), "x").unwrap();
    fs::write(r.root.join("api.generated"), "x").unwrap();
    // The sentinel proves the watcher works; the batch must hold only it.
    fs::write(r.root.join("seen.txt"), "x").unwrap();
    let got = r.until_seen("seen.txt");
    for (_, b) in &got {
        assert!(
            b.removed.is_empty() && b.rescan.is_empty() && !b.git_changed,
            "{b:#?}"
        );
        assert!(
            b.changed
                .iter()
                .all(|p| *p == rp("seen.txt") || *p == rp(".gitignore")),
            "{b:#?}"
        );
    }
}

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(root)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn commit_and_checkout_signal_git_changed() {
    let r = rig_with(RepoConfig::default(), &[], WatchMode::Native, |root| {
        git(root, &["init", "-q", "-b", "main"]);
        fs::write(root.join("a.txt"), "1").unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-q", "-m", "one"]);
    });
    // Drain anything caused by the setup racing the watcher's start.
    while r.rx.recv_timeout(Duration::from_millis(300)).is_ok() {}

    fs::write(r.root.join("a.txt"), "2").unwrap();
    git(&r.root, &["commit", "-q", "-a", "-m", "two"]);
    r.collect(|g| g.iter().any(|(_, b)| b.git_changed));
    while r.rx.recv_timeout(Duration::from_millis(300)).is_ok() {}

    git(&r.root, &["checkout", "-q", "-b", "other"]);
    r.collect(|g| g.iter().any(|(_, b)| b.git_changed));
    while r.rx.recv_timeout(Duration::from_millis(300)).is_ok() {}

    fs::write(r.root.join("b.txt"), "x").unwrap();
    git(&r.root, &["add", "."]);
    git(&r.root, &["commit", "-q", "-m", "three"]);
    while r.rx.recv_timeout(Duration::from_millis(300)).is_ok() {}

    // Switching back rewrites the working tree and moves HEAD.
    git(&r.root, &["checkout", "-q", "main"]);
    let got = r.collect(|g| {
        g.iter().any(|(_, b)| b.git_changed)
            && g.iter().any(|(_, b)| b.removed.contains(&rp("b.txt")))
    });
    for (_, b) in &got {
        assert!(
            b.changed
                .iter()
                .chain(&b.removed)
                .all(|p| !p.starts_with(&rp(".git"))),
            "{b:#?}"
        );
    }
}

#[test]
fn a_new_folder_with_files_is_a_rescan() {
    let r = rig();
    fs::create_dir_all(r.root.join("pkg/sub")).unwrap();
    fs::write(r.root.join("pkg/a.rs"), "x").unwrap();
    fs::write(r.root.join("pkg/sub/b.rs"), "x").unwrap();
    let got = r.collect(|g| g.iter().any(|(_, b)| b.rescan.contains(&rp("pkg"))));
    for (_, b) in &got {
        // Everything under it is covered by the rescan, not repeated.
        assert!(
            b.changed.iter().all(|p| !p.starts_with(&rp("pkg"))),
            "{b:#?}"
        );
    }
}

#[test]
fn removing_a_file_is_reported() {
    let r = rig();
    fs::write(r.root.join("gone.txt"), "x").unwrap();
    r.until_seen("gone.txt");
    fs::remove_file(r.root.join("gone.txt")).unwrap();
    r.collect(|g| g.iter().any(|(_, b)| b.removed.contains(&rp("gone.txt"))));
}

#[test]
fn poll_mode_sees_a_change() {
    let r = rig_with(
        RepoConfig::default(),
        &[],
        WatchMode::Poll(Duration::from_millis(200)),
        |_| {},
    );
    fs::write(r.root.join("p.txt"), "x").unwrap();
    r.until_seen("p.txt");
}

#[test]
fn poll_mode_sees_query_and_settings_changes_with_unchanged_timestamps() {
    let replace = |path: &Path, data: &str| {
        let mut file = fs::File::create(path).unwrap();
        std::io::Write::write_all(&mut file, data.as_bytes()).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
            .unwrap();
    };
    let r = rig_with(
        RepoConfig::default(),
        &[],
        WatchMode::Poll(Duration::from_millis(200)),
        |root| {
            let rules = root.join(".atlas/adapters");
            fs::create_dir_all(rules.join("nested")).unwrap();
            replace(
                &root.join(".atlas/atlas.toml"),
                "[adapters]\ndisabled = ['a']",
            );
            replace(
                &rules.join("board.toml"),
                "[[entry_point]]\nquery = 'nested/one.scm'",
            );
            replace(&rules.join("nested/one.scm"), "(identifier)");
        },
    );
    for (path, data) in [
        (".atlas/adapters/nested/one.scm", "(expression)"),
        (".atlas/atlas.toml", "[adapters]\ndisabled = ['b']"),
        (
            ".atlas/adapters/board.toml",
            "[[entry_point]]\nquery = 'nested/two.scm'",
        ),
    ] {
        replace(&r.root.join(path), data);
        r.collect(|got| got.iter().any(|(_, b)| b.rescan == [RepoPath::root()]));
    }
}

#[test]
fn poll_mode_rescans_for_project_adapter_add_and_removal() {
    let r = rig_with(
        RepoConfig::default(),
        &[],
        WatchMode::Poll(Duration::from_millis(200)),
        |root| fs::create_dir_all(root.join(".atlas/adapters")).unwrap(),
    );
    let query = r.root.join(".atlas/adapters/routes.scm");
    let rescan = || {
        r.collect(|got| got.iter().any(|(_, b)| b.rescan == [RepoPath::root()]));
    };
    fs::write(&query, "(identifier)").unwrap();
    rescan();
    fs::remove_file(query).unwrap();
    rescan();
}

#[test]
fn stop_ends_delivery() {
    let mut r = rig();
    r.w.take().unwrap().stop();
    fs::write(r.root.join("late.txt"), "x").unwrap();
    assert!(r.rx.recv_timeout(Duration::from_millis(400)).is_err());
}

#[test]
fn a_missing_folder_does_not_start() {
    let (rules, _) = WalkRules::new(Path::new("/nope"), &[], &RepoConfig::default());
    let e = Watcher::start(
        Path::new("/definitely/not/here"),
        Arc::new(rules),
        WatchMode::Native,
        |_| {},
    );
    assert!(e.is_err());
}

#[test]
fn a_linked_worktree_signals_git_changed() {
    let main = tempfile::tempdir().unwrap();
    let main_root = main.path().to_path_buf();
    git(&main_root, &["init", "-q", "-b", "main"]);
    fs::write(main_root.join("a.txt"), "1").unwrap();
    git(&main_root, &["add", "."]);
    git(&main_root, &["commit", "-q", "-m", "one"]);
    let wt_parent = tempfile::tempdir().unwrap();
    // Not canonicalised: on Windows that gives a `\\?\` path git rejects.
    let wt = wt_parent.path().join("wt");
    git(
        &main_root,
        &["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap()],
    );
    assert!(wt.join(".git").is_file());

    let (rules, _) = WalkRules::new(&wt, &[], &RepoConfig::default());
    let (tx, rx) = mpsc::channel();
    let w = Watcher::start(&wt, Arc::new(rules), WatchMode::Native, move |b| {
        let _ = tx.send(b);
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    fs::write(wt.join("w.txt"), "x").unwrap();
    git(&wt, &["add", "."]);
    git(&wt, &["commit", "-q", "-m", "w"]);
    let end = Instant::now() + PATIENCE;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let b = rx.recv_timeout(left).expect("git_changed in a worktree");
        if b.git_changed {
            break;
        }
    }
    w.stop();
}
