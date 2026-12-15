//! Git history in the store (story #314), on small repositories built in a
//! temporary folder with made-up authors at example.com. Tests that need the
//! `git` binary print a reason and return when it is missing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use atlas_core::{EdgeKind, MetricKey, NodeId, NodeKind, RepoPath};
use atlas_graph::schema::meta_key;
use atlas_graph::{EdgeRow, Graph, Load, Store};
use atlas_index::{
    BlameMode, HistoryEvent, HistoryOptions, HistoryRun, IndexOptions, index_cold, index_history,
    is_cancelled,
};

const T0: i64 = 1_700_000_000;
const DAY: i64 = 86_400;

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

macro_rules! need_git {
    () => {
        if !git_available() {
            eprintln!("skipped: the git binary is not available");
            return;
        }
    };
}

fn git_as(dir: &Path, who: &str, secs: i64, args: &[&str]) -> String {
    let date = format!("@{secs} +0000");
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let name = who.to_string();
    let email = format!("{}@example.com", who.to_lowercase());
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "core.autocrlf=false",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", null)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", &name)
        .env("GIT_AUTHOR_EMAIL", &email)
        .env("GIT_COMMITTER_NAME", &name)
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
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn commit(root: &Path, who: &str, n: i64, msg: &str) {
    git_as(root, who, T0 + n * DAY, &["add", "-A"]);
    git_as(root, who, T0 + n * DAY, &["commit", "-q", "-m", msg]);
}

/// `a.rs` and `b.rs` change in the same six commits (a pair); `c.rs` changes
/// alone four times; `d.rs` is renamed to `e.rs` after two commits; `x.rs`
/// and `y.rs` share four commits (under the threshold). Ann does most.
fn build(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    git_as(root, "Ann", T0, &["init", "-q"]);
    put(root, "d.rs", "fn d() {}\n");
    commit(root, "Ann", 0, "d");
    put(root, "d.rs", "fn d() {}\nfn d2() {}\n");
    commit(root, "Bo", 1, "d2");
    git_as(root, "Ann", T0, &["mv", "d.rs", "e.rs"]);
    commit(root, "Ann", 2, "rename");
    for i in 0..6 {
        put(root, "a.rs", &format!("fn a() {{ {i} }}\n"));
        put(root, "b.rs", &format!("fn b() {{ {i} }}\nfn b2() {{}}\n"));
        commit(root, if i % 2 == 0 { "Ann" } else { "Bo" }, 3 + i, "ab");
    }
    for i in 0..4 {
        put(root, "c.rs", &format!("fn c() {{ {i} }}\n"));
        commit(root, "Ann", 10 + i, "c");
    }
    for i in 0..4 {
        put(root, "x.rs", &format!("fn x() {{ {i} }}\n"));
        put(root, "y.rs", &format!("fn y() {{ {i} }}\n"));
        commit(root, "Ann", 20 + i, "xy");
    }
}

struct Repo {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

fn repo() -> Repo {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    build(&root);
    Repo { _tmp: tmp, root }
}

fn cold(root: &Path) -> Store {
    let mut store = Store::in_memory().unwrap();
    let cancel = AtomicBool::new(false);
    index_cold(
        &IndexOptions {
            threads: 2,
            ..IndexOptions::new(root)
        },
        &mut store,
        &|_| {},
        &cancel,
    )
    .unwrap();
    store
}

fn hist(
    root: &Path,
    store: &mut Store,
    threads: usize,
    blame: BlameMode,
) -> atlas_index::HistorySummary {
    let cancel = AtomicBool::new(false);
    index_history(
        root,
        &HistoryOptions { threads, blame },
        store,
        &|_| {},
        &cancel,
    )
    .unwrap()
}

fn file_id(store: &Store, path: &str) -> NodeId {
    store
        .node_by_path(
            &RepoPath::from_bytes(path.as_bytes().to_vec()).unwrap(),
            NodeKind::File,
        )
        .unwrap()
        .unwrap_or_else(|| panic!("no file {path}"))
        .id
}

fn metric(store: &Store, id: NodeId, key: MetricKey) -> Option<f64> {
    store
        .metrics(key)
        .unwrap()
        .into_iter()
        .find(|(n, _)| *n == id)
        .map(|(_, v)| v)
}

/// The stored history tables as text with author ids resolved to
/// (name, email) and file ids to paths, so stores compare across runs.
fn tables(store: &Store) -> BTreeMap<String, Vec<String>> {
    let mut paths: BTreeMap<NodeId, String> = BTreeMap::new();
    store
        .for_each_node(&[NodeKind::File], |n| {
            paths.insert(
                n.id,
                String::from_utf8_lossy(n.path.as_bytes()).into_owned(),
            );
        })
        .unwrap();
    let authors: BTreeMap<u32, String> = store
        .authors()
        .unwrap()
        .into_iter()
        .map(|a| (a.id, format!("{} <{}>", a.name, a.email)))
        .collect();
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut rows = Vec::new();
    store
        .for_each_history(|r| {
            rows.push(format!(
                "{} {} {} +{} -{}",
                paths[&r.file], r.commit_time, authors[&r.author], r.added, r.removed
            ));
        })
        .unwrap();
    rows.sort();
    out.insert("history".into(), rows);
    out.insert("author".into(), authors.values().cloned().collect());
    let mut blame = Vec::new();
    for f in store.blamed_files().unwrap() {
        for (a, n) in store.blame_of(f).unwrap() {
            blame.push(format!("{} {} {n}", paths[&f], authors[&a]));
        }
    }
    blame.sort();
    out.insert("blame".into(), blame);
    let mut metrics = Vec::new();
    for key in [
        MetricKey::LastCommitTime,
        MetricKey::CommitCount,
        MetricKey::AuthorCount,
        MetricKey::BlameLines,
        MetricKey::TopAuthorLines,
    ] {
        for (n, v) in store.metrics(key).unwrap() {
            metrics.push(format!("{key:?} {} {v}", paths[&n]));
        }
    }
    metrics.sort();
    out.insert("metric".into(), metrics);
    let mut edges = Vec::new();
    store
        .for_each_edge(|e| {
            if e.kind == EdgeKind::ChangesWith {
                edges.push(format!(
                    "{} {} {:?} {}",
                    paths[&e.src], paths[&e.dst], e.confidence, e.count
                ));
            }
        })
        .unwrap();
    edges.sort();
    out.insert("changes_with".into(), edges);
    let mut meta = Vec::new();
    for k in [
        meta_key::HISTORY_STATE,
        meta_key::HISTORY_COMPLETE,
        meta_key::HISTORY_OLDEST_TIME,
    ] {
        meta.push(format!("{k}={:?}", store.meta(k).unwrap()));
    }
    out.insert("meta".into(), meta);
    out
}

#[test]
fn rows_metrics_authors_and_pairs() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    let s = hist(&r.root, &mut store, 2, BlameMode::Off);
    assert_eq!(s.run, HistoryRun::Full);
    assert!(s.complete);
    assert_eq!(s.commits, 3 + 6 + 4 + 4);
    // a, b: 6 each; c: 4; e (with its history as d): 3; x, y: 4 each.
    assert_eq!(s.rows, 6 + 6 + 4 + 3 + 4 + 4);
    assert_eq!(s.authors, 2);
    assert_eq!(s.oldest_time, T0);
    assert_eq!(store.history_count().unwrap(), s.rows);

    // A renamed file has one continuous history under its current path.
    let e = file_id(&store, "e.rs");
    let rows = store.history_of(e).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.commit_time).collect::<Vec<_>>(),
        vec![T0, T0 + DAY, T0 + 2 * DAY]
    );
    assert_eq!(metric(&store, e, MetricKey::CommitCount), Some(3.0));
    assert_eq!(
        metric(&store, e, MetricKey::LastCommitTime),
        Some((T0 + 2 * DAY) as f64)
    );
    assert_eq!(metric(&store, e, MetricKey::AuthorCount), Some(2.0));
    assert!(
        store
            .node_by_path(
                &RepoPath::from_bytes(b"d.rs".to_vec()).unwrap(),
                NodeKind::File
            )
            .unwrap()
            .is_none()
    );

    let a = file_id(&store, "a.rs");
    assert_eq!(metric(&store, a, MetricKey::CommitCount), Some(6.0));
    assert_eq!(metric(&store, a, MetricKey::AuthorCount), Some(2.0));
    assert_eq!(
        metric(&store, a, MetricKey::LastCommitTime),
        Some((T0 + 8 * DAY) as f64)
    );
    let c = file_id(&store, "c.rs");
    assert_eq!(metric(&store, c, MetricKey::AuthorCount), Some(1.0));
    // Lines: a.rs added 1 line and removed 1 after the first commit.
    let ar = store.history_of(a).unwrap();
    assert_eq!((ar[0].added, ar[0].removed), (1, 0));
    assert_eq!((ar[1].added, ar[1].removed), (1, 1));

    // Authors are ids 1 and 2 in (name, email) order.
    let au = store.authors().unwrap();
    assert_eq!(
        au.iter()
            .map(|a| (a.id, a.name.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, "Ann"), (2, "Bo")]
    );

    // Changes with: the a-b pair only, once, src sorts first.
    let mut cw = Vec::new();
    store
        .for_each_edge(|e| {
            if e.kind == EdgeKind::ChangesWith {
                cw.push(e)
            }
        })
        .unwrap();
    assert_eq!(
        cw,
        vec![EdgeRow {
            src: a,
            dst: file_id(&store, "b.rs"),
            kind: EdgeKind::ChangesWith,
            confidence: atlas_core::Confidence::Exact,
            count: 6
        }]
    );
    assert_eq!(s.pairs, 1);
    assert_eq!(
        store.meta(meta_key::HISTORY_HEAD).unwrap().unwrap(),
        git_as(&r.root, "Ann", T0, &["rev-parse", "HEAD"])
    );
}

#[test]
fn changes_with_edges_do_not_change_reach_or_blast_radius() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    let (a, b, c) = (
        file_id(&store, "a.rs"),
        file_id(&store, "b.rs"),
        file_id(&store, "c.rs"),
    );
    // c imports a.
    store
        .write(|w| {
            w.upsert_edges(&[EdgeRow {
                src: c,
                dst: a,
                kind: EdgeKind::Imports,
                confidence: atlas_core::Confidence::Exact,
                count: 1,
            }])
        })
        .unwrap();
    let blast = |store: &Store| {
        use atlas_graph::query::{EdgeFilter, Scratch, blast::blast_radius};
        let g = Graph::load(store, Load::Structure).unwrap();
        let mut sc = Scratch::new();
        let ix = |id| g.ix(id).unwrap();
        let mut out = Vec::new();
        for start in [a, b, c] {
            let res = blast_radius(&g, &[ix(start)], 3, &EdgeFilter::dependencies(), &mut sc);
            let mut ids: Vec<NodeId> = res.nodes.iter().map(|(n, _)| g.id(*n)).collect();
            ids.sort();
            out.push(ids);
        }
        out
    };
    let before = blast(&store);
    assert_eq!(before[0], vec![c]);
    hist(&r.root, &mut store, 1, BlameMode::Off);
    assert_eq!(blast(&store), before);
    // The resolver's edge survived the history run.
    assert_eq!(store.edges_from(c).unwrap().len(), 1);
}

#[test]
fn no_git_and_no_commit_store_none() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plain");
    put(&root, "a.rs", "fn a() {}\n");
    let mut store = cold(&root);
    let s = hist(&root, &mut store, 1, BlameMode::All);
    assert_eq!(s.run, HistoryRun::NoGit);
    assert_eq!(
        store.meta(meta_key::HISTORY_STATE).unwrap().as_deref(),
        Some("none")
    );
    assert_eq!(store.history_count().unwrap(), 0);
    assert!(store.authors().unwrap().is_empty());

    if git_available() {
        let root = tmp.path().join("empty");
        std::fs::create_dir_all(&root).unwrap();
        git_as(&root, "Ann", T0, &["init", "-q"]);
        put(&root, "a.rs", "fn a() {}\n");
        let mut store = cold(&root);
        let s = hist(&root, &mut store, 1, BlameMode::Off);
        assert_eq!(s.run, HistoryRun::NoGit);
        assert_eq!(store.history_count().unwrap(), 0);
    }
}

#[test]
fn shallow_clone_is_incomplete() {
    need_git!();
    let r = repo();
    let tmp = tempfile::tempdir().unwrap();
    let url = format!("file://{}", r.root.to_string_lossy().replace('\\', "/"));
    let dest = tmp.path().join("shallow");
    git_as(
        tmp.path(),
        "Ann",
        T0,
        &["clone", "-q", "--depth", "1", &url, "shallow"],
    );
    let mut store = cold(&dest);
    let s = hist(&dest, &mut store, 1, BlameMode::Off);
    assert!(!s.complete);
    assert_eq!(s.commits, 1);
    assert_eq!(
        store.meta(meta_key::HISTORY_COMPLETE).unwrap().as_deref(),
        Some("0")
    );
    assert_eq!(
        store.meta(meta_key::HISTORY_OLDEST_TIME).unwrap().unwrap(),
        (T0 + 23 * DAY).to_string()
    );
}

#[test]
fn two_runs_and_thread_counts_leave_the_same_tables() {
    need_git!();
    let r = repo();
    let mut one = cold(&r.root);
    hist(&r.root, &mut one, 1, BlameMode::All);
    let first = tables(&one);
    // Twice on the same store.
    let s = hist(&r.root, &mut one, 1, BlameMode::All);
    assert_eq!(s.run, HistoryRun::UpToDate);
    assert_eq!(tables(&one), first);
    // A forced full run: another store, 8 threads.
    let mut eight = cold(&r.root);
    hist(&r.root, &mut eight, 8, BlameMode::All);
    assert_eq!(tables(&eight), first);
    // Raw author ids too.
    assert_eq!(one.authors().unwrap(), eight.authors().unwrap());
    let (mut x, mut y) = (Vec::new(), Vec::new());
    one.for_each_history(|r| x.push(r)).unwrap();
    eight.for_each_history(|r| y.push(r)).unwrap();
    x.sort();
    y.sort();
    assert_eq!(x, y);
}

#[test]
fn incremental_run_equals_a_full_run() {
    need_git!();
    let r = repo();
    let mut inc = cold(&r.root);
    hist(&r.root, &mut inc, 2, BlameMode::All);
    let old_ids: Vec<_> = inc.authors().unwrap();

    // Two new commits: one by a new author, one touching a pair file.
    put(&r.root, "c.rs", "fn c() { 99 }\nfn c2() {}\n");
    commit(&r.root, "Cy", 30, "c again");
    put(&r.root, "a.rs", "fn a() { 100 }\n");
    put(&r.root, "b.rs", "fn b() { 100 }\nfn b2() {}\n");
    commit(&r.root, "Ann", 31, "ab again");
    // The cold index picks up the new files and content; history reads git.
    let cancel = AtomicBool::new(false);
    index_cold(
        &IndexOptions {
            threads: 2,
            ..IndexOptions::new(&r.root)
        },
        &mut inc,
        &|_| {},
        &cancel,
    )
    .unwrap();
    let s = hist(&r.root, &mut inc, 2, BlameMode::All);
    assert_eq!(s.run, HistoryRun::Incremental);
    // Stored ids are kept; the new author took the next id.
    let new = inc.authors().unwrap();
    assert_eq!(&new[..old_ids.len()], &old_ids[..]);
    assert_eq!(new.last().unwrap().name, "Cy");

    let mut full = cold(&r.root);
    hist(&r.root, &mut full, 2, BlameMode::All);
    assert_eq!(tables(&inc), tables(&full));
    assert_eq!(
        metric(&inc, file_id(&inc, "a.rs"), MetricKey::CommitCount),
        Some(7.0)
    );
}

#[test]
fn rewritten_history_starts_over() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    hist(&r.root, &mut store, 1, BlameMode::Off);
    // An unrelated line of history with the same files.
    git_as(&r.root, "Ann", T0, &["checkout", "-q", "--orphan", "other"]);
    put(
        &r.root,
        "a.rs",
        "fn a() {}
",
    );
    commit(&r.root, "Zed", 40, "all");
    let s = hist(&r.root, &mut store, 1, BlameMode::Off);
    assert_eq!(s.run, HistoryRun::Full);
    let names: Vec<String> = store
        .authors()
        .unwrap()
        .into_iter()
        .map(|a| a.name)
        .collect();
    assert_eq!(names, vec!["Zed".to_string()]);
}

#[test]
fn blame_fills_rows_and_metrics() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    let s = hist(&r.root, &mut store, 2, BlameMode::All);
    assert!(s.blamed_files == 6);
    assert_eq!(
        store.meta(meta_key::BLAME_COMPLETE).unwrap().as_deref(),
        Some("1")
    );
    // b.rs: two lines, one from Bo's last commit, one from Ann's first.
    let b = file_id(&store, "b.rs");
    let rows = store.blame_of(b).unwrap();
    let total: u32 = rows.iter().map(|(_, n)| n).sum();
    assert_eq!(total, 2);
    assert_eq!(metric(&store, b, MetricKey::BlameLines), Some(2.0));
    assert_eq!(metric(&store, b, MetricKey::TopAuthorLines), Some(1.0));
    // e.rs keeps lines of both authors across the rename.
    let e = file_id(&store, "e.rs");
    let by: BTreeMap<u32, u32> = store.blame_of(e).unwrap().into_iter().collect();
    assert_eq!(by.values().sum::<u32>(), 2);
    assert_eq!(by.len(), 2);
    assert_eq!(metric(&store, e, MetricKey::TopAuthorLines), Some(1.0));
    // The top author of c.rs is its one author with one line.
    let c = file_id(&store, "c.rs");
    assert_eq!(store.blame_of(c).unwrap(), vec![(1, 1)]);
}

/// Blame progress moves inside a batch (#587): six files are one batch, and
/// the count was 0 until the batch ended.
#[test]
fn blame_progress_moves_within_a_batch() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    let seen = std::sync::Mutex::new(Vec::<(u64, u64)>::new());
    let cancel = AtomicBool::new(false);
    index_history(
        &r.root,
        &HistoryOptions {
            threads: 2,
            blame: BlameMode::All,
        },
        &mut store,
        &|e| {
            if let HistoryEvent::BlameProgress { done, total } = e {
                seen.lock().unwrap().push((done, total));
            }
        },
        &cancel,
    )
    .unwrap();
    let seen = seen.into_inner().unwrap();
    assert!(seen.iter().all(|&(_, t)| t == 6), "{seen:?}");
    let dones: Vec<u64> = seen.iter().map(|&(d, _)| d).collect();
    assert_eq!(dones.first(), Some(&0));
    assert_eq!(dones.last(), Some(&6));
    assert!(dones.windows(2).all(|w| w[0] < w[1]), "{dones:?}");
    assert!(
        dones.iter().any(|&d| d > 0 && d < 6),
        "no progress between 0 and 6: {dones:?}"
    );
}

#[test]
fn cancel_during_blame_keeps_history() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    let cancel = AtomicBool::new(false);
    let events = |e: HistoryEvent| {
        if matches!(e, HistoryEvent::BlameProgress { done: 0, .. }) {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let err = index_history(
        &r.root,
        &HistoryOptions {
            threads: 2,
            blame: BlameMode::All,
        },
        &mut store,
        &events,
        &cancel,
    )
    .unwrap_err();
    assert!(is_cancelled(&err));
    assert!(store.history_count().unwrap() > 0);
    assert_eq!(
        store.meta(meta_key::HISTORY_STATE).unwrap().as_deref(),
        Some("walked")
    );
    assert_eq!(
        store.meta(meta_key::BLAME_COMPLETE).unwrap().as_deref(),
        Some("0")
    );
    // Another run finishes the blame.
    let s = hist(&r.root, &mut store, 2, BlameMode::All);
    assert!(s.blamed_files == 6);
    assert_eq!(
        store.meta(meta_key::BLAME_COMPLETE).unwrap().as_deref(),
        Some("1")
    );
}

#[test]
fn cancel_before_the_walk_writes_nothing() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    let cancel = AtomicBool::new(true);
    let err = index_history(
        &r.root,
        &HistoryOptions::default(),
        &mut store,
        &|_| {},
        &cancel,
    )
    .unwrap_err();
    assert!(is_cancelled(&err));
    assert_eq!(store.history_count().unwrap(), 0);
    assert!(store.meta(meta_key::HISTORY_STATE).unwrap().is_none());
}

#[test]
fn losing_git_clears_every_history_metric() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    hist(&r.root, &mut store, 1, BlameMode::All);
    let a = file_id(&store, "a.rs");
    assert!(metric(&store, a, MetricKey::BlameLines).is_some());
    std::fs::remove_dir_all(r.root.join(".git")).unwrap();
    let s = hist(&r.root, &mut store, 1, BlameMode::Off);
    assert_eq!(s.run, HistoryRun::NoGit);
    for key in [
        MetricKey::CommitCount,
        MetricKey::LastCommitTime,
        MetricKey::AuthorCount,
        MetricKey::BlameLines,
        MetricKey::TopAuthorLines,
    ] {
        assert!(store.metrics(key).unwrap().is_empty(), "{key:?}");
    }
}

#[test]
fn a_new_file_set_is_not_up_to_date() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    hist(&r.root, &mut store, 1, BlameMode::Off);
    store
        .write(|w| w.set_meta(meta_key::HISTORY_FILES, "1"))
        .unwrap();
    let s = hist(&r.root, &mut store, 1, BlameMode::Off);
    assert_eq!(s.run, HistoryRun::Incremental);
}
