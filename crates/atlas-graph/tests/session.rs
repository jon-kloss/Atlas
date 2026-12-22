#![cfg(not(target_arch = "wasm32"))]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use atlas_graph::schema::{SCHEMA_VERSION, meta_key};
use atlas_graph::session::{BUILDING_FILE, IndexState, LOCK_FILE, Role, Session, forget};
use atlas_graph::{Store, location::INDEX_FILE};

const CHILD_ENV: &str = "ATLAS_SESSION_TEST_CHILD";

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        // The open writer connection's own WAL files.
        .filter(|n| !n.ends_with("-wal") && !n.ends_with("-shm"))
        .collect();
    v.sort();
    v
}

/// A store at `path` whose schema version is `version`, with a marker value.
fn make_store(path: &Path, version: &str) {
    let mut s = Store::create(path).unwrap();
    s.write(|tx| {
        tx.set_meta(meta_key::SCHEMA_VERSION, version)?;
        tx.set_meta("marker", "old")
    })
    .unwrap();
}

fn build_new(session: &mut Session) {
    let mut built = session.begin_rebuild().unwrap();
    built.write(|tx| tx.set_meta("marker", "new")).unwrap();
    session.finish_rebuild(built).unwrap();
}

fn marker(session: &Session) -> Option<String> {
    session.current().unwrap().meta("marker").unwrap()
}

#[test]
fn missing_index_becomes_current_after_rebuild() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("repo");
    let mut s = Session::open(&dir).unwrap();
    assert_eq!(s.role, Role::Writer);
    assert_eq!(s.state, IndexState::Missing);
    assert!(s.current().is_none());
    build_new(&mut s);
    assert_eq!(s.state, IndexState::Current);
    assert_eq!(marker(&s).as_deref(), Some("new"));
    assert_eq!(names(&dir), vec![LOCK_FILE.to_string(), INDEX_FILE.into()]);
}

#[test]
fn current_index_opens_read_write() {
    let t = tempfile::tempdir().unwrap();
    make_store(&t.path().join(INDEX_FILE), &SCHEMA_VERSION.to_string());
    let mut s = Session::open(t.path()).unwrap();
    assert_eq!(s.state, IndexState::Current);
    s.current_mut()
        .unwrap()
        .write(|tx| tx.set_meta("marker", "x"))
        .unwrap();
}

#[test]
fn wrong_version_stays_readable_until_swap() {
    let t = tempfile::tempdir().unwrap();
    make_store(&t.path().join(INDEX_FILE), "99");
    let mut s = Session::open(t.path()).unwrap();
    assert_eq!(s.state, IndexState::WrongVersion { found: Some(99) });
    assert_eq!(marker(&s).as_deref(), Some("old"));
    // Read-only: writes are refused.
    assert!(
        s.current_mut()
            .unwrap()
            .write(|tx| tx.set_meta("marker", "x"))
            .is_err()
    );
    let mut built = s.begin_rebuild().unwrap();
    built.write(|tx| tx.set_meta("marker", "new")).unwrap();
    // Mid-rebuild the old index is still there.
    assert_eq!(marker(&s).as_deref(), Some("old"));
    assert!(names(t.path()).contains(&BUILDING_FILE.to_string()));
    s.finish_rebuild(built).unwrap();
    assert_eq!(s.state, IndexState::Current);
    assert_eq!(marker(&s).as_deref(), Some("new"));
    assert_eq!(
        names(t.path()),
        vec![LOCK_FILE.to_string(), INDEX_FILE.into()]
    );
    // And it is a current index for the next opener.
    drop(s);
    assert_eq!(Session::open(t.path()).unwrap().state, IndexState::Current);
}

#[test]
fn missing_meta_table_is_wrong_version_without_number() {
    let t = tempfile::tempdir().unwrap();
    let c = rusqlite::Connection::open(t.path().join(INDEX_FILE)).unwrap();
    c.execute_batch("CREATE TABLE x(a)").unwrap();
    drop(c);
    let s = Session::open(t.path()).unwrap();
    assert_eq!(s.state, IndexState::WrongVersion { found: None });
}

#[test]
fn garbage_and_truncated_files_are_damaged_then_rebuilt() {
    for truncated in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join(INDEX_FILE);
        if truncated {
            make_store(&path, &SCHEMA_VERSION.to_string());
            let len = std::fs::metadata(&path).unwrap().len();
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_len(len / 2)
                .unwrap();
        } else {
            std::fs::write(&path, b"this is not a database, not even close, no").unwrap();
        }
        let mut s = Session::open(t.path()).unwrap();
        let IndexState::Damaged(msg) = &s.state else {
            panic!("state {:?} (truncated={truncated})", s.state);
        };
        assert!(!msg.is_empty());
        assert!(s.current().is_none());
        build_new(&mut s);
        assert_eq!(s.state, IndexState::Current);
        assert_eq!(marker(&s).as_deref(), Some("new"));
    }
}

#[test]
fn crash_mid_rebuild_leaves_old_index_and_next_open_cleans_up() {
    let t = tempfile::tempdir().unwrap();
    make_store(&t.path().join(INDEX_FILE), "99");
    {
        let mut s = Session::open(t.path()).unwrap();
        let mut built = s.begin_rebuild().unwrap();
        built.write(|tx| tx.set_meta("marker", "new")).unwrap();
        // Dropped without finish_rebuild.
    }
    assert!(names(t.path()).contains(&BUILDING_FILE.to_string()));
    let s = Session::open(t.path()).unwrap();
    assert_eq!(s.state, IndexState::WrongVersion { found: Some(99) });
    assert_eq!(marker(&s).as_deref(), Some("old"));
    assert!(!names(t.path()).contains(&BUILDING_FILE.to_string()));
}

#[test]
fn abandon_rebuild_removes_building_file() {
    let t = tempfile::tempdir().unwrap();
    let mut s = Session::open(t.path()).unwrap();
    let built = s.begin_rebuild().unwrap();
    drop(built);
    s.abandon_rebuild();
    assert!(!names(t.path()).contains(&BUILDING_FILE.to_string()));
}

#[test]
fn second_session_in_one_process_is_a_reader() {
    let t = tempfile::tempdir().unwrap();
    let mut w = Session::open(t.path()).unwrap();
    build_new(&mut w);
    let mut r = Session::open(t.path()).unwrap();
    assert_eq!(r.role, Role::Reader);
    assert_eq!(r.state, IndexState::Current);
    assert_eq!(marker(&r).as_deref(), Some("new"));
    assert!(r.begin_rebuild().is_err());
    assert!(
        r.current_mut()
            .unwrap()
            .write(|tx| tx.set_meta("marker", "x"))
            .is_err()
    );
    // The reader sees the writer's later commits, and data_version moves.
    let v0 = r.current().unwrap().data_version().unwrap();
    w.current_mut()
        .unwrap()
        .write(|tx| tx.set_meta("marker", "newer"))
        .unwrap();
    assert_eq!(marker(&r).as_deref(), Some("newer"));
    assert_ne!(r.current().unwrap().data_version().unwrap(), v0);
    // After the writer goes, the reader still reads (WAL checkpointed or not).
    drop(w);
    assert_eq!(marker(&r).as_deref(), Some("newer"));
    // A read-only open of the closed database works too.
    let ro = Store::open_read_only(&t.path().join(INDEX_FILE)).unwrap();
    assert_eq!(ro.meta("marker").unwrap().as_deref(), Some("newer"));
}

#[test]
fn reader_reloads_after_swap() {
    let t = tempfile::tempdir().unwrap();
    make_store(&t.path().join(INDEX_FILE), "99");
    let mut w = Session::open(t.path()).unwrap();
    let mut r = Session::open(t.path()).unwrap();
    assert_eq!(r.state, IndexState::WrongVersion { found: Some(99) });
    let mut built = w.begin_rebuild().unwrap();
    built.write(|tx| tx.set_meta("marker", "new")).unwrap();
    // On Windows the rename may fail while the reader holds the old file;
    // that case is not verified here.
    if cfg!(unix) {
        w.finish_rebuild(built).unwrap();
        r.reload().unwrap();
        assert_eq!(r.state, IndexState::Current);
        assert_eq!(marker(&r).as_deref(), Some("new"));
    }
}

#[test]
fn forget_removes_folder_and_tolerates_missing() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("repo");
    {
        let mut s = Session::open(&dir).unwrap();
        build_new(&mut s);
        // Held by this very process: refused.
        let err = forget(&dir).unwrap_err().to_string();
        assert!(err.contains("another process"), "{err}");
        assert!(dir.join(INDEX_FILE).exists());
    }
    forget(&dir).unwrap();
    assert!(!dir.exists());
    forget(&dir).unwrap();
}

/// A lock that is released a moment late (a forked child still holding a copy
/// of the descriptor, #185) must not make `forget` or `open` give up.
#[test]
fn lock_released_shortly_after_is_still_taken() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("repo");
    let mut s = Session::open(&dir).unwrap();
    build_new(&mut s);
    let holder = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(5));
        drop(s);
    });
    forget(&dir).unwrap();
    holder.join().unwrap();
    assert!(!dir.exists());
}

/// A lock that stays held is still refused, after a bounded wait.
#[test]
fn held_lock_is_refused_within_bounded_time() {
    let t = tempfile::tempdir().unwrap();
    let _w = Session::open(t.path()).unwrap();
    let start = std::time::Instant::now();
    let r = Session::open(t.path()).unwrap();
    assert_eq!(r.role, Role::Reader);
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
}

/// Stress for #185: processes spawned on other threads must not keep a
/// dropped writer lock alive.
#[cfg(unix)]
#[test]
fn writer_lock_survives_concurrent_spawns() {
    struct Stop(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let t = tempfile::tempdir().unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _guard = Stop(stop.clone());
    let spawners: Vec<_> = (0..3)
        .map(|_| {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = Command::new("true").status();
                }
            })
        })
        .collect();
    for _ in 0..200 {
        let s = Session::open(t.path()).unwrap();
        assert_eq!(s.role, Role::Writer);
        drop(s);
    }
    drop(_guard);
    for h in spawners {
        h.join().unwrap();
    }
}

// ---- two processes ----

/// Not a test: the child half of the two-process tests. Opens the folder in
/// `CHILD_ENV`, prints the role, then waits for a line on stdin.
#[test]
fn child_process_main() {
    let Ok(dir) = std::env::var(CHILD_ENV) else {
        return;
    };
    let mut s = Session::open(Path::new(&dir)).unwrap();
    if s.role == Role::Writer && s.state != IndexState::Current {
        let built = s.begin_rebuild().unwrap();
        s.finish_rebuild(built).unwrap();
    }
    println!("READY {:?} {:?}", s.role, s.state);
    std::io::stdout().flush().unwrap();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    if line.trim() == "write" {
        s.current_mut()
            .unwrap()
            .write(|tx| tx.set_meta("marker", "from-child"))
            .unwrap();
        println!("WROTE");
        std::io::stdout().flush().unwrap();
        line.clear();
        std::io::stdin().read_line(&mut line).unwrap();
    }
}

struct Child(std::process::Child);

impl Child {
    fn spawn(dir: &Path) -> (Child, BufReader<std::process::ChildStdout>, String) {
        let mut c = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child_process_main", "--nocapture"])
            .env(CHILD_ENV, dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(c.stdout.take().unwrap());
        let mut ready = String::new();
        loop {
            ready.clear();
            assert!(out.read_line(&mut ready).unwrap() > 0, "child died");
            if ready.starts_with("READY") {
                break;
            }
        }
        (Child(c), out, ready)
    }

    fn say(&mut self, line: &str) {
        let stdin = self.0.stdin.as_mut().unwrap();
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn second_process_is_reader_and_cannot_write() {
    let t = tempfile::tempdir().unwrap();
    let (mut child, mut out, ready) = Child::spawn(t.path());
    assert!(ready.contains("Writer"), "{ready}");
    let mut s = Session::open(t.path()).unwrap();
    assert_eq!(s.role, Role::Reader);
    assert_eq!(s.state, IndexState::Current);
    assert!(s.begin_rebuild().is_err());
    assert!(
        s.current_mut()
            .unwrap()
            .write(|tx| tx.set_meta("marker", "x"))
            .is_err()
    );
    // Reads while the other process writes.
    let v0 = s.current().unwrap().data_version().unwrap();
    child.say("write");
    let mut l = String::new();
    while !l.starts_with("WROTE") {
        l.clear();
        assert!(out.read_line(&mut l).unwrap() > 0);
    }
    assert_eq!(marker(&s).as_deref(), Some("from-child"));
    assert_ne!(s.current().unwrap().data_version().unwrap(), v0);
    // forget fails cleanly while the child holds the lock.
    assert!(forget(t.path()).is_err());
    assert!(t.path().join(INDEX_FILE).exists());
}

#[test]
fn lock_is_released_when_the_holder_dies() {
    let t = tempfile::tempdir().unwrap();
    let (mut child, _out, _ready) = Child::spawn(t.path());
    assert_eq!(Session::open(t.path()).unwrap().role, Role::Reader);
    child.0.kill().unwrap();
    child.0.wait().unwrap();
    assert_eq!(Session::open(t.path()).unwrap().role, Role::Writer);
    forget(t.path()).unwrap();
}

#[test]
fn blocked_swap_keeps_building_file_and_reports() {
    let t = tempfile::tempdir().unwrap();
    let mut s = Session::open(t.path()).unwrap();
    let mut built = s.begin_rebuild().unwrap();
    built.write(|tx| tx.set_meta("marker", "new")).unwrap();
    // Block the rename target with a non-empty folder.
    let target = t.path().join(INDEX_FILE);
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("x"), b"x").unwrap();
    assert!(s.finish_rebuild(built).is_err());
    assert!(t.path().join(BUILDING_FILE).exists());
}

#[test]
fn reader_with_no_index_reloads_after_first_build() {
    let t = tempfile::tempdir().unwrap();
    let mut w = Session::open(t.path()).unwrap();
    let mut r = Session::open(t.path()).unwrap();
    assert_eq!(
        (r.role, r.state.clone()),
        (Role::Reader, IndexState::Missing)
    );
    build_new(&mut w);
    r.reload().unwrap();
    assert_eq!(r.state, IndexState::Current);
    assert_eq!(marker(&r).as_deref(), Some("new"));
}

#[test]
fn forget_refuses_a_folder_that_is_not_an_index() {
    let t = tempfile::tempdir().unwrap();
    std::fs::write(t.path().join("precious.txt"), b"x").unwrap();
    assert!(forget(t.path()).is_err());
    assert!(t.path().join("precious.txt").exists());
}

#[test]
fn version_1_store_is_rebuilt_not_migrated() {
    // Schema 2 added the parse cache table (story #80).
    const { assert!(SCHEMA_VERSION >= 2) };
    let t = tempfile::tempdir().unwrap();
    make_store(&t.path().join(INDEX_FILE), "1");
    let mut s = Session::open(t.path()).unwrap();
    assert_eq!(s.state, IndexState::WrongVersion { found: Some(1) });
    build_new(&mut s);
    assert_eq!(s.state, IndexState::Current);
    // The rebuilt store has the table; nothing was carried over.
    assert_eq!(s.current().unwrap().cache_entries().unwrap(), 0);
    assert_eq!(marker(&s).as_deref(), Some("new"));
}

#[test]
fn version_2_store_is_rebuilt_not_migrated() {
    // Schema 3 added the link, history and text tables (story #296).
    const { assert!(SCHEMA_VERSION >= 3) };
    let t = tempfile::tempdir().unwrap();
    make_store(&t.path().join(INDEX_FILE), "2");
    let mut s = Session::open(t.path()).unwrap();
    assert_eq!(s.state, IndexState::WrongVersion { found: Some(2) });
    build_new(&mut s);
    assert_eq!(s.state, IndexState::Current);
    let store = s.current().unwrap();
    assert_eq!(
        store.meta(meta_key::SCHEMA_VERSION).unwrap(),
        Some(SCHEMA_VERSION.to_string())
    );
    assert_eq!(marker(&s).as_deref(), Some("new"));
    let names: Vec<String> = s
        .current()
        .unwrap()
        .table_bytes()
        .unwrap()
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    for t in [
        "ref_name",
        "author",
        "blame",
        "text_index_data",
        "edge_dst",
        "node_hash",
    ] {
        assert!(names.iter().any(|n| n == t), "{t} missing from {names:?}");
    }
}

#[test]
fn version_5_store_is_rebuilt_with_call_evidence() {
    let t = tempfile::tempdir().unwrap();
    make_store(&t.path().join(INDEX_FILE), "5");
    let mut s = Session::open(t.path()).unwrap();
    assert_eq!(s.state, IndexState::WrongVersion { found: Some(5) });
    build_new(&mut s);
    assert_eq!(marker(&s).as_deref(), Some("new"));
    let tables = s.current().unwrap().table_bytes().unwrap();
    for name in ["call_site", "call_dst", "call_revision"] {
        assert!(tables.iter().any(|(table, _)| table == name));
    }
}

#[test]
fn version_6_store_is_rebuilt_with_calls_and_error_facts() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join(INDEX_FILE);
    make_store(&path, "6");
    // A v6 index has the call tables but no local error evidence.
    Store::open(&path)
        .unwrap()
        .raw_connection()
        .execute_batch("DROP TABLE error_fact")
        .unwrap();
    let mut s = Session::open(t.path()).unwrap();
    assert_eq!(s.state, IndexState::WrongVersion { found: Some(6) });
    assert_eq!(marker(&s).as_deref(), Some("old"));
    build_new(&mut s);
    assert_eq!(s.state, IndexState::Current);
    assert_eq!(marker(&s).as_deref(), Some("new"));
    let store = s.current().unwrap();
    assert_eq!(
        store.meta(meta_key::SCHEMA_VERSION).unwrap(),
        Some(SCHEMA_VERSION.to_string())
    );
    let tables = store.table_bytes().unwrap();
    for name in ["call_site", "call_dst", "call_revision", "error_fact"] {
        assert!(tables.iter().any(|(table, _)| table == name), "{name}");
    }
}

#[test]
fn version_4_store_is_rebuilt_not_migrated() {
    // Schema 5 numbered nodes and dropped `text_row` and `node_parent`
    // (story #385).
    const { assert!(SCHEMA_VERSION >= 5) };
    let t = tempfile::tempdir().unwrap();
    make_store(&t.path().join(INDEX_FILE), "4");
    let mut s = Session::open(t.path()).unwrap();
    assert_eq!(s.state, IndexState::WrongVersion { found: Some(4) });
    build_new(&mut s);
    assert_eq!(s.state, IndexState::Current);
    assert_eq!(marker(&s).as_deref(), Some("new"));
    let names: Vec<String> = s
        .current()
        .unwrap()
        .table_bytes()
        .unwrap()
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert!(names.iter().any(|n| n == "node_hash"), "{names:?}");
    for gone in ["text_row", "text_row_node", "node_parent"] {
        assert!(!names.iter().any(|n| n == gone), "{gone} in {names:?}");
    }
}
