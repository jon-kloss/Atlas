//! Incremental updates (story #82): scripted sequences against temporary
//! repositories, each step checked against the cold index.
//!
//! The reference for a step is [`index_cold`] run on a copy of the session's
//! store taken just before the step: the same starting state, the same tree.
//! Ids are kept across renames, so a cold index into an empty store would
//! differ by design; this compares the incremental path with the full one.
//! Tests that need git print a reason and return when it is missing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use atlas_core::{MetricKey, NodeId, NodeKind, RepoPath};
use atlas_graph::{Graph, Load, Store};
use atlas_index::{
    GraphChange, IndexEvent, IndexOptions, IndexSession, LinkOptions, SessionOptions, dump_string,
    index_cold, index_links,
};
use atlas_walk::ChangeBatch;

thread_local! {
    /// The scenarios below run a second time with links on (story #306):
    /// sessions keep edges current and every reference is a cold index
    /// followed by the resolve stage.
    static LINKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn links_on() -> bool {
    LINKS.with(|l| l.get())
}

/// Run `f` with links on.
fn with_links(f: fn()) {
    LINKS.with(|l| l.set(true));
    f();
}

const T0: i64 = 1_700_000_000;
const DAY: i64 = 86_400;

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn git_at(dir: &Path, secs: i64, args: &[&str]) -> String {
    let date = format!("@{secs} +0000");
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.com",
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
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn rp(s: &str) -> RepoPath {
    RepoPath::try_from(s).unwrap()
}

fn rps(v: &[&str]) -> Vec<RepoPath> {
    let mut v: Vec<RepoPath> = v.iter().map(|s| rp(s)).collect();
    v.sort();
    v
}

/// A small repository: a Rust unit, a Python unit, loose files.
fn fixture(root: &Path) {
    put(root, "README.md", "# demo\n");
    put(
        root,
        "core/Cargo.toml",
        "[package]\nname = \"core\"\nversion = \"0.1.0\"\n",
    );
    put(
        root,
        "core/src/lib.rs",
        "pub struct Shape;\n\nimpl Shape {\n    pub fn area(&self) -> f64 {\n        1.0\n    }\n}\n\npub fn helper() -> u32 {\n    2\n}\n",
    );
    put(
        root,
        "core/src/util.rs",
        "pub fn one() -> u32 {\n    1\n}\n\npub fn two() -> u32 {\n    2\n}\n",
    );
    put(
        root,
        "tools/pyproject.toml",
        "[project]\nname = \"tools\"\n",
    );
    put(
        root,
        "tools/main.py",
        "def run():\n    return 1\n\nclass Runner:\n    def go(self):\n        pass\n",
    );
    put(root, "web/app.ts", "export function start(): void {}\n");
    put(root, "web/gen/out.ts", "export const x = 1;\n");
}

struct Repo {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    cache: PathBuf,
    scratch: PathBuf,
}

fn repo(with_git: bool) -> Repo {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    fixture(&root);
    if with_git {
        git_at(&root, T0, &["init", "-q"]);
        git_at(&root, T0, &["add", "-A"]);
        git_at(&root, T0, &["commit", "-q", "-m", "one"]);
    }
    let cache = tmp.path().join("cache");
    let scratch = tmp.path().join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    Repo {
        _tmp: tmp,
        root,
        cache,
        scratch,
    }
}

fn open(r: &Repo) -> IndexSession {
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(r.cache.clone()),
        watch: false,
        links: links_on(),
        // Story #410: with links, compare every resolve on the kept
        // resolver state with a fresh build.
        link_check: links_on(),
        ..SessionOptions::new(&r.root)
    };
    let s = IndexSession::open(&opts, Box::new(|_| {})).expect("open");
    s.wait_for_history();
    s.wait_for_links();
    s
}

/// The dump, and with links on the name index too (the dump leaves it out).
fn full_dump(st: &Store) -> String {
    let mut d = dump_string(st).unwrap();
    if links_on() {
        // `links_version` counts link writes, which differ between the two
        // paths; the links themselves are compared.
        d = d
            .lines()
            .filter(|l| !l.starts_with("meta links_version "))
            .map(|l| format!("{l}\n"))
            .collect();
        let mut q = st
            .raw_connection()
            .prepare(
                "SELECT r.name, coalesce(n.hash, -1) FROM ref_name r \
                 LEFT JOIN node n ON n.id = r.file ORDER BY r.name, n.hash",
            )
            .unwrap();
        let rows = q
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
            .unwrap();
        for r in rows {
            let (n, f) = r.unwrap();
            d.push_str(&format!("ref_name {n:x} {f:x}\n"));
        }
    }
    d
}

/// A cold index into `store`, then with links on the resolve stage.
fn cold_into(store: &mut Store, root: &Path) {
    let opts = IndexOptions {
        threads: 2,
        refs: links_on(),
        ..IndexOptions::new(root)
    };
    index_cold(&opts, store, &|_| {}, &AtomicBool::new(false)).unwrap();
    if links_on() {
        let lo = LinkOptions {
            threads: 2,
            // The session never measures (story #312): incremental link
            // updates leave measures to the next full run.
            measure: false,
            ..LinkOptions::new()
        };
        index_links(&lo, store, &|_| {}, &AtomicBool::new(false)).unwrap();
    }
}

fn session_dump(s: &IndexSession) -> String {
    s.with_store(full_dump).unwrap()
}

/// A copy of the session's store as it is now.
fn snapshot(s: &IndexSession, dir: &Path) -> PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = dir.join(format!("snap-{n}.sqlite"));
    let text = p.to_string_lossy().into_owned();
    s.with_store(|st| {
        st.raw_connection()
            .execute("VACUUM INTO ?1", [text.as_str()])
            .unwrap()
    })
    .unwrap();
    p
}

fn cold_dump_from(snap: &Path, root: &Path) -> String {
    let mut store = Store::open(snap).unwrap();
    cold_into(&mut store, root);
    full_dump(&store)
}

fn assert_same(got: &str, want: &str, what: &str) {
    if got != want {
        let g: BTreeSet<&str> = got.lines().collect();
        let w: BTreeSet<&str> = want.lines().collect();
        let mut msg = String::new();
        for l in w.difference(&g) {
            msg.push_str(&format!("- {l}\n"));
        }
        for l in g.difference(&w) {
            msg.push_str(&format!("+ {l}\n"));
        }
        panic!(
            "{what}: incremental dump differs from the cold index (- cold, + incremental):\n{msg}"
        );
    }
}

/// The in-memory graph agrees with one loaded from the store.
fn assert_graph_matches_store(s: &IndexSession) {
    type Row = (
        Option<NodeId>,
        NodeKind,
        Vec<u8>,
        String,
        u32,
        Option<u64>,
        Option<u64>,
    );
    let summary = |g: &Graph| -> BTreeMap<NodeId, Row> {
        g.nodes()
            .filter(|&n| g.is_live(n))
            .map(|n| {
                let m = |k| g.metric(k, n).map(f64::to_bits);
                (
                    g.id(n),
                    (
                        g.parent(n).map(|p| g.id(p)),
                        g.kind(n),
                        g.path(n).to_vec(),
                        g.name(n).to_string(),
                        g.flags(n).bits(),
                        m(MetricKey::Loc),
                        m(MetricKey::FirstCommitTime),
                    ),
                )
            })
            .collect()
    };
    let fresh = s
        .with_store(|st| {
            let mut g = Graph::load(st, Load::Structure).unwrap();
            if links_on() {
                g.load_edges(st).unwrap();
            }
            g
        })
        .unwrap();
    let live = s.graph().read().unwrap();
    assert_eq!(summary(&live), summary(&fresh), "in-memory graph");
    if links_on() {
        assert_eq!(edges_of(&live), edges_of(&fresh), "in-memory edges");
        assert!(edges_of(&live).len() == edges_of(&fresh).len());
    }
}

type EdgeKey = (NodeId, NodeId, u8, u8, u32);

/// Every edge of the in-memory graph between live nodes, by id.
fn edges_of(g: &Graph) -> BTreeSet<EdgeKey> {
    let mut out = BTreeSet::new();
    for n in g.nodes().filter(|&n| g.is_live(n)) {
        for i in g.out.row(n) {
            let d = g.out.target[i];
            if g.is_live(d) {
                out.insert((
                    g.id(n),
                    g.id(d),
                    g.out.kind[i].value(),
                    g.out.confidence[i].value(),
                    g.out.count[i],
                ));
            }
        }
    }
    out
}

/// Apply `batch`, wait for history, and compare with the cold index run
/// on the store as it was before.
fn step(s: &mut IndexSession, r: &Repo, batch: ChangeBatch, what: &str) -> GraphChange {
    let snap = snapshot(s, &r.scratch);
    let change = s.apply_batch(batch).expect(what);
    s.wait_for_history();
    s.wait_for_links();
    let want = cold_dump_from(&snap, &r.root);
    assert_same(&session_dump(s), &want, what);
    assert_graph_matches_store(s);
    change
}

/// [`step`] for an edit, add or delete in a history with no rename: the
/// dump must also equal a cold index into an empty store, byte for byte.
fn step_fresh(s: &mut IndexSession, r: &Repo, batch: ChangeBatch, what: &str) -> GraphChange {
    let c = step(s, r, batch, what);
    let mut empty = Store::in_memory().unwrap();
    cold_into(&mut empty, &r.root);
    assert_same(
        &session_dump(s),
        &full_dump(&empty),
        &format!("{what} (empty store)"),
    );
    c
}

fn changed(paths: &[&str]) -> ChangeBatch {
    ChangeBatch {
        changed: rps(paths),
        ..ChangeBatch::default()
    }
}

fn file_id(s: &IndexSession, path: &str) -> Option<NodeId> {
    s.with_store(|st| {
        st.node_by_path(&rp(path), NodeKind::File)
            .unwrap()
            .map(|n| n.id)
    })
    .unwrap()
}

fn symbol_ids(s: &IndexSession, file: NodeId) -> BTreeMap<String, NodeId> {
    s.with_store(|st| {
        st.symbols_of(file)
            .unwrap()
            .into_iter()
            .map(|n| (n.name, n.id))
            .collect()
    })
    .unwrap()
}

#[test]
fn catch_deletion_replaces_evidence_even_when_symbol_rows_match() {
    use atlas_core::failure::ErrorKind::*;

    let r = repo(false);
    let path = "web/app.ts";
    let handled = "function load() { try { throw bad; } catch (e) { recover(e); } }";
    put(&r.root, path, handled);
    let mut s = open(&r);
    let file = file_id(&s, path).unwrap();
    let symbol = symbol_ids(&s, file)["load"];
    let read = |session: &IndexSession| {
        session
            .with_store(|st| st.error_facts(file).unwrap())
            .unwrap()
    };
    let before = read(&s);
    assert_eq!(before.len(), 2);
    assert_eq!(before[0].kind, Throw);
    assert_eq!(before[0].handler, Some(before[1].site));
    assert_eq!(before[1].kind, Catch);
    assert!(before.iter().all(|f| f.symbol == Some(symbol)));

    put(&r.root, path, "function load() { throw bad; }");
    let change = step_fresh(&mut s, &r, changed(&[path]), "remove catch");
    assert!(change.symbols_changed.is_empty());
    let after = read(&s);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].kind, Throw);
    assert_eq!(after[0].handler, None);
    assert_eq!(after[0].symbol, Some(symbol));

    put(&r.root, path, handled);
    step_fresh(&mut s, &r, changed(&[path]), "restore cached catch");
    assert_eq!(s.last_stats().cache_hits, 1);
    assert_eq!(read(&s), before);
    put(&r.root, path, "function load() { return 0; }");
    step_fresh(&mut s, &r, changed(&[path]), "remove all evidence");
    assert!(read(&s).is_empty());
}

#[test]
fn opening_an_indexed_repository_changes_nothing() {
    let r = repo(false);
    let s = open(&r);
    let before = session_dump(&s);
    drop(s);
    let s = open(&r);
    assert_eq!(s.last_stats().cache_misses, 0);
    assert_eq!(s.last_stats().rows_changed, 0);
    assert_same(&session_dump(&s), &before, "reopen");
}

#[test]
fn saving_one_file_rewrites_only_that_file() {
    let r = repo(false);
    let mut s = open(&r);
    let lib = file_id(&s, "core/src/lib.rs").unwrap();
    let util = file_id(&s, "core/src/util.rs").unwrap();
    let util_syms = symbol_ids(&s, util);
    let lib_syms = symbol_ids(&s, lib);
    put(
        &r.root,
        "core/src/lib.rs",
        "pub struct Shape;\n\nimpl Shape {\n    pub fn area(&self) -> f64 {\n        1.0\n    }\n}\n\npub fn helper() -> u32 {\n    2\n}\n\npub fn added() {}\n",
    );
    let c = step(&mut s, &r, changed(&["core/src/lib.rs"]), "save");
    assert_eq!(c.updated, vec![lib]);
    assert_eq!(c.symbols_changed, vec![lib]);
    assert!(c.added.is_empty() && c.removed.is_empty() && c.moved.is_empty());
    assert_eq!(c.size_changed.len(), 1);
    assert_eq!(c.size_changed[0].0, lib);
    let st = s.last_stats();
    assert!(!st.full_walk && !st.restructured);
    assert_eq!((st.files_parsed, st.cache_misses), (1, 1));
    // The file row, its metrics, its symbols (old ones deleted, new ones
    // written) and one cache entry: nothing of any other file.
    let new_syms = symbol_ids(&s, lib);
    let bound = 1 + 12 + 2 * (lib_syms.len() + new_syms.len()) as u64 + 2;
    assert!(
        links_on() || st.rows_changed <= bound,
        "{} rows changed, bound {bound}",
        st.rows_changed
    );
    assert_eq!(symbol_ids(&s, util), util_syms);
    for (name, id) in &lib_syms {
        assert_eq!(new_syms.get(name), Some(id), "{name} kept its id");
    }
    // Saving the same bytes again is free.
    let c = s.apply_batch(changed(&["core/src/lib.rs"])).unwrap();
    assert!(c.is_empty());
    assert_eq!(s.last_stats().files_parsed, 0);
}

#[test]
fn create_delete_rename_and_folder_rename_match_the_cold_index() {
    let r = repo(false);
    let mut s = open(&r);

    put(&r.root, "core/src/new.rs", "pub fn fresh() {}\n");
    let c = step(&mut s, &r, changed(&["core/src/new.rs"]), "create");
    let new_id = file_id(&s, "core/src/new.rs").unwrap();
    assert!(c.added.contains(&new_id));

    std::fs::remove_file(r.root.join("web/app.ts")).unwrap();
    let gone = ChangeBatch {
        removed: rps(&["web/app.ts"]),
        ..ChangeBatch::default()
    };
    let c = step(&mut s, &r, gone, "delete");
    assert_eq!(c.removed.len(), 1);
    assert!(file_id(&s, "web/app.ts").is_none());

    // Plain `mv`: the id and the unchanged symbols' ids are kept.
    let util = file_id(&s, "core/src/util.rs").unwrap();
    let syms = symbol_ids(&s, util);
    std::fs::rename(
        r.root.join("core/src/util.rs"),
        r.root.join("core/src/helpers.rs"),
    )
    .unwrap();
    let mv = ChangeBatch {
        changed: rps(&["core/src/helpers.rs"]),
        removed: rps(&["core/src/util.rs"]),
        ..ChangeBatch::default()
    };
    let c = step(&mut s, &r, mv, "plain mv");
    assert_eq!(file_id(&s, "core/src/helpers.rs"), Some(util));
    assert_eq!(c.moved.len(), 1);
    assert_eq!(c.moved[0].id, util);
    assert_eq!(symbol_ids(&s, util), syms);

    // A folder rename moves the module with its files.
    std::fs::rename(r.root.join("tools"), r.root.join("scripts")).unwrap();
    let folder = ChangeBatch {
        removed: rps(&["tools"]),
        rescan: rps(&["scripts"]),
        ..ChangeBatch::default()
    };
    let c = step(&mut s, &r, folder, "folder rename");
    assert!(c.moved.len() >= 2, "{c:?}");

    // A path that is gone by the time it is read is a removal.
    std::fs::remove_file(r.root.join("README.md")).unwrap();
    step(&mut s, &r, changed(&["README.md"]), "gone before read");
    assert!(file_id(&s, "README.md").is_none());

    // A batch naming a folder that never existed is harmless.
    let c = step(&mut s, &r, changed(&["no/such/file.rs"]), "missing");
    assert!(c.is_empty());
}

#[test]
fn rename_by_git_mv_keeps_the_id() {
    if !git_available() {
        eprintln!("git not found; skipped");
        return;
    }
    let r = repo(true);
    let mut s = open(&r);
    let id = file_id(&s, "tools/main.py").unwrap();
    // Changed in the same commit, so only git can pair the two paths.
    git_at(&r.root, T0 + DAY, &["mv", "tools/main.py", "tools/cli.py"]);
    put(
        &r.root,
        "tools/cli.py",
        "def run():\n    return 2\n\nclass Runner:\n    def go(self):\n        pass\n",
    );
    git_at(&r.root, T0 + DAY, &["add", "-A"]);
    git_at(&r.root, T0 + DAY, &["commit", "-q", "-m", "mv"]);
    let b = ChangeBatch {
        changed: rps(&["tools/cli.py"]),
        removed: rps(&["tools/main.py"]),
        git_changed: true,
        ..ChangeBatch::default()
    };
    let c = step(&mut s, &r, b, "git mv");
    assert_eq!(file_id(&s, "tools/cli.py"), Some(id));
    assert!(c.moved.iter().any(|m| m.id == id));
}

#[test]
fn rule_file_edits_match_the_cold_index() {
    let r = repo(false);
    let mut s = open(&r);
    assert!(file_id(&s, "web/gen/out.ts").is_some());
    // A `.gitignore` that hides a folder.
    put(&r.root, "web/.gitignore", "gen/\n");
    let c = step(&mut s, &r, changed(&["web/.gitignore"]), ".gitignore");
    assert!(file_id(&s, "web/gen/out.ts").is_none());
    assert!(!c.removed.is_empty());
    // And back.
    std::fs::remove_file(r.root.join("web/.gitignore")).unwrap();
    let back = ChangeBatch {
        removed: rps(&["web/.gitignore"]),
        ..ChangeBatch::default()
    };
    step(&mut s, &r, back, ".gitignore removed");
    assert!(file_id(&s, "web/gen/out.ts").is_some());
    // `atlas.toml`: an ignore pattern and a kind override.
    put(
        &r.root,
        ".atlas/atlas.toml",
        "[index]\nignore = [\"*.md\"]\n\n[[kind]]\npath = \"web/**\"\nkind = \"generated\"\n",
    );
    let c = step(&mut s, &r, changed(&[".atlas/atlas.toml"]), "atlas.toml");
    assert!(s.last_stats().full_walk);
    assert!(file_id(&s, "README.md").is_none());
    assert!(!c.updated.is_empty());
    // A manifest edit renames the unit.
    put(
        &r.root,
        "tools/pyproject.toml",
        "[project]\nname = \"renamed\"\n",
    );
    let c = step(&mut s, &r, changed(&["tools/pyproject.toml"]), "manifest");
    assert!(s.last_stats().restructured);
    assert!(!c.updated.is_empty(), "{c:?} {:?}", s.last_stats());
    // A new manifest makes a new unit and moves files under it.
    put(&r.root, "web/package.json", "{\"name\": \"web\"}\n");
    let c = step(&mut s, &r, changed(&["web/package.json"]), "new unit");
    assert!(!c.added.is_empty(), "{c:?} {:?}", s.last_stats());
}

#[test]
fn an_editor_save_in_two_batches_ends_right() {
    let r = repo(false);
    let mut s = open(&r);
    // Truncate, then write: the first batch sees an empty file.
    put(&r.root, "core/src/util.rs", "");
    step(&mut s, &r, changed(&["core/src/util.rs"]), "truncated");
    put(
        &r.root,
        "core/src/util.rs",
        "pub fn one() -> u32 {\n    1\n}\n",
    );
    step(&mut s, &r, changed(&["core/src/util.rs"]), "written");
    // A half-written file parses with errors, then is corrected.
    put(&r.root, "core/src/util.rs", "pub fn one( -> {\n");
    step(&mut s, &r, changed(&["core/src/util.rs"]), "half");
    put(&r.root, "core/src/util.rs", "pub fn one() {}\n");
    step(&mut s, &r, changed(&["core/src/util.rs"]), "fixed");
}

#[cfg(unix)]
#[test]
fn a_change_behind_a_symlink_walks_everything() {
    let r = repo(false);
    std::os::unix::fs::symlink("core/src/util.rs", r.root.join("link.rs")).unwrap();
    let mut s = open(&r);
    put(&r.root, "core/src/util.rs", "pub fn changed() {}\n");
    step(&mut s, &r, changed(&["core/src/util.rs"]), "link target");
    assert!(s.last_stats().full_walk);
    std::os::unix::fs::symlink("web", r.root.join("weblink")).unwrap();
    step(&mut s, &r, changed(&["weblink"]), "new folder link");
    // Files under the link carry the link flag, and the dump matches a cold index.
    put(&r.root, "web/new.ts", "export const n = 1;\n");
    step(
        &mut s,
        &r,
        changed(&["web/new.ts"]),
        "file under a folder link",
    );
    // A link to a file that is not parsed: its sizes follow the target.
    put(&r.root, "notes.md", "a\n");
    std::os::unix::fs::symlink("notes.md", r.root.join("link.md")).unwrap();
    step(&mut s, &r, changed(&["notes.md", "link.md"]), "doc link");
    put(&r.root, "notes.md", &"line\n".repeat(500));
    step(&mut s, &r, changed(&["notes.md"]), "doc link target grows");
}

/// A ref that moves while `HEAD` stays (a fetch) starts no history walk.
#[test]
fn a_ref_change_without_a_head_move_starts_no_history_walk() {
    if !git_available() {
        eprintln!("git not found; skipped");
        return;
    }
    let r = repo(true);
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(r.cache.clone()),
        watch: false,
        ..SessionOptions::new(&r.root)
    };
    let mut s = IndexSession::open(
        &opts,
        Box::new(move |e| {
            if matches!(e, IndexEvent::OrderReady { .. }) {
                let _ = tx.lock().unwrap().send(());
            }
        }),
    )
    .unwrap();
    s.wait_for_history();
    while rx.try_recv().is_ok() {}
    git_at(&r.root, T0, &["branch", "side"]);
    let c = s
        .apply_batch(ChangeBatch {
            git_changed: true,
            ..ChangeBatch::default()
        })
        .unwrap();
    s.wait_for_history();
    assert!(c.is_empty());
    assert!(rx.try_recv().is_err(), "a history walk ran");
}

/// Builds a repository of `files` small Rust files on `main`, and a branch
/// `other` that differs in `diff` of them (modified, added and deleted).
fn branch_repo(files: usize, diff: usize) -> Repo {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    for i in 0..files {
        put(
            &root,
            &format!("src/m{}/f{i}.rs", i % 20),
            &format!("pub fn f{i}() -> u32 {{\n    {i}\n}}\n\npub struct S{i};\n"),
        );
    }
    put(&root, "Cargo.toml", "[package]\nname = \"gen\"\n");
    git_at(&root, T0, &["init", "-q"]);
    git_at(&root, T0, &["add", "-A"]);
    git_at(&root, T0, &["commit", "-q", "-m", "main"]);
    git_at(&root, T0, &["checkout", "-q", "-b", "other"]);
    let (modify, add, del) = (diff * 6 / 10, diff * 2 / 10, diff - diff * 8 / 10);
    for i in 0..modify {
        put(
            &root,
            &format!("src/m{}/f{i}.rs", i % 20),
            &format!(
                "pub fn f{i}() -> u32 {{\n    {}\n}}\n\npub fn g{i}() {{}}\n",
                i + 1
            ),
        );
    }
    for i in 0..add {
        put(
            &root,
            &format!("src/new{}/n{i}.rs", i % 7),
            &format!("pub fn n{i}() {{}}\n"),
        );
    }
    for i in files - del..files {
        std::fs::remove_file(root.join(format!("src/m{}/f{i}.rs", i % 20))).unwrap();
    }
    git_at(&root, T0 + DAY, &["add", "-A"]);
    git_at(&root, T0 + DAY, &["commit", "-q", "-m", "other"]);
    git_at(&root, T0 + DAY, &["checkout", "-q", "main"]);
    let cache = tmp.path().join("cache");
    let scratch = tmp.path().join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    Repo {
        _tmp: tmp,
        root,
        cache,
        scratch,
    }
}

/// The batch a watcher reports for a checkout: every path that differs,
/// with the git signal.
fn checkout(r: &Repo, branch: &str) -> ChangeBatch {
    let from = git_at(&r.root, T0, &["rev-parse", "HEAD"]);
    git_at(&r.root, T0, &["checkout", "-q", branch]);
    let names = git_at(
        &r.root,
        T0,
        &["diff", "--name-only", "--no-renames", from.trim(), "HEAD"],
    );
    let mut changed = Vec::new();
    let mut removed = Vec::new();
    for n in names.lines() {
        let p = rp(n);
        if r.root.join(n).exists() {
            changed.push(p);
        } else {
            removed.push(p);
        }
    }
    changed.sort();
    removed.sort();
    ChangeBatch {
        changed,
        removed,
        git_changed: true,
        ..ChangeBatch::default()
    }
}

#[test]
fn branch_switch_and_back_matches_and_reparses_nothing_the_second_time() {
    if !git_available() {
        eprintln!("git not found; skipped");
        return;
    }
    let r = branch_repo(2_000, 1_000);
    let mut s = open(&r);
    let b = checkout(&r, "other");
    assert_eq!(b.changed.len() + b.removed.len(), 1_000);
    let t = Instant::now();
    step(&mut s, &r, b, "to other");
    eprintln!(
        "switch to other: {:.0} ms (with the reference check), {:?}",
        t.elapsed().as_secs_f64() * 1e3,
        s.last_stats()
    );
    let first = s.last_stats();
    assert!(first.cache_misses > 0);
    step(&mut s, &r, checkout(&r, "main"), "back to main");
    assert_eq!(s.last_stats().cache_misses, 0, "main parsed again");
    step(&mut s, &r, checkout(&r, "other"), "other again");
    assert_eq!(s.last_stats().cache_misses, 0, "other parsed again");
    assert!(s.last_stats().files_parsed > 0);
    // A root rescan (what a watcher overflow reports) changes nothing.
    let c = step(
        &mut s,
        &r,
        ChangeBatch {
            rescan: vec![RepoPath::root()],
            ..ChangeBatch::default()
        },
        "overflow",
    );
    assert!(c.is_empty());
}

#[test]
fn edits_adds_and_deletes_equal_a_cold_index_into_an_empty_store() {
    let with_git = git_available();
    let r = repo(with_git);
    let mut s = open(&r);
    put(&r.root, "core/src/lib.rs", "pub fn only() {}\n");
    step_fresh(&mut s, &r, changed(&["core/src/lib.rs"]), "edit");
    put(
        &r.root,
        "core/src/more.rs",
        "pub fn more() {}\npub struct M;\n",
    );
    put(&r.root, "docs/guide.md", "# guide\n");
    step_fresh(
        &mut s,
        &r,
        changed(&["core/src/more.rs", "docs/guide.md"]),
        "add",
    );
    std::fs::remove_file(r.root.join("tools/main.py")).unwrap();
    let gone = ChangeBatch {
        removed: rps(&["tools/main.py"]),
        ..ChangeBatch::default()
    };
    step_fresh(&mut s, &r, gone, "delete");
    put(&r.root, "tools/main.py", "def back():\n    pass\n");
    step_fresh(&mut s, &r, changed(&["tools/main.py"]), "re-add");
    std::fs::remove_dir_all(r.root.join("web")).unwrap();
    let gone = ChangeBatch {
        removed: rps(&["web"]),
        ..ChangeBatch::default()
    };
    step_fresh(&mut s, &r, gone, "delete a folder");
    if with_git {
        git_at(&r.root, T0 + DAY, &["add", "-A"]);
        git_at(&r.root, T0 + DAY, &["commit", "-q", "-m", "two"]);
        let b = ChangeBatch {
            git_changed: true,
            ..ChangeBatch::default()
        };
        step_fresh(&mut s, &r, b, "commit");
    }
    random_edits_in(&r, &mut s, 1.0, 0xf2e5, false);
}

/// A second `HEAD` change while the first history walk runs: the newer
/// walk wins and the store ends equal to the cold index.
#[test]
fn a_second_head_change_supersedes_the_first_history_walk() {
    if !git_available() {
        eprintln!("git not found; skipped");
        return;
    }
    let r = branch_repo(600, 300);
    let mut s = open(&r);
    let b1 = checkout(&r, "other");
    s.apply_batch(b1).unwrap();
    // No wait: the walk for `other` may still run.
    let b2 = checkout(&r, "main");
    let c = step(&mut s, &r, b2, "back before history finished");
    assert!(!c.is_empty());
    // The map is usable in between and after.
    assert!(s.graph().read().unwrap().live_count() > 600);
}

/// A seeded generator, so a failing sequence can be replayed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const BODIES: &[&str] = &[
    "pub fn a() {}\n",
    "pub fn a() {}\npub fn b() {}\n",
    "pub struct S;\nimpl S {\n    pub fn m(&self) {}\n}\n",
    "pub fn broken( {\n",
    "",
    "def f():\n    pass\n",
];

/// Bodies with references between files, for the random edits with links
/// on: calls, imports, a module declaration, a base class.
const LINK_BODIES: &[&str] = &[
    "pub fn a() {}\n",
    "pub fn a() { b(); }\npub fn b() {}\n",
    "pub struct S;\nimpl S {\n    pub fn m(&self) { a(); }\n}\n",
    "use crate::util::one;\npub fn b() -> u32 { one() }\n",
    "mod c1;\npub fn one() -> u32 { two() }\n",
    "pub fn two() -> u32 { 2 }\npub fn helper() { S.m(); }\n",
    "pub fn broken( {\n",
    "",
    "def f():\n    pass\n",
    "from main import run\n\ndef f():\n    return run()\n",
    "class Base:\n    def go(self):\n        pass\n\nclass Sub(Base):\n    def x(self):\n        self.go()\n",
    "import c1\n\ndef run():\n    return c1.f()\n",
    "export function start(): void { helper(); }\n",
    "pub struct H {\n    pub s: S,\n}\nimpl H {\n    pub fn k(&self) { self.s.m(); }\n}\n",
    "pub struct S;\nimpl S {\n    pub fn m(&self) {}\n}\npub fn use_h(h: &H) { h.s.m(); }\n",
];

fn bodies() -> &'static [&'static str] {
    if links_on() { LINK_BODIES } else { BODIES }
}

/// One random edit; returns the batch a watcher would report. Without
/// `renames`, files are only written, created and deleted.
fn random_edit(rng: &mut Rng, root: &Path, renames: bool) -> ChangeBatch {
    let mut files: Vec<String> = Vec::new();
    for e in walkdir(root) {
        files.push(e);
    }
    files.sort();
    let dirs = ["core/src", "tools", "web", "web/gen", "extra", "extra/deep"];
    let exts = ["rs", "py", "ts", "md"];
    let mut b = ChangeBatch::default();
    match rng.below(6) {
        0 | 1 if !files.is_empty() => {
            let f = &files[rng.below(files.len())];
            put(root, f, bodies()[rng.below(bodies().len())]);
            b.changed.push(rp(f));
        }
        2 if !files.is_empty() => {
            let f = &files[rng.below(files.len())];
            std::fs::remove_file(root.join(f)).unwrap();
            b.removed.push(rp(f));
        }
        3 if renames && !files.is_empty() => {
            let f = files[rng.below(files.len())].clone();
            let to = format!(
                "{}/r{}.{}",
                dirs[rng.below(dirs.len())],
                rng.below(50),
                exts[rng.below(exts.len())]
            );
            if !root.join(&to).exists() {
                std::fs::create_dir_all(root.join(&to).parent().unwrap()).unwrap();
                std::fs::rename(root.join(&f), root.join(&to)).unwrap();
                b.removed.push(rp(&f));
                b.changed.push(rp(&to));
            }
        }
        4 => {
            let d = dirs[rng.below(dirs.len())];
            if root.join(d).is_dir() && rng.below(3) == 0 && d.starts_with("extra") {
                std::fs::remove_dir_all(root.join(d)).unwrap();
                b.removed.push(rp(d));
            }
        }
        _ => {
            let to = format!(
                "{}/c{}.{}",
                dirs[rng.below(dirs.len())],
                rng.below(50),
                exts[rng.below(exts.len())]
            );
            put(root, &to, bodies()[rng.below(bodies().len())]);
            b.changed.push(rp(&to));
        }
    }
    b.changed.sort();
    b.removed.sort();
    b
}

fn walkdir(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        for e in std::fs::read_dir(root.join(&rel)).unwrap() {
            let e = e.unwrap();
            let r = rel.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                if e.file_name() != ".git" {
                    stack.push(r);
                }
            } else {
                out.push(r.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out
}

fn random_edits(secs: f64, seed: u64) {
    let r = repo(false);
    let mut s = open(&r);
    random_edits_in(&r, &mut s, secs, seed, true);
}

/// Random edits for `secs` (at least 30). Without `renames`, each step is
/// also compared with a cold index into an empty store.
fn random_edits_in(r: &Repo, s: &mut IndexSession, secs: f64, seed: u64, renames: bool) {
    let mut rng = Rng(seed);
    let start = Instant::now();
    let mut n = 0;
    while start.elapsed().as_secs_f64() < secs || n < 30 {
        let b = random_edit(&mut rng, &r.root, renames);
        if b.is_empty() {
            continue;
        }
        n += 1;
        let what = format!("seed {seed}, edit {n}");
        if renames {
            step(s, r, b, &what);
        } else {
            step_fresh(s, r, b, &what);
        }
    }
    eprintln!("{n} random edits, seed {seed}");
}

#[test]
fn random_edits_match_the_cold_index() {
    random_edits(2.0, 0x5eed);
}

/// Ten minutes of random edits (`ATLAS_RANDOM_SECS` to change).
#[test]
#[ignore]
fn random_edits_ten_minutes() {
    let secs = std::env::var("ATLAS_RANDOM_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(600.0);
    random_edits(secs, 0xa71a5);
}

/// Saving a file with functions stores their complexity, and the update
/// applies to the in-memory graph without the full reload that a refused
/// change falls back to (the graph value is the same allocation).
#[test]
fn saving_a_file_with_functions_does_not_reload_the_graph() {
    let r = repo(false);
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(r.cache.clone()),
        ..SessionOptions::new(&r.root)
    };
    let mut s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    let before = std::sync::Arc::as_ptr(&s.graph().read().unwrap());
    put(
        &r.root,
        "core/src/util.rs",
        "pub fn a(x: bool) -> u8 { if x { 1 } else { 0 } }\n",
    );
    s.apply_batch(changed(&["core/src/util.rs"])).unwrap();
    let after = std::sync::Arc::as_ptr(&s.graph().read().unwrap());
    assert_eq!(before, after, "the graph was reloaded");
    s.shutdown();
}

/// The watcher path end to end: a save on disk yields one `Changed`
/// naming that file.
#[test]
fn a_save_on_disk_reaches_listeners() {
    let r = repo(false);
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(r.cache.clone()),
        ..SessionOptions::new(&r.root)
    };
    let s = IndexSession::open(
        &opts,
        Box::new(move |e| {
            if let IndexEvent::Changed(c) = e {
                let _ = tx.lock().unwrap().send(c);
            }
        }),
    )
    .unwrap();
    let id = file_id(&s, "core/src/util.rs").unwrap();
    // Give the backend a moment to set up its watches.
    std::thread::sleep(Duration::from_millis(300));
    put(&r.root, "core/src/util.rs", "pub fn saved() {}\n");
    let c = rx
        .recv_timeout(Duration::from_secs(20))
        .expect("a Changed event");
    assert!(c.names(id), "{c:?}");
    assert_eq!(c.updated, vec![id]);
    s.shutdown();
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i]
}

/// Measurement, not a gate (run by hand): file write to `Changed` for a
/// 300-line file, 200 saves; then the 1,000-file branch switch.
#[test]
#[ignore]
fn measure_save_and_branch_switch() {
    let r = repo(false);
    let body = |k: usize| -> String {
        (0..100)
            .map(|i| format!("pub fn f{i}() -> u32 {{\n    {}\n}}\n", i + k))
            .collect()
    };
    put(&r.root, "core/src/big.rs", &body(0));
    let (tx, rx) = mpsc::channel::<Instant>();
    let tx = std::sync::Mutex::new(tx);
    let opts = SessionOptions {
        cache_root: Some(r.cache.clone()),
        ..SessionOptions::new(&r.root)
    };
    let s = IndexSession::open(
        &opts,
        Box::new(move |e| {
            if matches!(e, IndexEvent::Changed(_)) {
                let _ = tx.lock().unwrap().send(Instant::now());
            }
        }),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    while rx.try_recv().is_ok() {}
    let mut times = Vec::new();
    for k in 1..=200 {
        let text = body(k);
        assert_eq!(text.lines().count(), 300);
        let t = Instant::now();
        std::fs::write(r.root.join("core/src/big.rs"), text).unwrap();
        let at = rx.recv_timeout(Duration::from_secs(10)).expect("Changed");
        times.push(at.duration_since(t).as_secs_f64() * 1e3);
        std::thread::sleep(Duration::from_millis(120));
        while rx.try_recv().is_ok() {}
    }
    s.shutdown();
    times.sort_by(f64::total_cmp);
    eprintln!(
        "save to Changed, 300-line file, 200 saves: median {:.1} ms, p95 {:.1} ms, max {:.1} ms",
        percentile(&times, 0.5),
        percentile(&times, 0.95),
        times[times.len() - 1]
    );

    if !git_available() {
        eprintln!("git not found; branch switch skipped");
        return;
    }
    let r = branch_repo(5_000, 1_000);
    let mut s = open(&r);
    for (branch, round) in [("other", 1), ("main", 1), ("other", 2), ("main", 2)] {
        let b = checkout(&r, branch);
        let t = Instant::now();
        s.apply_batch(b).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let st = s.last_stats();
        let t = Instant::now();
        s.wait_for_history();
        eprintln!(
            "switch to {branch} (visit {round}), 1,000 files of 5,000: {ms:.0} ms to Changed \
             (parsed {}, cache misses {}), then history {:.0} ms",
            st.files_parsed,
            st.cache_misses,
            t.elapsed().as_secs_f64() * 1e3
        );
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// The committed fixture repository of the golden snapshots (#85): units
/// nested in units, a generated file, a broken file and an `atlas.toml`.
#[test]
fn the_golden_fixture_repository_follows_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("fixture-repo");
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/fixture-repo"),
        &root,
    );
    let scratch = tmp.path().join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    let r = Repo {
        root,
        cache: tmp.path().join("cache"),
        scratch,
        _tmp: tmp,
    };
    let mut s = open(&r);
    put(
        &r.root,
        "core/src/lib.rs",
        "pub fn replaced() -> u8 {\n    1\n}\n",
    );
    step_fresh(&mut s, &r, changed(&["core/src/lib.rs"]), "edit");
    put(&r.root, "tools/tools/broken.py", "def fixed():\n    pass\n");
    step_fresh(
        &mut s,
        &r,
        changed(&["tools/tools/broken.py"]),
        "fix broken",
    );
    put(
        &r.root,
        "web/plugins/extra/more.js",
        "export function more() {}\n",
    );
    step_fresh(&mut s, &r, changed(&["web/plugins/extra/more.js"]), "add");
    std::fs::remove_file(r.root.join("web/src/generated/api.ts")).unwrap();
    let gone = ChangeBatch {
        removed: rps(&["web/src/generated/api.ts"]),
        ..ChangeBatch::default()
    };
    step_fresh(&mut s, &r, gone, "delete generated");
    std::fs::rename(r.root.join("web/plugins"), r.root.join("web/addons")).unwrap();
    let mv = ChangeBatch {
        removed: rps(&["web/plugins"]),
        rescan: rps(&["web/addons"]),
        ..ChangeBatch::default()
    };
    step(&mut s, &r, mv, "rename a folder holding a unit");
}

#[test]
fn every_update_ends_with_updated_even_when_nothing_changed() {
    let r = repo(false);
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(r.cache.clone()),
        watch: false,
        ..SessionOptions::new(&r.root)
    };
    let mut s = IndexSession::open(
        &opts,
        Box::new(move |e| {
            let name = match e {
                IndexEvent::Updating { .. } => "updating",
                IndexEvent::Changed(_) => "changed",
                IndexEvent::Updated => "updated",
                _ => return,
            };
            let _ = tx.lock().unwrap().send(name);
        }),
    )
    .unwrap();
    s.wait_for_history();
    let seen = |rx: &mpsc::Receiver<&'static str>| -> Vec<&'static str> { rx.try_iter().collect() };
    // The catch-up update while opening.
    assert_eq!(seen(&rx).last(), Some(&"updated"));
    // Nothing changed on disk: no `Changed`, but the update still ends.
    s.apply_batch(changed(&["core/src/util.rs"])).unwrap();
    assert_eq!(seen(&rx), vec!["updating", "updated"]);
    put(&r.root, "core/src/util.rs", "pub fn other() {}\n");
    s.apply_batch(changed(&["core/src/util.rs"])).unwrap();
    assert_eq!(seen(&rx), vec!["updating", "changed", "updated"]);
    s.shutdown();
}

#[test]
fn a_snapshot_keeps_its_graph_while_updates_go_on() {
    let r = repo(false);
    let mut s = open(&r);
    let before = s.snapshot();
    let count = before.live_count();
    put(&r.root, "core/src/brand_new.rs", "pub fn n() {}\n");
    s.apply_batch(changed(&["core/src/brand_new.rs"])).unwrap();
    assert_eq!(before.live_count(), count, "a held snapshot never changes");
    let after = s.snapshot();
    assert!(after.live_count() > count);
    assert!(!std::sync::Arc::ptr_eq(&before, &after));
    // Nobody holds the old one now: the next update changes the graph in
    // place, and an unchanged batch keeps the same graph.
    drop(before);
    drop(after);
    let held = s.snapshot();
    s.apply_batch(changed(&["core/src/brand_new.rs"])).unwrap();
    assert!(
        std::sync::Arc::ptr_eq(&held, &s.snapshot()),
        "nothing changed"
    );
    s.shutdown();
}

// The scenarios above with links on (story #306): each step also checks the
// edges, sites and name index against the resolve stage run cold, and the
// in-memory edges against a fresh load.

#[test]
fn links_opening_an_indexed_repository_changes_nothing() {
    with_links(opening_an_indexed_repository_changes_nothing);
}

#[test]
fn links_saving_one_file_rewrites_only_that_file() {
    with_links(saving_one_file_rewrites_only_that_file);
}

#[test]
fn links_create_delete_rename_and_folder_rename_match_the_cold_index() {
    with_links(create_delete_rename_and_folder_rename_match_the_cold_index);
}

#[test]
fn links_rename_by_git_mv_keeps_the_id() {
    with_links(rename_by_git_mv_keeps_the_id);
}

#[test]
fn links_rule_file_edits_match_the_cold_index() {
    with_links(rule_file_edits_match_the_cold_index);
}

#[test]
fn links_an_editor_save_in_two_batches_ends_right() {
    with_links(an_editor_save_in_two_batches_ends_right);
}

#[cfg(unix)]
#[test]
fn links_a_change_behind_a_symlink_walks_everything() {
    with_links(a_change_behind_a_symlink_walks_everything);
}

#[test]
fn links_branch_switch_and_back_matches_and_reparses_nothing_the_second_time() {
    with_links(branch_switch_and_back_matches_and_reparses_nothing_the_second_time);
}

#[test]
fn links_edits_adds_and_deletes_equal_a_cold_index_into_an_empty_store() {
    with_links(edits_adds_and_deletes_equal_a_cold_index_into_an_empty_store);
}

#[test]
fn links_a_second_head_change_supersedes_the_first_history_walk() {
    with_links(a_second_head_change_supersedes_the_first_history_walk);
}

#[test]
fn links_random_edits_match_the_cold_index() {
    with_links(random_edits_match_the_cold_index);
}

/// Ten minutes of random edits with links on (`ATLAS_RANDOM_SECS` to
/// change).
#[test]
#[ignore]
fn links_random_edits_ten_minutes() {
    with_links(random_edits_ten_minutes);
}

#[test]
fn links_the_golden_fixture_repository_follows_edits() {
    with_links(the_golden_fixture_repository_follows_edits);
}
