//! Live updates with the real watcher and the real incremental pipeline on
//! a temporary folder (#141), headless: a write, a new file, a rename and a
//! delete each reach the scene and the interface without a restart, and
//! the session stops cleanly with the watcher running.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use atlas_api::{IndexPhase, LensId};
use atlas_app::repo::live::{LiveEvents, LiveIndex, LiveLinks, LiveStarter, Watching};
use atlas_app::repo::pipeline::ColdIndex;
use atlas_app::repo::{
    LOG_FILE, LinksUpdate, LiveChange, OpenRepo, RepoOptions, RepoUpdate, SHUTDOWN_LIMIT,
    validate_root,
};
use atlas_core::{NodeId, NodeKind, RepoPath};
use atlas_graph::Store;

const LIMIT: Duration = Duration::from_secs(30);

fn fixture(root: &Path) {
    for d in 0..2 {
        let dir = root.join(format!("pkg{d}"));
        std::fs::create_dir_all(&dir).unwrap();
        for f in 0..4 {
            std::fs::write(
                dir.join(format!("m{f}.rs")),
                format!("pub fn f{f}() -> u32 {{\n    {f}\n}}\n"),
            )
            .unwrap();
        }
    }
}

struct Main {
    repo: OpenRepo,
    phases: Vec<IndexPhase>,
    live: Option<bool>,
    changes: Vec<LiveChange>,
    scenes: usize,
    links: Vec<LinksUpdate>,
}

impl Main {
    fn frame(&mut self) {
        let mut got = Vec::new();
        self.repo.drain(|u| got.push(u));
        for u in got {
            match u {
                RepoUpdate::Index(s) => self.phases.push(s.phase),
                RepoUpdate::Scene(_) => self.scenes += 1,
                RepoUpdate::Live(l) => self.live = Some(l.on),
                RepoUpdate::Changed(c) => {
                    eprintln!("[621] files {:?} removed {:?}", c.files, c.removed);
                    self.changes.push(c);
                }
                RepoUpdate::Links(l) => self.links.push(l),
                _ => {}
            }
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&Main) -> bool) {
        let end = Instant::now() + LIMIT;
        while !done(self) {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            self.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn ready(&self) -> bool {
        self.phases.last() == Some(&IndexPhase::Ready)
    }
}

/// The id of the file at `path`, read from the index beside the writer.
fn file_id(cache: &Path, root: &Path, path: &str) -> Option<NodeId> {
    let dir = atlas_graph::location::repo_dir(cache, root);
    let store = Store::open_read_only(&atlas_graph::location::index_path(&dir)).unwrap();
    store
        .node_by_path(&RepoPath::try_from(path).unwrap(), NodeKind::File)
        .unwrap()
        .map(|n| n.id)
}

/// The repository thread's last `closed:` log line (written only for a
/// close of `SLOW_CLOSE` or more).
fn closed_line(dir: &Path) -> String {
    let log = std::fs::read_to_string(dir.join(LOG_FILE)).unwrap_or_default();
    log.lines()
        .rev()
        .find(|l| l.contains(" closed: "))
        .unwrap_or("quick close, no log line")
        .to_owned()
}

fn names(c: &LiveChange, id: NodeId) -> bool {
    c.files.contains(&atlas_api::NodeId::from(id))
}

#[test]
fn writes_adds_renames_and_deletes_reach_the_map() {
    if cfg!(windows) {
        for round in 1..=16 {
            eprintln!("[621] normal round {round}");
            check_round("repo");
        }
        eprintln!("[621] scheduling gap between callbacks");
        check_round("split621");
    } else {
        check_round("repo");
    }
}

fn check_round(folder: &str) {
    let (stopped, took, closed) = live_round(folder);
    println!("shutdown: {took:?}; {closed}");
    assert!(stopped, "the repository thread never stopped; {closed}");
    // Everything Atlas waits for (the watcher, its batch, history walks,
    // the lock file, the run) stays within the limit. Closing the store is
    // left out: it is SQLite's checkpoint of the WAL and its flush to
    // disk, whose time is the disk's. On Windows CI it took 8 to 74 ms over
    // 20 rounds (#270), but a loaded runner once pushed the whole close
    // past 1,500 ms. The app does not wait longer than the limit for it
    // either: the shell exits and SQLite finishes the checkpoint at the
    // next open.
    // A close under `SLOW_CLOSE` writes no line: nothing is left out then.
    let close = close_ms(&closed).unwrap_or(0.0);
    let ours = took.saturating_sub(Duration::from_secs_f64(close / 1e3));
    assert!(
        ours < SHUTDOWN_LIMIT,
        "shutdown took {took:?}, {ours:?} of it outside the store close, over {SHUTDOWN_LIMIT:?}; {closed}"
    );
}

/// The store close time, in ms, from a `closed:` log line.
fn close_ms(line: &str) -> Option<f64> {
    let rest = &line[line.find("close ")? + "close ".len()..];
    rest[..rest.find(')')?].parse().ok()
}

/// A write, an add, a rename and a delete, then a close with the watcher
/// running. Returns whether the close ended (waiting up to [`LIMIT`]), how
/// long it took and the repository thread's account of it.
fn live_round(folder: &str) -> (bool, Duration, String) {
    let tmp = tempfile::tempdir().unwrap();
    let root: PathBuf = tmp.path().join(folder);
    let cache = tmp.path().join("cache");
    std::fs::create_dir_all(&root).unwrap();
    fixture(&root);
    let root = validate_root(&root).unwrap();
    let options = RepoOptions {
        cache_root: cache.clone(),
        pipeline: Arc::new(ColdIndex { threads: 2 }),
        lens: LensId::Structure,
        theme: atlas_api::Theme::Night,
        live: Arc::new(Watching {
            threads: 2,
            links: true,
            history: false,
        }),
    };
    let repo = OpenRepo::open(root.clone(), options, Arc::new(|| {})).unwrap();
    let mut m = Main {
        repo,
        phases: Vec::new(),
        live: None,
        changes: Vec::new(),
        scenes: 0,
        links: Vec::new(),
    };
    m.until("live updates", |m| m.live.is_some() && m.ready());
    assert_eq!(m.live, Some(true), "the watcher started");
    // Give the backend a moment to set up its watches.
    std::thread::sleep(Duration::from_millis(300));

    // A write: a scene diff and the file named, Updating then Ready.
    let edited = file_id(&cache, &root, "pkg0/m1.rs").expect("indexed");
    m.phases.clear();
    let scenes = m.scenes;
    std::fs::write(
        root.join("pkg0/m1.rs"),
        "pub fn f1() -> u32 {\n    1\n}\n\npub fn more() -> u32 {\n    2\n}\n",
    )
    .unwrap();
    m.until("the write", |m| {
        m.changes.iter().any(|c| names(c, edited)) && m.ready()
    });
    assert!(m.scenes > scenes, "a scene diff went out");
    assert!(m.phases.contains(&IndexPhase::Updating), "{:?}", m.phases);
    assert!(m.repo.update_timing.is_some_and(|t| t.apply_ms.is_some()));

    // A new file: a new plot.
    m.changes.clear();
    std::fs::write(root.join("pkg1/added.rs"), "pub fn added() {}\n").unwrap();
    m.until("the new file", |m| {
        m.changes.iter().any(|c| c.layout_changed)
    });
    let added = file_id(&cache, &root, "pkg1/added.rs").expect("indexed");
    m.until("the new file named", |m| {
        m.changes.iter().any(|c| names(c, added))
    });
    let last = m.changes.last().unwrap();
    assert!(last.nodes.as_ref().unwrap().file_path(added).is_some());

    // A rename in the same folder: the id stays and the path follows.
    eprintln!("[621] original id {added:?}");
    m.changes.clear();
    std::fs::rename(root.join("pkg1/added.rs"), root.join("pkg1/renamed.rs")).unwrap();
    m.until("the rename", |m| {
        m.changes.last().is_some_and(|c| {
            c.nodes
                .as_ref()
                .and_then(|n| n.file_path(added))
                .is_some_and(|p| p.ends_with("renamed.rs"))
        })
    });

    // A delete: the plot goes.
    m.changes.clear();
    std::fs::remove_file(root.join("pkg0/m1.rs")).unwrap();
    m.until("the delete", |m| {
        m.changes.iter().any(|c| {
            names(c, edited)
                && c.layout_changed
                && c.nodes
                    .as_ref()
                    .is_some_and(|n| n.file_path(edited).is_none())
        })
    });

    // Closing with the watcher running stops cleanly and lets the index go.
    let dir = atlas_graph::location::repo_dir(&cache, &root);
    let t = Instant::now();
    let stopped = m.repo.session.shutdown(LIMIT);
    let took = t.elapsed();
    // Where the time went, from the repository thread's log (#270).
    let closed = closed_line(&dir);
    if !stopped {
        return (stopped, took, closed);
    }
    let s = atlas_graph::session::Session::open(&dir).unwrap();
    assert_eq!(s.role, atlas_graph::session::Role::Writer);
    drop(s);
    // Nothing went into the repository but the files the test wrote.
    assert!(!root.join(".atlas").exists());
    (stopped, took, closed)
}

/// Wraps the real live index and does `gap` between the repository
/// thread releasing the index and the live index opening it.
struct Gap<F: Fn(&Path, &Path) + Send + Sync + 'static> {
    gap: F,
}

impl<F: Fn(&Path, &Path) + Send + Sync + 'static> LiveStarter for Gap<F> {
    fn start(
        &self,
        root: &Path,
        cache_root: &Path,
        events: LiveEvents,
        links: LiveLinks,
    ) -> atlas_core::Result<Box<dyn LiveIndex>> {
        (self.gap)(root, cache_root);
        Watching {
            threads: 2,
            links: true,
            history: false,
        }
        .start(root, cache_root, events, links)
    }
}

fn open_with(root: &Path, cache: &Path, live: Arc<dyn LiveStarter>) -> Main {
    let options = RepoOptions {
        cache_root: cache.to_path_buf(),
        pipeline: Arc::new(ColdIndex { threads: 2 }),
        lens: LensId::Structure,
        theme: atlas_api::Theme::Night,
        live,
    };
    Main {
        repo: OpenRepo::open(root.to_path_buf(), options, Arc::new(|| {})).unwrap(),
        phases: Vec::new(),
        live: None,
        changes: Vec::new(),
        scenes: 0,
        links: Vec::new(),
    }
}

fn temp_repo() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    fixture(&root);
    let root = validate_root(&root).unwrap();
    let cache = tmp.path().join("cache");
    (tmp, root, cache)
}

#[test]
fn a_save_during_the_handover_is_picked_up() {
    let (_tmp, root, cache) = temp_repo();
    let gap = Gap {
        gap: |root: &Path, _: &Path| {
            std::fs::write(root.join("pkg1/m2.rs"), "pub fn saved_in_the_gap() {}\n").unwrap();
        },
    };
    let mut m = open_with(&root, &cache, Arc::new(gap));
    m.until("live updates", |m| m.live.is_some());
    assert_eq!(m.live, Some(true));
    let id = file_id(&cache, &root, "pkg1/m2.rs").unwrap();
    m.until("the save in the gap", |m| {
        m.changes.iter().any(|c| names(c, id)) && m.ready()
    });
    assert!(m.repo.session.shutdown(SHUTDOWN_LIMIT));
}

#[test]
fn another_process_taking_the_index_in_the_gap_turns_live_updates_off() {
    let (_tmp, root, cache) = temp_repo();
    let held = Arc::new(std::sync::Mutex::new(None));
    let keep = held.clone();
    let gap = Gap {
        gap: move |root: &Path, cache: &Path| {
            let dir = atlas_graph::location::repo_dir(cache, root);
            let s = atlas_graph::session::Session::open(&dir).unwrap();
            assert_eq!(s.role, atlas_graph::session::Role::Writer);
            *keep.lock().unwrap() = Some(s);
        },
    };
    let mut m = open_with(&root, &cache, Arc::new(gap));
    m.until("live status", |m| m.live.is_some());
    assert_eq!(m.live, Some(false));
    assert!(m.ready(), "the map stays on the last index: {:?}", m.phases);
    // A rebuild while the other process writes is refused, not a crash.
    m.repo.session.rebuild();
    m.until("the refusal", |m| {
        m.phases.last() == Some(&IndexPhase::Error)
    });
    drop(held.lock().unwrap().take());
    assert!(m.repo.session.shutdown(SHUTDOWN_LIMIT));
}

/// #422: with links on, a save that changes what a file calls reaches the
/// interface as changed connections, and the measures, stale after it, are
/// computed again once link updates are quiet.
#[test]
fn a_save_changes_connections_and_the_measures_follow() {
    let (_tmp, root, cache) = temp_repo();
    let src = root.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"linked\"\n").unwrap();
    std::fs::write(src.join("lib.rs"), "pub mod a;\npub mod util;\n").unwrap();
    std::fs::write(
        src.join("util.rs"),
        "pub fn helper() -> u32 {\n    1\n}\n\npub fn assist() -> u32 {\n    2\n}\n",
    )
    .unwrap();
    std::fs::write(
        src.join("a.rs"),
        "use crate::util::helper;\n\npub fn a() -> u32 {\n    helper()\n}\n",
    )
    .unwrap();
    let root = validate_root(&root).unwrap();
    let mut m = open_with(
        &root,
        &cache,
        Arc::new(Watching {
            threads: 2,
            links: true,
            history: false,
        }),
    );
    let current = |m: &Main| {
        m.links
            .last()
            .is_some_and(|l| l.measures_current && l.phase == atlas_api::LinksPhase::Ready)
    };
    m.until("connections measured after the open", |m| {
        m.live == Some(true) && m.ready() && current(m)
    });
    std::thread::sleep(Duration::from_millis(300));
    let a = file_id(&cache, &root, "src/a.rs").expect("indexed");
    m.links.clear();
    std::fs::write(
        src.join("a.rs"),
        "use crate::util::assist;\n\npub fn a() -> u32 {\n    assist()\n}\n",
    )
    .unwrap();
    m.until("the changed connections", |m| {
        m.links.iter().any(|l| {
            l.files
                .as_ref()
                .is_some_and(|(f, _)| f.contains(&atlas_api::NodeId::from(a)))
        })
    });
    assert!(m.links.iter().any(|l| !l.measures_current), "{:?}", m.links);
    m.until("measured again", current);
    assert!(m.repo.session.shutdown(LIMIT));
}
