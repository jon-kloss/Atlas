//! Git history and blame in an open session (story #443), on small
//! repositories built in a temporary folder with made-up authors at
//! example.invalid. Tests that need the `git` binary print a reason and
//! return when it is missing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use atlas_core::{MetricKey, NodeKind, RepoPath};
use atlas_graph::schema::meta_key;
use atlas_index::{
    HistoryEvent, HistoryListener, HistoryRun, IndexSession, SessionOptions, is_cancelled,
};
use atlas_walk::ChangeBatch;

const T0: i64 = 1_700_000_000;
const DAY: i64 = 86_400;

macro_rules! need_git {
    () => {
        if !Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            eprintln!("skipped: the git binary is not available");
            return;
        }
    };
}

fn git_as(dir: &Path, who: &str, secs: i64, args: &[&str]) {
    let date = format!("@{secs} +0000");
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let email = format!("{}@example.invalid", who.to_lowercase());
    let out = Command::new("git")
        .current_dir(dir)
        .args([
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
        .env("GIT_AUTHOR_NAME", who)
        .env("GIT_AUTHOR_EMAIL", &email)
        .env("GIT_COMMITTER_NAME", who)
        .env("GIT_COMMITTER_EMAIL", &email)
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

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn commit(root: &Path, who: &str, n: i64) {
    git_as(root, who, T0 + n * DAY, &["add", "-A"]);
    git_as(root, who, T0 + n * DAY, &["commit", "-q", "-m", "change"]);
}

struct Repo {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    cache: PathBuf,
}

/// `files` source files, written by Author A and edited by Author B.
fn repo(files: usize) -> Repo {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    git_as(&root, "Author A", T0, &["init", "-q"]);
    for i in 0..files {
        put(&root, &format!("src/f{i}.rs"), &format!("fn f{i}() {{}}\n"));
    }
    commit(&root, "Author A", 0);
    put(&root, "src/f0.rs", "fn f0() {}\nfn g() {}\n");
    commit(&root, "Author B", 1);
    let cache = tmp.path().join("cache");
    Repo {
        _tmp: tmp,
        root,
        cache,
    }
}

type Log = Arc<Mutex<Vec<HistoryEvent>>>;

fn options(r: &Repo, history: bool) -> (SessionOptions, Log, mpsc::Receiver<HistoryEvent>) {
    let log: Log = Arc::default();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let sink = Arc::clone(&log);
    let listener: HistoryListener = Arc::new(move |e: &HistoryEvent| {
        sink.lock().unwrap().push(e.clone());
        let _ = tx.lock().unwrap().send(e.clone());
    });
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(r.cache.clone()),
        watch: false,
        history,
        on_history: history.then_some(listener),
        ..SessionOptions::new(&r.root)
    };
    (opts, log, rx)
}

fn finished(log: &Log) -> Vec<atlas_index::HistorySummary> {
    log.lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            HistoryEvent::Finished(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn history_and_blame_reach_the_store_and_the_graph() {
    need_git!();
    let r = repo(5);
    let (opts, log, _rx) = options(&r, true);
    let s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    s.wait_for_history();
    let events = log.lock().unwrap().clone();
    assert_eq!(events.first(), Some(&HistoryEvent::Started));
    assert!(matches!(events.last(), Some(HistoryEvent::Finished(_))));
    let done = finished(&log);
    assert_eq!(done.len(), 1);
    let sum = &done[0];
    assert_eq!(sum.run, HistoryRun::Full);
    assert_eq!(sum.commits, 2);
    assert_eq!(sum.authors, 2);
    assert!(sum.complete);
    assert_eq!(sum.oldest_time, T0);
    assert!(sum.blamed_files >= 5);
    // Blame was reported against its total.
    assert!(events.iter().any(|e| matches!(
        e,
        HistoryEvent::BlameProgress { done: 0, total } if *total >= 5
    )));
    // The in-memory graph holds the metrics.
    let g = s.snapshot();
    let ix = g
        .nodes()
        .find(|&ix| g.path(ix) == b"src/f0.rs" && g.kind(ix) == NodeKind::File)
        .expect("f0 in the graph");
    assert_eq!(g.metric(MetricKey::CommitCount, ix), Some(2.0));
    assert_eq!(g.metric(MetricKey::AuthorCount, ix), Some(2.0));
    assert_eq!(
        g.metric(MetricKey::LastCommitTime, ix),
        Some((T0 + DAY) as f64)
    );
    assert_eq!(g.metric(MetricKey::BlameLines, ix), Some(2.0));
    let complete = s
        .with_store(|st| st.meta(meta_key::BLAME_COMPLETE).unwrap())
        .unwrap();
    assert_eq!(complete.as_deref(), Some("1"));
    s.shutdown();
}

/// Opening starts one history run: the catch-up's, not a second from
/// `open` that cancels it and, if the first stored its walk already,
/// reports itself as Incremental (#538).
#[test]
fn open_starts_one_history_run() {
    need_git!();
    let r = repo(2);
    let (opts, log, _rx) = options(&r, true);
    let s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    assert_eq!(s.history_runs(), 1);
    s.wait_for_history();
    let done = finished(&log);
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].run, HistoryRun::Full);
    s.shutdown();
}

#[test]
fn without_the_option_no_history_is_read() {
    need_git!();
    let r = repo(3);
    let (opts, log, _rx) = options(&r, false);
    let s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    s.wait_for_history();
    assert!(log.lock().unwrap().is_empty());
    let state = s
        .with_store(|st| st.meta(meta_key::HISTORY_STATE).unwrap())
        .unwrap();
    assert_ne!(state.as_deref(), Some("walked"));
    s.shutdown();
}

#[test]
fn a_folder_without_git_says_so_and_finishes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plain");
    put(&root, "a.rs", "fn a() {}\n");
    let r = Repo {
        root,
        cache: tmp.path().join("cache"),
        _tmp: tmp,
    };
    let (opts, log, _rx) = options(&r, true);
    let s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    s.wait_for_history();
    let done = finished(&log);
    assert_eq!(done.len(), 1, "{:?}", log.lock().unwrap());
    assert_eq!(done[0].run, HistoryRun::NoGit);
    assert!(!done[0].complete);
    s.shutdown();
}

#[test]
fn shutdown_during_blame_stops_it_and_leaves_blame_incomplete() {
    need_git!();
    let r = repo(900);
    let (opts, log, rx) = options(&r, true);
    let s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    // The history rows are stored and blame is about to start.
    loop {
        match rx.recv_timeout(Duration::from_secs(120)).expect("event") {
            HistoryEvent::BlameProgress { done: 0, .. } => break,
            HistoryEvent::Finished(_) | HistoryEvent::Failed(_) => break,
            _ => {}
        }
    }
    let t = std::time::Instant::now();
    s.shutdown();
    assert!(t.elapsed() < Duration::from_secs(30), "{:?}", t.elapsed());
    // Whatever the timing: a run that was cancelled says nothing more, and
    // blame is marked complete only when it finished.
    let ran_to_the_end = !finished(&log).is_empty();
    eprintln!("ran to the end: {ran_to_the_end}");
    assert!(
        !log.lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, HistoryEvent::Failed(err) if is_cancelled(err))),
        "a cancelled run is not reported"
    );
    let store =
        atlas_graph::Store::open_read_only(&atlas_graph::location::index_path(&repo_dir(&r)))
            .unwrap();
    let complete = store.meta(meta_key::BLAME_COMPLETE).unwrap();
    assert_eq!(
        complete.as_deref() == Some("1"),
        ran_to_the_end,
        "blame_complete must follow Finished"
    );
}

fn repo_dir(r: &Repo) -> PathBuf {
    let root = r.root.canonicalize().unwrap();
    atlas_graph::location::repo_dir_for(&r.cache, &root).unwrap()
}

#[test]
fn a_new_head_runs_the_history_again() {
    need_git!();
    let r = repo(4);
    let (opts, log, _rx) = options(&r, true);
    let mut s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    s.wait_for_history();
    assert_eq!(finished(&log).len(), 1);
    put(&r.root, "src/f1.rs", "fn f1() {}\nfn h() {}\n");
    commit(&r.root, "Author B", 2);
    s.apply_batch(ChangeBatch {
        changed: vec![RepoPath::from_bytes(b"src/f1.rs".to_vec()).unwrap()],
        git_changed: true,
        ..ChangeBatch::default()
    })
    .unwrap();
    s.wait_for_history();
    let done = finished(&log);
    assert_eq!(done.len(), 2, "{:?}", log.lock().unwrap());
    assert_eq!(done[1].commits, 3);
    assert_eq!(done[1].run, HistoryRun::Incremental);
    let g = s.snapshot();
    let ix = g
        .nodes()
        .find(|&ix| g.kind(ix) == NodeKind::File && g.path(ix) == b"src/f1.rs")
        .unwrap();
    assert_eq!(g.metric(MetricKey::CommitCount, ix), Some(2.0));
    s.shutdown();
}
