//! The full-text table filled in the background by an open session (story
//! #436): equal to the table a cold index with text on writes, saves during
//! the fill kept, a cancelled fill done again by the next session.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use atlas_core::RepoPath;
use atlas_graph::Store;
use atlas_graph::schema::meta_key;
use atlas_graph::session::Session;
use atlas_graph::text::TextQuery;
use atlas_index::{IndexOptions, IndexSession, SessionOptions, index_cold, text};
use atlas_walk::ChangeBatch;

fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn module(i: usize) -> String {
    format!(
        "\"\"\"Module number {i} of the fixture.\"\"\"\n\n\
         class Holder{i}:\n    \"\"\"Keeps word{i} safe.\"\"\"\n\n    \
         def fetch_item{i}(self, key):\n        # look up spare{i} first\n        \
         return \"value {i}\"\n\n\
         def helper{i}():\n    return Holder{i}()\n"
    )
}

/// A repository of `n` Python modules plus a Rust crate.
fn repo(n: usize) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    put(&root, "pkg/pyproject.toml", "[project]\nname = \"pkg\"\n");
    for i in 0..n {
        put(&root, &format!("pkg/m{}/mod{i}.py", i % 20), &module(i));
    }
    put(
        &root,
        "core/Cargo.toml",
        "[package]\nname = \"core\"\nversion = \"0.1.0\"\n",
    );
    put(
        &root,
        "core/src/lib.rs",
        "/// Opens the store.\npub fn open_store() -> u32 {\n    // the cache folder\n    7\n}\n",
    );
    (tmp, root)
}

const QUERIES: &[&str] = &[
    "module",
    "holder3",
    "fetch",
    "spare7 first",
    "\"look up\"",
    "store",
    "cache folder",
    "value",
    "vault",
    "fresh*",
    "word1*",
];

type Results = (u64, Vec<Vec<(i64, u64, u8, Vec<u32>)>>);

fn results(store: &Store, root: &Path) -> Results {
    let r = QUERIES
        .iter()
        .map(|q| {
            text::search(store, root, &TextQuery::new(*q, 50))
                .unwrap()
                .into_iter()
                .map(|h| (h.node.as_i64(), h.score.to_bits(), h.columns.0, h.lines))
                .collect()
        })
        .collect();
    (store.text_rows().unwrap(), r)
}

/// The table a cold index with text on writes for the tree as it is.
fn cold_results(root: &Path) -> Results {
    let mut s = Store::in_memory().unwrap();
    let opts = IndexOptions {
        threads: 2,
        text: true,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, &mut s, &|_| {}, &AtomicBool::new(false)).unwrap();
    results(&s, root)
}

/// Index `root` as the app's cold index does: no text table.
fn cold_without_text(root: &Path, cache: &Path, links: bool) {
    let dir = atlas_graph::location::repo_dir_for(cache, &root.canonicalize().unwrap()).unwrap();
    let mut ses = Session::open(&dir).unwrap();
    let mut built = ses.begin_rebuild().unwrap();
    let opts = IndexOptions {
        threads: 2,
        refs: links,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, &mut built, &|_| {}, &AtomicBool::new(false)).unwrap();
    ses.finish_rebuild(built).unwrap();
}

fn open(root: &Path, cache: &Path, text_on: bool, links: bool) -> IndexSession {
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(cache.to_path_buf()),
        watch: false,
        links,
        text: text_on,
        ..SessionOptions::new(root)
    };
    IndexSession::open(&opts, Box::new(|_| {})).expect("open")
}

fn flag(s: &IndexSession) -> Option<String> {
    s.with_store(|st| st.meta(meta_key::TEXT_INDEX).unwrap())
        .unwrap()
}

fn session_results(s: &IndexSession, root: &Path) -> Results {
    s.with_store(|st| results(st, root)).unwrap()
}

fn changed(path: &str) -> ChangeBatch {
    ChangeBatch {
        changed: vec![RepoPath::try_from(path).unwrap()],
        ..ChangeBatch::default()
    }
}

#[test]
fn the_fill_equals_a_cold_index_with_text() {
    let (tmp, root) = repo(30);
    let cache = tmp.path().join("cache");
    cold_without_text(&root, &cache, false);
    let s = open(&root, &cache, true, false);
    s.wait_for_text();
    assert_eq!(flag(&s).as_deref(), Some("1"));
    let stats = s.text_fill_stats().expect("a fill ran");
    assert!(stats.files >= 31, "{stats:?}");
    assert_eq!(session_results(&s, &root), cold_results(&root));
    // Saves after the fill keep it current.
    put(
        &root,
        "pkg/m3/mod3.py",
        &module(3).replace("spare3", "fresh vault"),
    );
    let mut s = s;
    s.apply_batch(changed("pkg/m3/mod3.py")).unwrap();
    assert_eq!(session_results(&s, &root), cold_results(&root));
    s.shutdown();
}

#[test]
fn without_the_switch_nothing_is_filled() {
    let (tmp, root) = repo(5);
    let cache = tmp.path().join("cache");
    cold_without_text(&root, &cache, false);
    let s = open(&root, &cache, false, false);
    s.wait_for_text();
    assert!(s.text_fill_stats().is_none());
    assert_eq!(flag(&s).as_deref(), Some("0"));
    assert_eq!(s.with_store(|st| st.text_rows().unwrap()).unwrap(), 0);
    s.shutdown();
}

#[test]
fn with_links_the_fill_waits_for_the_measures() {
    let (tmp, root) = repo(30);
    let cache = tmp.path().join("cache");
    cold_without_text(&root, &cache, true);
    let s = open(&root, &cache, true, true);
    s.wait_for_links();
    // Not measured yet: the fill has not started.
    s.wait_for_text();
    assert!(s.text_fill_stats().is_none());
    assert_eq!(flag(&s).as_deref(), Some("0"));
    let (tx, rx) = std::sync::mpsc::channel();
    s.measure_in_background(move |r| {
        let _ = tx.send(r.is_ok());
    });
    assert!(rx.recv().unwrap());
    s.wait_for_links();
    s.wait_for_text();
    assert_eq!(flag(&s).as_deref(), Some("1"));
    assert_eq!(session_results(&s, &root), cold_results(&root));
    s.shutdown();
}

#[test]
fn saves_during_the_fill_are_kept() {
    // Several batches, saved to while they are written.
    let n = 3 * text::FILL_BATCH_FILES;
    let (tmp, root) = repo(n);
    let cache = tmp.path().join("cache");
    cold_without_text(&root, &cache, false);
    let mut s = open(&root, &cache, true, false);
    let mut saves = 0;
    let mut during = 0;
    for round in 0..40 {
        let i = (round * 37) % n;
        let rel = format!("pkg/m{}/mod{i}.py", i % 20);
        put(
            &root,
            &rel,
            &module(i).replace(&format!("spare{i}"), &format!("fresh vault {round}")),
        );
        let running = s.text_fill_stats().is_none();
        s.apply_batch(changed(&rel)).unwrap();
        saves += 1;
        during += usize::from(running);
        // A new file and a removed one.
        if round == 5 {
            put(
                &root,
                "pkg/extra.py",
                "def fresh_keeper():\n    return 'vault'\n",
            );
            s.apply_batch(changed("pkg/extra.py")).unwrap();
        }
        if round == 9 {
            std::fs::remove_file(root.join("pkg/m1/mod1.py")).unwrap();
            s.apply_batch(ChangeBatch {
                removed: vec![RepoPath::try_from("pkg/m1/mod1.py").unwrap()],
                ..ChangeBatch::default()
            })
            .unwrap();
        }
    }
    s.wait_for_text();
    let stats = s.text_fill_stats().expect("a fill ran");
    assert!(stats.batches >= 3, "{stats:?}");
    eprintln!("saves {saves}, {during} before the fill ended; {stats:?}");
    assert_eq!(flag(&s).as_deref(), Some("1"));
    assert_eq!(session_results(&s, &root), cold_results(&root));
    s.shutdown();
}

#[test]
fn a_cancelled_fill_is_done_again_by_the_next_session() {
    let n = 4 * text::FILL_BATCH_FILES;
    let (tmp, root) = repo(n);
    let cache = tmp.path().join("cache");
    cold_without_text(&root, &cache, false);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = open(&root, &cache, true, false);
    // Shut down at once: the fill stops between batches.
    s.shutdown();
    {
        let dir =
            atlas_graph::location::repo_dir_for(&cache, &root.canonicalize().unwrap()).unwrap();
        let st = Store::open_read_only(&atlas_graph::location::index_path(&dir)).unwrap();
        let f = st.meta(meta_key::TEXT_INDEX).unwrap();
        seen.lock().unwrap().push(f.clone());
        // Either it ended before the shutdown or it is incomplete.
        if f.as_deref() == Some("1") {
            eprintln!("the fill ended before the shutdown: nothing cancelled");
        }
    }
    // A file changed while no session was open.
    put(
        &root,
        "pkg/m2/mod2.py",
        &module(2).replace("spare2", "fresh vault"),
    );
    let s = open(&root, &cache, true, false);
    s.wait_for_text();
    assert_eq!(flag(&s).as_deref(), Some("1"));
    assert_eq!(session_results(&s, &root), cold_results(&root));
    s.shutdown();
}

#[test]
fn a_failed_fill_leaves_the_table_incomplete_and_the_session_working() {
    let n = 3 * text::FILL_BATCH_FILES;
    let (tmp, root) = repo(n);
    let cache = tmp.path().join("cache");
    cold_without_text(&root, &cache, false);
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(cache.clone()),
        watch: false,
        text: true,
        text_fail_after: Some(1),
        ..SessionOptions::new(&root)
    };
    let failed = Arc::new(Mutex::new(false));
    let f = Arc::clone(&failed);
    let mut s = IndexSession::open(
        &opts,
        Box::new(move |e| {
            if matches!(e, atlas_index::IndexEvent::Failed(_)) {
                *f.lock().unwrap() = true;
            }
        }),
    )
    .unwrap();
    s.wait_for_text();
    assert!(s.text_fill_error().is_some());
    assert!(s.text_fill_stats().is_none());
    assert!(!*failed.lock().unwrap(), "not reported as an index failure");
    assert_eq!(flag(&s).as_deref(), Some("0"));
    // Saves still work, and no longer write words.
    put(
        &root,
        "pkg/m3/mod3.py",
        &module(3).replace("spare3", "fresh vault"),
    );
    s.apply_batch(changed("pkg/m3/mod3.py")).unwrap();
    assert_eq!(flag(&s).as_deref(), Some("0"));
    s.shutdown();
    // The next session fills it.
    let s = open(&root, &cache, true, false);
    s.wait_for_text();
    assert_eq!(flag(&s).as_deref(), Some("1"));
    assert_eq!(session_results(&s, &root), cold_results(&root));
    s.shutdown();
}

#[test]
fn link_work_during_the_fill_goes_first_and_the_table_ends_equal() {
    let n = 3 * text::FILL_BATCH_FILES;
    let (tmp, root) = repo(n);
    let cache = tmp.path().join("cache");
    cold_without_text(&root, &cache, true);
    let mut s = open(&root, &cache, true, true);
    s.wait_for_links();
    let (tx, rx) = std::sync::mpsc::channel();
    s.measure_in_background(move |r| {
        let _ = tx.send(r.is_ok());
    });
    assert!(rx.recv().unwrap());
    // The fill has started or is about to: saves that queue link work and
    // a measure while it runs.
    for round in 0..6 {
        let i = round * 50;
        let rel = format!("pkg/m{}/mod{i}.py", i % 20);
        put(
            &root,
            &rel,
            &format!("{}\nfrom pkg import helper{}\n", module(i), i + 1),
        );
        s.apply_batch(changed(&rel)).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        s.measure_in_background(move |r| {
            let _ = tx.send(r.is_ok());
        });
        assert!(rx.recv().unwrap());
    }
    s.wait_for_links();
    s.wait_for_text();
    assert_eq!(flag(&s).as_deref(), Some("1"));
    assert_eq!(session_results(&s, &root), cold_results(&root));
    s.shutdown();
}

#[test]
fn the_fill_uses_the_configured_parse_limit() {
    let (tmp, root) = repo(3);
    // Above the default 2 MiB limit; the config raises it.
    put(
        &root,
        ".atlas/atlas.toml",
        "[index]\nmax_parse_bytes = 4194304\n",
    );
    let big = " ".repeat(2_200_000) + "\npub fn giant_marker_word() {}\n";
    put(&root, "core/src/big.rs", &big);
    let cache = tmp.path().join("cache");
    cold_without_text(&root, &cache, false);
    let s = open(&root, &cache, true, false);
    s.wait_for_text();
    assert_eq!(flag(&s).as_deref(), Some("1"), "{:?}", s.text_fill_error());
    let found = s
        .with_store(|st| {
            text::search(st, &root, &TextQuery::new("giant_marker_word", 5))
                .unwrap()
                .len()
        })
        .unwrap();
    assert_eq!(found, 1);
    s.shutdown();
}

#[test]
fn a_file_changed_on_disk_with_no_update_leaves_the_table_incomplete() {
    let (tmp, root) = repo(5);
    let cache = tmp.path().join("cache");
    cold_without_text(&root, &cache, false);
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(cache.clone()),
        watch: false,
        text: false,
        ..SessionOptions::new(&root)
    };
    // No watcher: a file changed on disk after the open gets no update.
    // The fill waits for a quiet moment after the open's catch-up, then for
    // the store, held here while the file changes.
    let s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    s.shutdown();
    let opts = SessionOptions { text: true, ..opts };
    let s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    // The fill waits for the store, held here while the file changes.
    s.with_store(|_| {
        put(
            &root,
            "pkg/m2/mod2.py",
            &module(2).replace("spare2", "drifted words"),
        );
    })
    .unwrap();
    s.wait_for_text();
    // Almost always the fill reads the file after the change, sees the
    // drift and stops short of complete; on a very slow machine it may have
    // listed and read it before, and then it is complete.
    match flag(&s).as_deref() {
        Some("1") => assert!(s.text_fill_error().is_none()),
        _ => {
            let e = s.text_fill_error().expect("an error");
            assert!(e.contains("differ on disk"), "{e}");
        }
    }
    s.shutdown();
}

/// With links and history on, the history run starts once the text fill
/// has ended: links, measures, the text fill, then history and blame.
#[test]
fn the_history_run_waits_for_the_text_fill() {
    let git = |dir: &Path, args: &[&str]| {
        std::process::Command::new("git")
            .args(["-c", "user.name=A", "-c", "user.email=a@example.invalid"])
            .args(args)
            .current_dir(dir)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    let (tmp, root) = repo(40);
    if !git(&root, &["init", "-q"]) {
        eprintln!("skipped: the git binary is not available");
        return;
    }
    assert!(git(&root, &["add", "-A"]));
    assert!(git(&root, &["commit", "-q", "-m", "one"]));
    let cache = tmp.path().join("cache");
    cold_without_text(&root, &cache, true);
    let index = {
        let dir =
            atlas_graph::location::repo_dir_for(&cache, &root.canonicalize().unwrap()).unwrap();
        atlas_graph::location::index_path(&dir)
    };
    // The text flag as the history run's first event sees it.
    let seen: Arc<Mutex<Option<Option<String>>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let listener: atlas_index::HistoryListener = Arc::new(move |e: &atlas_index::HistoryEvent| {
        if matches!(e, atlas_index::HistoryEvent::Started) {
            let st = Store::open_read_only(&index).unwrap();
            *sink.lock().unwrap() = Some(st.meta(meta_key::TEXT_INDEX).unwrap());
        }
    });
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(cache.clone()),
        watch: false,
        links: true,
        text: true,
        history: true,
        on_history: Some(listener),
        ..SessionOptions::new(&root)
    };
    let s = IndexSession::open(&opts, Box::new(|_| {})).expect("open");
    s.wait_for_links();
    let (tx, rx) = std::sync::mpsc::channel();
    s.measure_in_background(move |r| {
        let _ = tx.send(r.is_ok());
    });
    assert!(rx.recv().unwrap());
    s.wait_for_text();
    s.wait_for_history();
    assert_eq!(flag(&s).as_deref(), Some("1"));
    assert_eq!(*seen.lock().unwrap(), Some(Some("1".to_string())));
    s.shutdown();
}

/// A shutdown just as the fill starts does not wait for it to compile its
/// queries or read on: the app gives a session 1.5 s to stop.
#[test]
fn shutdown_as_the_fill_starts_is_quick() {
    let (tmp, root) = repo(40);
    let cache = tmp.path().join("cache");
    cold_without_text(&root, &cache, true);
    let s = open(&root, &cache, true, true);
    s.wait_for_links();
    let (tx, rx) = std::sync::mpsc::channel();
    s.measure_in_background(move |r| {
        let _ = tx.send(r.is_ok());
    });
    assert!(rx.recv().unwrap());
    let t = std::time::Instant::now();
    s.shutdown();
    let ms = t.elapsed().as_millis();
    assert!(ms < 500, "shutdown took {ms} ms");
}

fn copy_tree(from: &Path, to: &Path) {
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let t = e.file_type().unwrap();
        let dst = to.join(e.file_name());
        if t.is_dir() {
            std::fs::create_dir_all(&dst).unwrap();
            copy_tree(&e.path(), &dst);
        } else if t.is_file() {
            std::fs::copy(e.path(), &dst).unwrap();
        }
    }
}

fn index_bytes(cache: &Path, root: &Path) -> u64 {
    let dir = atlas_graph::location::repo_dir_for(cache, &root.canonicalize().unwrap()).unwrap();
    let p = atlas_graph::location::index_path(&dir);
    let wal = p.with_extension("sqlite-wal");
    std::fs::metadata(&p).map_or(0, |m| m.len()) + std::fs::metadata(wal).map_or(0, |m| m.len())
}

fn ms_stats(mut v: Vec<f64>) -> String {
    if v.is_empty() {
        return "none".into();
    }
    v.sort_by(f64::total_cmp);
    let p95 = v[((v.len() as f64 * 0.95).ceil() as usize).saturating_sub(1)];
    format!(
        "n={} median={:.1} p95={:.1} max={:.1}",
        v.len(),
        v[v.len() / 2],
        p95,
        v[v.len() - 1]
    )
}

/// Fill time, store lock time, save-to-Changed during a fill and the index
/// size with and without the table, on the test repositories
/// (`ATLAS_TEST_REPOS`, `ATLAS_FILL_REPOS`, default tokio,django). Opens as
/// the app does: links on, measured, then the fill.
#[test]
#[ignore = "needs ATLAS_TEST_REPOS; prints timings"]
fn measure_fill_on_test_repositories() {
    let Ok(base) = std::env::var("ATLAS_TEST_REPOS") else {
        eprintln!("ATLAS_TEST_REPOS is not set");
        return;
    };
    let names = std::env::var("ATLAS_FILL_REPOS").unwrap_or_else(|_| "tokio,django".into());
    for name in names.split(',') {
        let src = Path::new(&base).join(name);
        if !src.is_dir() {
            eprintln!("{name}: not fetched");
            continue;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        copy_tree(&src, &root);
        let cache = tmp.path().join("cache");
        cold_without_text(&root, &cache, true);
        // A file to save, the largest of a few parsed ones.
        let target = {
            let s = open(&root, &cache, false, true);
            s.wait_for_links();
            let (tx, rx) = std::sync::mpsc::channel();
            s.measure_in_background(move |r| {
                let _ = tx.send(r.is_ok());
            });
            assert!(rx.recv().unwrap());
            s.wait_for_links();
            let mut quiet = Vec::new();
            let mut s = s;
            let rel = pick_file(&s, &root);
            let body = std::fs::read_to_string(root.join(&rel)).unwrap();
            for k in 0..20 {
                put(&root, &rel, &format!("{body}\n// save {k}\n"));
                let t = std::time::Instant::now();
                s.apply_batch(changed(&rel)).unwrap();
                quiet.push(t.elapsed().as_secs_f64() * 1e3);
            }
            put(&root, &rel, &body);
            s.apply_batch(changed(&rel)).unwrap();
            s.shutdown();
            eprintln!("{name}: save to Changed, no fill: {}", ms_stats(quiet));
            rel
        };
        let without = index_bytes(&cache, &root);
        // The app's way: links on, measured, then the fill.
        let mut s = open(&root, &cache, true, true);
        s.wait_for_links();
        let (tx, rx) = std::sync::mpsc::channel();
        s.measure_in_background(move |r| {
            let _ = tx.send(r.is_ok());
        });
        assert!(rx.recv().unwrap());
        let body = std::fs::read_to_string(root.join(&target)).unwrap();
        let mut during = Vec::new();
        let mut k = 0;
        while s.text_fill_stats().is_none() && k < 200 {
            put(&root, &target, &format!("{body}\n// fill save {k}\n"));
            let t = std::time::Instant::now();
            s.apply_batch(changed(&target)).unwrap();
            during.push(t.elapsed().as_secs_f64() * 1e3);
            k += 1;
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        s.wait_for_links();
        s.wait_for_text();
        put(&root, &target, &body);
        s.apply_batch(changed(&target)).unwrap();
        let stats = s.text_fill_stats().expect("a fill ran");
        assert_eq!(flag(&s).as_deref(), Some("1"));
        // Saves once the table is complete: each also writes its words.
        let mut after = Vec::new();
        for k in 0..20 {
            put(&root, &target, &format!("{body}\n// after {k}\n"));
            let t = std::time::Instant::now();
            s.apply_batch(changed(&target)).unwrap();
            after.push(t.elapsed().as_secs_f64() * 1e3);
        }
        put(&root, &target, &body);
        s.apply_batch(changed(&target)).unwrap();
        // Same ranked answers as a cold index with the table on, after the
        // saves during the fill.
        let t = std::time::Instant::now();
        let got = session_results(&s, &root);
        let want = cold_results(&root);
        assert_eq!(got, want, "{name}: answers differ from a cold index");
        eprintln!(
            "{name}: {} queries give the same ranked hits as a cold index ({} rows; checked in {:.0} ms)",
            QUERIES.len(),
            got.0,
            t.elapsed().as_secs_f64() * 1e3
        );
        eprintln!(
            "{name}: save to Changed after the fill: {}",
            ms_stats(after)
        );
        let (source, cache_bytes) = s
            .with_store(|st| {
                let mut b = 0u64;
                st.for_each_node(&[atlas_core::NodeKind::File], |n| {
                    b += std::fs::metadata(n.path.to_os(&root)).map_or(0, |m| m.len());
                })
                .unwrap();
                (b, st.cache_bytes().unwrap())
            })
            .unwrap();
        s.shutdown();
        let with = index_bytes(&cache, &root);
        eprintln!("{name}: fill {stats:?}");
        eprintln!(
            "{name}: save to Changed during the fill: {}",
            ms_stats(during)
        );
        eprintln!(
            "{name}: index {:.1} MB without the table, {:.1} MB with it (+{:.1} MB); \
             source {:.1} MB; parse cache {:.1} MB; index without the parse cache {:.1} MB = {:.0}% of source",
            without as f64 / 1e6,
            with as f64 / 1e6,
            (with as f64 - without as f64) / 1e6,
            source as f64 / 1e6,
            cache_bytes as f64 / 1e6,
            with.saturating_sub(cache_bytes) as f64 / 1e6,
            100.0 * with.saturating_sub(cache_bytes) as f64 / source as f64
        );
    }
}

/// A parsed source file of middling size.
fn pick_file(s: &IndexSession, root: &Path) -> String {
    s.with_store(|st| {
        let mut files = Vec::new();
        st.for_each_node(&[atlas_core::NodeKind::File], |n| {
            if n.content_hash.is_some() {
                files.push(n.path);
            }
        })
        .unwrap();
        files.sort();
        let mut best = None;
        for p in files.iter().step_by(files.len() / 50 + 1) {
            let rel = String::from_utf8_lossy(p.as_bytes()).into_owned();
            let len = std::fs::metadata(p.to_os(root)).map_or(0, |m| m.len());
            if (len > 4_000 && len < 20_000) && (rel.ends_with(".rs") || rel.ends_with(".py")) {
                best = Some(rel);
                break;
            }
        }
        best.expect("a source file")
    })
    .unwrap()
}
