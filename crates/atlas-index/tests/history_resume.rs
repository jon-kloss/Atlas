//! A history run after new commits diffs only those commits and leaves the
//! same tables as one full run (story #613). Repositories are built in a
//! temporary folder with made-up authors under example.invalid; nothing here
//! prints author data unless an assertion fails. Tests that need the `git`
//! binary print a reason and return when it is missing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use atlas_core::{EdgeKind, MetricKey, NodeId, NodeKind};
use atlas_graph::Store;
use atlas_graph::schema::meta_key;
use atlas_index::{
    BlameMode, HistoryOptions, HistoryRun, HistorySummary, IndexOptions, index_cold, index_history,
};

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

/// `git` as `who` at day `day` after `T0`.
fn git_as(dir: &Path, who: &str, day: i64, args: &[&str]) -> String {
    let date = format!("@{} +0000", T0 + day * DAY);
    let email = format!("{}@example.invalid", who.to_lowercase());
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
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
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn commit(root: &Path, who: &str, day: i64, msg: &str) {
    git_as(root, who, day, &["add", "-A"]);
    git_as(root, who, day, &["commit", "-q", "-m", msg]);
}

/// Pairs that change together, a rename, and three authors.
fn build(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    git_as(root, "Ann", 0, &["init", "-q"]);
    put(root, "src/d.rs", "fn d() {}\n");
    commit(root, "Ann", 0, "d");
    git_as(root, "Ann", 1, &["mv", "src/d.rs", "src/e.rs"]);
    commit(root, "Bo", 1, "rename");
    for i in 0..6 {
        put(root, "src/a.rs", &format!("fn a() {{ {i} }}\n"));
        put(
            root,
            "src/b.rs",
            &format!("fn b() {{ {i} }}\nfn b2() {{}}\n"),
        );
        commit(root, if i % 2 == 0 { "Ann" } else { "Cy" }, 2 + i, "ab");
    }
    for i in 0..3 {
        put(root, "src/c.rs", &format!("fn c() {{ {i} }}\n"));
        put(root, "src/e.rs", &format!("fn e() {{ {i} }}\n"));
        commit(root, "Bo", 10 + i, "ce");
    }
}

/// New commits that reach back into stored history: a rename of a file
/// with history, two more shared commits for `c.rs` and `e.rs` (a new pair),
/// a side branch with older commit times merged in, a new author, a new
/// file, and with `mailmap` a `.mailmap` that folds one author into
/// another, which changes the author of stored rows.
fn add_commits(root: &Path, mailmap: bool) {
    git_as(root, "Ann", 20, &["mv", "src/e.rs", "src/f.rs"]);
    commit(root, "Ann", 20, "rename e");
    for i in 0..2 {
        put(root, "src/c.rs", &format!("fn c() {{ 1{i} }}\n"));
        put(root, "src/f.rs", &format!("fn f() {{ 1{i} }}\n"));
        commit(root, "Dee", 21 + i, "cf");
    }
    git_as(root, "Ann", 23, &["checkout", "-q", "-b", "side", "HEAD~3"]);
    put(root, "src/side.rs", "fn side() {}\n");
    put(root, "src/a.rs", "fn a() { 50 }\n");
    commit(root, "Cy", 15, "side");
    git_as(root, "Ann", 24, &["checkout", "-q", "main"]);
    git_as(
        root,
        "Ann",
        24,
        &["merge", "-q", "--no-ff", "-m", "merge side", "side"],
    );
    if mailmap {
        put(root, ".mailmap", "Ann <cy@example.invalid>\n");
    }
    put(root, "src/new.rs", "fn new() {}\n");
    commit(root, "Ann", 25, "new");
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

fn index(root: &Path, store: &mut Store) {
    index_cold(
        &IndexOptions {
            threads: 2,
            ..IndexOptions::new(root)
        },
        store,
        &|_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
}

fn cold(root: &Path) -> Store {
    let mut store = Store::in_memory().unwrap();
    index(root, &mut store);
    store
}

fn hist(root: &Path, store: &mut Store, blame: BlameMode) -> HistorySummary {
    index_history(
        root,
        &HistoryOptions { threads: 2, blame },
        store,
        &|_| {},
        &AtomicBool::new(false),
    )
    .unwrap()
}

fn non_merge_commits(root: &Path) -> u64 {
    git_as(
        root,
        "Ann",
        0,
        &["rev-list", "--count", "--no-merges", "HEAD"],
    )
    .parse()
    .unwrap()
}

fn diff_rows(store: &Store) -> u64 {
    store.history_diffs().unwrap().len() as u64
}

/// The stored history as text, file ids as paths and author ids as the
/// author's place in name order, so stores compare across runs.
fn tables(store: &Store) -> BTreeMap<&'static str, Vec<String>> {
    let mut paths: BTreeMap<NodeId, String> = BTreeMap::new();
    store
        .for_each_node(&[NodeKind::File], |n| {
            paths.insert(
                n.id,
                String::from_utf8_lossy(n.path.as_bytes()).into_owned(),
            );
        })
        .unwrap();
    // Authors named by history or blame rows, in name order. An author no row names any more
    // stays in the table after an ancestor move (ids are kept, story #314),
    // so the table itself is not compared.
    let mut named = std::collections::HashSet::new();
    store
        .for_each_history(|r| {
            named.insert(r.author);
        })
        .unwrap();
    for f in store.blamed_files().unwrap() {
        named.extend(store.blame_of(f).unwrap().into_iter().map(|(a, _)| a));
    }
    let mut authors: Vec<_> = store
        .authors()
        .unwrap()
        .into_iter()
        .filter(|a| named.contains(&a.id))
        .collect();
    authors.sort_by(|a, b| (&a.name, &a.email).cmp(&(&b.name, &b.email)));
    let rank: BTreeMap<u32, usize> = authors.iter().enumerate().map(|(i, a)| (a.id, i)).collect();
    let mut out = BTreeMap::new();
    let mut rows = Vec::new();
    store
        .for_each_history(|r| {
            rows.push(format!(
                "{} {} a{} +{} -{}",
                paths[&r.file], r.commit_time, rank[&r.author], r.added, r.removed
            ));
        })
        .unwrap();
    rows.sort();
    out.insert("history", rows);
    let mut blame = Vec::new();
    for f in store.blamed_files().unwrap() {
        for (a, n) in store.blame_of(f).unwrap() {
            blame.push(format!("{} a{} {n}", paths[&f], rank[&a]));
        }
    }
    blame.sort();
    out.insert("blame", blame);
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
    out.insert("metric", metrics);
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
    out.insert("changes_with", edges);
    let mut meta = Vec::new();
    for k in [
        meta_key::HISTORY_STATE,
        meta_key::HISTORY_HEAD,
        meta_key::HISTORY_COMPLETE,
        meta_key::HISTORY_OLDEST_TIME,
        meta_key::BLAME_COMPLETE,
    ] {
        meta.push(format!("{k}={:?}", store.meta(k).unwrap()));
    }
    out.insert("meta", meta);
    let mut diffs: Vec<String> = store
        .history_diffs()
        .unwrap()
        .into_iter()
        .map(|(id, p)| format!("{id:02x?} {p:02x?}"))
        .collect();
    diffs.sort();
    out.insert("history_diff", diffs);
    out
}

/// One full run on a fresh store at the current `HEAD`.
fn full(root: &Path, blame: BlameMode) -> BTreeMap<&'static str, Vec<String>> {
    let mut store = cold(root);
    let s = hist(root, &mut store, blame);
    assert_eq!(s.run, HistoryRun::Full);
    assert_eq!(s.reused, 0);
    tables(&store)
}

#[test]
fn new_commits_are_the_only_ones_diffed_and_the_result_equals_a_full_run() {
    need_git!();
    // Blame is left out with the `.mailmap` change: blame of files no new
    // commit touched is kept as it was (story #314), so a new `.mailmap`
    // does not reach it.
    for (blame, mailmap) in [(BlameMode::Off, true), (BlameMode::All, false)] {
        let r = repo();
        let mut store = cold(&r.root);
        let first = hist(&r.root, &mut store, blame);
        let before = non_merge_commits(&r.root);
        assert_eq!((first.commits, first.reused), (before, 0));
        assert_eq!(diff_rows(&store), before);

        add_commits(&r.root, mailmap);
        let after = non_merge_commits(&r.root);
        assert_eq!(after, before + 5);
        index(&r.root, &mut store);
        let s = hist(&r.root, &mut store, blame);
        assert_eq!(s.run, HistoryRun::Incremental);
        assert_eq!(s.commits, after);
        assert_eq!(s.reused, before, "only the new commits are diffed");
        assert_eq!(diff_rows(&store), after);
        assert_eq!(tables(&store), full(&r.root, blame));

        // The rename reached back into stored history.
        let t = tables(&store);
        assert!(
            t["history"]
                .iter()
                .any(|r| r.starts_with("src/f.rs 1700086400 "))
        );
        assert!(
            t["changes_with"]
                .iter()
                .any(|e| e.starts_with("src/c.rs src/f.rs "))
        );
    }
}

#[test]
fn a_rewritten_history_falls_back_to_a_full_run_and_drops_unreachable_diffs() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    hist(&r.root, &mut store, BlameMode::All);
    let before = non_merge_commits(&r.root);
    // Drop the last two commits and make two others: the stored head is no
    // longer an ancestor of HEAD.
    git_as(&r.root, "Ann", 30, &["reset", "-q", "--hard", "HEAD~2"]);
    put(&r.root, "src/c.rs", "fn c() { 7 }\n");
    commit(&r.root, "Ann", 30, "c");
    put(&r.root, "src/a.rs", "fn a() { 7 }\n");
    commit(&r.root, "Bo", 31, "a");
    index(&r.root, &mut store);
    let s = hist(&r.root, &mut store, BlameMode::All);
    assert_eq!(s.run, HistoryRun::Full);
    assert_eq!(s.commits, before);
    assert_eq!(s.reused, before - 2);
    assert_eq!(diff_rows(&store), before);
    assert_eq!(tables(&store), full(&r.root, BlameMode::All));
}

#[test]
fn lost_or_damaged_diffs_are_diffed_again() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    hist(&r.root, &mut store, BlameMode::Off);
    add_commits(&r.root, true);
    index(&r.root, &mut store);
    let want = full(&r.root, BlameMode::Off);
    let total = non_merge_commits(&r.root);

    // Damaged payloads: nothing reused, the same result.
    store
        .raw_connection()
        .execute("UPDATE history_diff SET payload = x'0102'", [])
        .unwrap();
    let s = hist(&r.root, &mut store, BlameMode::Off);
    assert_eq!((s.commits, s.reused), (total, 0));
    assert_eq!(tables(&store), want);

    // A store without the table, as one made before it existed.
    let mut store = cold(&r.root);
    hist(&r.root, &mut store, BlameMode::Off);
    store
        .raw_connection()
        .execute("DROP TABLE history_diff", [])
        .unwrap();
    git_as(
        &r.root,
        "Ann",
        40,
        &["commit", "-q", "--allow-empty", "-m", "e"],
    );
    let s = hist(&r.root, &mut store, BlameMode::Off);
    assert_eq!(s.reused, 0);
    assert_eq!(diff_rows(&store), non_merge_commits(&r.root));
    assert_eq!(tables(&store), full(&r.root, BlameMode::Off));
}

#[test]
fn losing_git_clears_the_stored_diffs() {
    need_git!();
    let r = repo();
    let mut store = cold(&r.root);
    hist(&r.root, &mut store, BlameMode::Off);
    assert!(diff_rows(&store) > 0);
    std::fs::remove_dir_all(r.root.join(".git")).unwrap();
    let s = hist(&r.root, &mut store, BlameMode::Off);
    assert_eq!(s.run, HistoryRun::NoGit);
    assert_eq!(diff_rows(&store), 0);
}
