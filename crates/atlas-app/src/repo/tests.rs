//! The repository session with a fake pipeline (#125): stage order, frames
//! that keep coming while it runs, throttled index state, errors and
//! rebuild, warm start, shutdown.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use atlas_api::{IndexPhase, IndexStage, IndexState, LensId};
use atlas_core::{
    AtlasError, FileKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Subkind,
};
use atlas_graph::{NodeRow, Store};
use atlas_index::{CANCELLED, IndexEvent, IndexSummary, Stage};
use atlas_scene::diff::SceneDiff;
use atlas_scene::{LabelKind, LabelSource, LabelTarget, SceneStage};

use super::pipeline::Pipeline;
use super::*;

/// Settings of the fake, changeable between runs.
#[derive(Default)]
struct FakeCfg {
    /// Sleep after each stage, ms.
    sleep_ms: u64,
    /// Fail when this stage starts.
    fail_at: Option<Stage>,
}

/// Writes a small repository's files straight into the store and reports
/// the stages like the real driver, sleeping between them.
#[derive(Default)]
pub(super) struct Fake {
    cfg: Mutex<FakeCfg>,
    runs: AtomicUsize,
    files: usize,
}

impl Fake {
    pub(super) fn new(files: usize, sleep_ms: u64) -> Arc<Fake> {
        Arc::new(Fake {
            cfg: Mutex::new(FakeCfg {
                sleep_ms,
                fail_at: None,
            }),
            runs: AtomicUsize::new(0),
            files,
        })
    }

    fn set_fail(&self, at: Option<Stage>) {
        self.cfg.lock().unwrap().fail_at = at;
    }
}

fn nap(ms: u64, cancel: &AtomicBool) -> atlas_core::Result<()> {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if cancel.load(Ordering::Relaxed) {
            return Err(AtlasError::Invalid(CANCELLED.into()));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

impl Pipeline for Fake {
    fn index(
        &self,
        _root: &Path,
        store: &mut Store,
        events: &dyn Fn(IndexEvent),
        cancel: &AtomicBool,
    ) -> atlas_core::Result<IndexSummary> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        let (sleep, fail_at) = {
            let c = self.cfg.lock().unwrap();
            (c.sleep_ms, c.fail_at)
        };
        let result: atlas_core::Result<IndexSummary> = (|| {
            let stage = |s: Stage| -> atlas_core::Result<()> {
                if fail_at == Some(s) {
                    return Err(AtlasError::Io {
                        path: None,
                        message: "the drive went away".into(),
                    });
                }
                events(IndexEvent::StageStarted(s));
                Ok(())
            };
            stage(Stage::Walk)?;
            let mut rows = Vec::new();
            let mut metrics = Vec::new();
            for i in 0..self.files {
                let path = format!("src/m{}/f{i}.rs", i % 3);
                let p = RepoPath::try_from(path.as_str()).unwrap();
                let id = NodeId::derive(&p, &path, NodeKind::File);
                rows.push(NodeRow {
                    id,
                    parent: None,
                    kind: NodeKind::File,
                    subkind: Subkind::from(FileKind::Source),
                    name: format!("f{i}.rs"),
                    path: p,
                    file: None,
                    start_line: 0,
                    end_line: 0,
                    lang: Lang::Rust,
                    flags: if i == 0 {
                        NodeFlags::PARSE_ERRORS
                    } else {
                        NodeFlags::EMPTY
                    },
                    content_hash: None,
                });
                metrics.push((id, MetricKey::Loc, 10.0 + i as f64));
            }
            store.write(|w| {
                w.upsert_nodes(&rows)?;
                w.set_metrics(&metrics)
            })?;
            events(IndexEvent::Progress {
                stage: Stage::Walk,
                done: self.files as u64,
                total: Some(self.files as u64),
            });
            events(IndexEvent::FilesReady {
                files: self.files as u64,
                units: 0,
            });
            nap(sleep, cancel)?;
            stage(Stage::History)?;
            let times: Vec<_> = rows
                .iter()
                .enumerate()
                .map(|(i, r)| (r.id, MetricKey::FirstCommitTime, 1000.0 + i as f64))
                .collect();
            store.write(|w| w.set_metrics(&times))?;
            events(IndexEvent::OrderReady { complete: true });
            nap(sleep, cancel)?;
            stage(Stage::Parse)?;
            for done in [self.files as u64 / 2, self.files as u64] {
                events(IndexEvent::Progress {
                    stage: Stage::Parse,
                    done,
                    total: Some(self.files as u64),
                });
                nap(sleep / 2, cancel)?;
            }
            events(IndexEvent::SymbolsReady {
                files: self.files as u64,
                symbols: 0,
            });
            Ok(IndexSummary {
                files: self.files as u64,
                files_parsed: self.files as u64,
                ..IndexSummary::default()
            })
        })();
        match &result {
            Ok(s) => events(IndexEvent::Finished(s.clone())),
            Err(e) => events(IndexEvent::Failed(e.clone())),
        }
        result
    }
}

/// A fake main thread: drains every few ms like the frame loop.
pub(super) struct Main {
    repo: OpenRepo,
    index: Vec<IndexState>,
    stages: Vec<SceneStage>,
    batches: usize,
    labels: Option<Box<labels::RepoLabels>>,
    spots: Arc<[atlas_scene::Spot]>,
    /// Lens sets the scene sent (a lens shown or its values changed).
    lens_sets: usize,
    ready: Vec<OpenTiming>,
    lookup: Option<Arc<RepoNodes>>,
    branch_seen: bool,
    git: Option<atlas_api::GitState>,
    frames: u64,
    /// The longest a drain took, ms.
    max_drain_ms: f64,
    /// The longest gap between two frames, ms.
    max_gap_ms: f64,
    last_frame: Option<Instant>,
    live: Vec<LiveStatus>,
    changes: Vec<LiveChange>,
    nodes_updates: usize,
    lenses: Vec<Vec<atlas_api::LensInfo>>,
    custom_refreshes: Vec<usize>,
    links: Vec<LinksUpdate>,
    history: Vec<super::HistoryUpdate>,
    highlights: Vec<Option<crate::session::HighlightShown>>,
    focus: Vec<Option<super::focus::FocusShown>>,
    /// Highways handed to the map (#454), and whether any came before
    /// the index was ready.
    ribbons: Vec<super::ribbons::RibbonsShown>,
    ribbons_before_ready: bool,
}

fn open(root: &Path, cache: &Path, pipeline: Arc<dyn Pipeline>) -> Main {
    open_live(root, cache, pipeline, Arc::new(super::live::NoLive))
}

fn open_live(
    root: &Path,
    cache: &Path,
    pipeline: Arc<dyn Pipeline>,
    live: Arc<dyn super::live::LiveStarter>,
) -> Main {
    let options = RepoOptions {
        cache_root: cache.to_path_buf(),
        pipeline,
        lens: LensId::Structure,
        theme: atlas_api::Theme::Night,
        live,
    };
    let repo = OpenRepo::open(root.to_path_buf(), options, Arc::new(|| {})).unwrap();
    Main {
        repo,
        index: Vec::new(),
        stages: Vec::new(),
        batches: 0,
        labels: None,
        spots: Arc::default(),
        lens_sets: 0,
        ready: Vec::new(),
        lookup: None,
        branch_seen: false,
        git: None,
        frames: 0,
        max_drain_ms: 0.0,
        max_gap_ms: 0.0,
        last_frame: None,
        live: Vec::new(),
        changes: Vec::new(),
        nodes_updates: 0,
        lenses: Vec::new(),
        custom_refreshes: Vec::new(),
        links: Vec::new(),
        history: Vec::new(),
        highlights: Vec::new(),
        focus: Vec::new(),
        ribbons: Vec::new(),
        ribbons_before_ready: false,
    }
}

impl Main {
    fn frame(&mut self) {
        let now = Instant::now();
        if let Some(l) = self.last_frame {
            self.max_gap_ms = self.max_gap_ms.max(ms(now - l));
        }
        self.last_frame = Some(now);
        self.frames += 1;
        let t = Instant::now();
        let mut got = Vec::new();
        self.repo.drain(|u| got.push(u));
        self.max_drain_ms = self.max_drain_ms.max(ms(t.elapsed()));
        for u in got {
            match u {
                RepoUpdate::Index(s) => self.index.push(s),
                RepoUpdate::Scene(b, labels) => {
                    if labels.is_some() {
                        self.labels = labels;
                    }
                    self.batches += 1;
                    for d in &b.diffs {
                        match d {
                            SceneDiff::Snapshot(s) => self.spots = s.data.spots.clone(),
                            SceneDiff::Stage(s) => self.stages.push(*s),
                            SceneDiff::LensSet { .. } => self.lens_sets += 1,
                            _ => {}
                        }
                    }
                }
                RepoUpdate::Ready { timing, nodes } => {
                    self.lookup = Some(nodes);
                    self.ready.push(timing);
                }
                RepoUpdate::Branch(_) => self.branch_seen = true,
                RepoUpdate::Detached(_) => {}
                RepoUpdate::Git(g) => self.git = Some(g),
                RepoUpdate::City { .. } => {}
                RepoUpdate::GitValues => {}
                RepoUpdate::CustomValues => self.custom_refreshes.push(self.lenses.len()),
                RepoUpdate::Live(l) => self.live.push(l),
                RepoUpdate::Changed(c) => self.changes.push(c),
                RepoUpdate::Nodes(nodes) => {
                    self.lookup = Some(nodes);
                    self.nodes_updates += 1;
                }
                RepoUpdate::Lenses(l) => self.lenses.push(l),
                RepoUpdate::Links(l) => self.links.push(l),
                RepoUpdate::History(h) => self.history.push(h),
                RepoUpdate::Highlight(h) => self.highlights.push(h),
                RepoUpdate::Ribbons(r) => {
                    self.ribbons_before_ready |= self.ready.is_empty();
                    self.ribbons.push(r);
                }
                RepoUpdate::Focus(f) => self.focus.push(f),
            }
        }
    }

    /// Frames every 4 ms until `done` or `limit`.
    fn until(&mut self, limit: Duration, done: impl Fn(&Main) -> bool) {
        let end = Instant::now() + limit;
        while !done(self) {
            assert!(
                Instant::now() < end,
                "timed out; index states {:?}",
                self.index
            );
            self.frame();
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    fn phase(&self) -> Option<IndexPhase> {
        self.index.last().map(|s| s.phase)
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn dirs() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let cache = tmp.path().join("cache");
    std::fs::create_dir_all(&root).unwrap();
    (tmp, root, cache)
}

const LIMIT: Duration = Duration::from_secs(20);

#[test]
fn stages_land_in_order_while_frames_keep_coming() {
    let (_tmp, root, cache) = dirs();
    let fake = Fake::new(40, 150);
    let mut m = open(&root, &cache, fake.clone());
    m.until(LIMIT, |m| {
        !m.ready.is_empty() && m.phase() == Some(IndexPhase::Ready)
    });
    // Ground, plots and buildings before the measured city.
    let pos = |s| m.stages.iter().position(|&x| x == s);
    let (g, p, b, me) = (
        pos(SceneStage::Ground).expect("ground"),
        pos(SceneStage::Plots).expect("plots"),
        pos(SceneStage::Buildings).expect("buildings"),
        pos(SceneStage::Measured).expect("measured"),
    );
    assert!(g < p && p < b && b < me, "{:?}", m.stages);
    // The index state names the stages in order and ends Ready.
    let mut named: Vec<IndexStage> = m.index.iter().filter_map(|s| s.stage).collect();
    named.dedup();
    assert_eq!(
        named,
        [IndexStage::Walk, IndexStage::Place, IndexStage::Parse]
    );
    let last = m.index.last().unwrap();
    assert_eq!(last.phase, IndexPhase::Ready);
    assert_eq!((last.done, last.parse_problems), (40, 1));
    assert!(m.branch_seen);
    // A plain folder has no Git history (#136).
    assert_eq!(m.git, Some(atlas_api::GitState::None));
    assert_eq!(m.ready[0].mode, OpenMode::Cold);
    assert!(m.ready[0].first_plots_ms <= m.ready[0].ready_ms);
    // The pipeline slept about half a second: the main thread kept drawing
    // and never waited on it.
    // (Timer granularity differs by system: the frame count and gap only
    // show that frames kept coming; the drain time shows nothing waited.)
    assert!(m.frames > 10, "{} frames", m.frames);
    assert!(m.max_drain_ms < 50.0, "a drain took {} ms", m.max_drain_ms);
    assert!(m.max_gap_ms < 250.0, "a frame gap of {} ms", m.max_gap_ms);
    // At most ten index updates a second, plus one per change of stage
    // or phase.
    let secs = m.ready[0].ready_ms / 1e3;
    assert!(
        (m.index.len() as f64) <= 10.0 * secs + 8.0,
        "{} updates in {secs} s",
        m.index.len()
    );
    // Nothing went into the repository folder.
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
}

#[test]
fn a_second_open_is_warm_and_does_not_index() {
    let (_tmp, root, cache) = dirs();
    let fake = Fake::new(12, 0);
    let mut m = open(&root, &cache, fake.clone());
    m.until(LIMIT, |m| !m.ready.is_empty());
    assert_eq!(fake.runs.load(Ordering::SeqCst), 1);
    assert!(m.repo.session.shutdown(SHUTDOWN_LIMIT));

    let mut m = open(&root, &cache, fake.clone());
    m.until(LIMIT, |m| {
        !m.ready.is_empty() && m.phase() == Some(IndexPhase::Ready)
    });
    let t = &m.ready[0];
    assert_eq!(t.mode, OpenMode::Warm);
    assert_eq!(t.files_parsed, 0);
    assert_eq!(t.files, 12);
    assert!(t.line().starts_with("atlas open: mode=warm files=12 "));
    assert_eq!(
        fake.runs.load(Ordering::SeqCst),
        1,
        "the pipeline did not run"
    );
    assert_eq!(m.phase(), Some(IndexPhase::Ready));
    assert!(m.stages.contains(&SceneStage::Measured));
}

#[test]
fn an_error_keeps_the_scene_and_rebuild_starts_again() {
    let (_tmp, root, cache) = dirs();
    let fake = Fake::new(10, 0);
    let mut m = open(&root, &cache, fake.clone());
    m.until(LIMIT, |m| !m.ready.is_empty());
    let batches = m.batches;

    fake.set_fail(Some(Stage::Parse));
    m.repo.session.rebuild();
    m.until(LIMIT, |m| m.phase() == Some(IndexPhase::Error));
    let err = m.index.last().unwrap().error.clone().unwrap();
    assert!(
        err.message.contains("the drive went away"),
        "{}",
        err.message
    );
    let log = PathBuf::from(err.log_path.expect("a log path"));
    assert!(log.starts_with(&cache), "the log is in the cache folder");
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .contains("drive went away")
    );
    // The rebuild had a city on screen, so it built nothing in stages, and
    // the failure removed nothing: no scene batch since.
    for _ in 0..20 {
        m.frame();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(m.batches, batches, "the last good scene stays");
    // The index on disk is still the last good one: a warm start works.
    fake.set_fail(None);
    m.repo.session.rebuild();
    m.until(LIMIT, |m| {
        m.ready.len() == 2 && m.phase() == Some(IndexPhase::Ready)
    });
    assert_eq!(m.phase(), Some(IndexPhase::Ready));
    assert_eq!(fake.runs.load(Ordering::SeqCst), 3);
}

#[test]
fn a_first_open_that_fails_reports_an_error() {
    let (_tmp, root, cache) = dirs();
    let fake = Fake::new(10, 0);
    fake.set_fail(Some(Stage::Walk));
    let mut m = open(&root, &cache, fake.clone());
    m.until(LIMIT, |m| m.phase() == Some(IndexPhase::Error));
    assert!(m.ready.is_empty());
    fake.set_fail(None);
    m.repo.session.rebuild();
    m.until(LIMIT, |m| !m.ready.is_empty());
    assert_eq!(m.ready[0].mode, OpenMode::Cold);
}

#[test]
fn rebuild_during_a_run_restarts_it() {
    let (_tmp, root, cache) = dirs();
    let fake = Fake::new(10, 200);
    let mut m = open(&root, &cache, fake.clone());
    m.until(LIMIT, |m| {
        m.index.iter().any(|s| s.stage == Some(IndexStage::Place))
    });
    m.repo.session.rebuild();
    m.until(LIMIT, |m| !m.ready.is_empty());
    assert_eq!(fake.runs.load(Ordering::SeqCst), 2);
    assert!(
        !m.index.iter().any(|s| s.phase == IndexPhase::Error),
        "a cancelled run is not an error"
    );
}

#[test]
fn shutdown_during_indexing_is_quick() {
    let (_tmp, root, cache) = dirs();
    let fake = Fake::new(10, 5_000);
    let mut m = open(&root, &cache, fake.clone());
    m.until(LIMIT, |m| m.phase() == Some(IndexPhase::Indexing));
    std::thread::sleep(Duration::from_millis(50));
    let t = Instant::now();
    assert!(m.repo.session.shutdown(Duration::from_secs(2)));
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn dropping_the_session_stops_the_run() {
    let (_tmp, root, cache) = dirs();
    let fake = Fake::new(10, 5_000);
    let mut m = open(&root, &cache, fake.clone());
    m.until(LIMIT, |m| m.phase() == Some(IndexPhase::Indexing));
    // Dropping never waits (the main thread's close path).
    let t = Instant::now();
    drop(m);
    assert!(t.elapsed() < Duration::from_millis(100));
    // Once the driver has ended, with the run's store closed, its writer
    // lock is free: a new session indexes at once. (A new session opened
    // while the old driver still runs is a reader for that moment.)
    let end = Instant::now() + LIMIT;
    let m = loop {
        let mut m = open(&root, &cache, Fake::new(10, 5_000));
        m.until(LIMIT, |m| {
            matches!(m.phase(), Some(IndexPhase::Indexing | IndexPhase::Error))
        });
        if m.phase() == Some(IndexPhase::Indexing) {
            break m;
        }
        assert!(Instant::now() < end, "the lock was never released");
        assert!(m.repo.session.shutdown(SHUTDOWN_LIMIT));
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(m.repo.session.shutdown(Duration::from_secs(2)));
    let fake2 = Fake::new(5, 0);
    let mut m = open(&root, &cache, fake2.clone());
    m.until(LIMIT, |m| !m.ready.is_empty());
    assert_eq!(m.ready[0].files, 5);
}

#[test]
fn lens_changes_reach_the_scene() {
    let (_tmp, root, cache) = dirs();
    let fake = Fake::new(10, 0);
    let mut m = open(&root, &cache, fake);
    m.until(LIMIT, |m| !m.ready.is_empty());
    let before = m.batches;
    m.repo.set_lens(LensId::Size);
    m.until(LIMIT, |m| m.batches > before);
    // A new theme recolours the shown lens.
    let before = m.batches;
    m.repo.set_theme(atlas_api::Theme::Blueprint);
    m.until(LIMIT, |m| m.batches > before);
}

#[test]
fn validate_root_takes_folders_only() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("d");
    std::fs::create_dir(&dir).unwrap();
    let file = tmp.path().join("f.txt");
    std::fs::write(&file, "x").unwrap();
    let canon = std::fs::canonicalize(&dir).unwrap();
    assert_eq!(validate_root(&dir).unwrap(), canon);
    let refused = |p: &Path| validate_root(p).unwrap_err().code;
    assert_eq!(refused(&file), atlas_api::ErrorCode::Refused);
    assert_eq!(
        refused(&tmp.path().join("missing")),
        atlas_api::ErrorCode::Refused
    );
    #[cfg(unix)]
    {
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert_eq!(validate_root(&link).unwrap(), canon);
        let bad = tmp.path().join("bad");
        std::os::unix::fs::symlink(&file, &bad).unwrap();
        assert_eq!(refused(&bad), atlas_api::ErrorCode::Refused);
    }
}

#[test]
fn the_frame_budget_spreads_large_scenes() {
    let (tx, rx) = std::sync::mpsc::channel();
    let big = |v: u64| {
        RepoUpdate::Scene(
            atlas_scene::DiffBatch {
                version: v,
                diffs: vec![SceneDiff::Floors {
                    offset: 0,
                    words: vec![0u32; FRAME_BUDGET_BYTES / 4 / 2 + 1].into(),
                }],
            },
            None,
        )
    };
    for v in 1..=3 {
        tx.send(big(v)).unwrap();
    }
    let (_tmp, root, cache) = dirs();
    let (stx, _srx) = std::sync::mpsc::channel();
    let session = RepoSession::open(
        root,
        RepoOptions {
            cache_root: cache,
            pipeline: Fake::new(1, 0),
            lens: LensId::Structure,
            theme: atlas_api::Theme::Night,
            live: Arc::new(super::live::NoLive),
        },
        stx,
        Arc::new(|| {}),
    )
    .unwrap();
    let mut repo = OpenRepo {
        session,
        rx,
        held: None,
        lens: LensId::Structure,
        time_window: atlas_api::TimeWindow::default(),
        theme: atlas_api::Theme::Night,
        grain: None,
        dead: false,
        timing: None,
        update_timing: None,
    };
    let mut n = 0;
    repo.drain(|_| n += 1);
    assert_eq!(n, 1, "two half-budget batches do not fit in one frame");
    assert!(repo.backlog());
    repo.drain(|_| n += 1);
    repo.drain(|_| n += 1);
    assert_eq!(n, 3);
    assert!(!repo.backlog());
    // The thread that sends is gone without a shutdown (a panic): the
    // interface is told once, and is not left on "indexing".
    drop(tx);
    let mut got = Vec::new();
    repo.drain(|u| got.push(u));
    repo.drain(|u| got.push(u));
    assert_eq!(got.len(), 1);
    let RepoUpdate::Index(s) = &got[0] else {
        panic!("an index state");
    };
    assert_eq!(s.phase, IndexPhase::Error);
    repo.session.shutdown(SHUTDOWN_LIMIT);
}

// ------------------------------------------------------- live updates (#141)

mod live_fake {
    //! A live index that the test drives: it holds the index's writer
    //! session like the real one, and the test plays its watcher thread.

    use atlas_graph::session::{Role, Session};
    use atlas_graph::{Graph, Load, WriteTx};
    use atlas_index::GraphChange;

    use super::super::live::{
        LiveEvents, LiveHistory, LiveIndex, LiveLinks, LiveStarter, MeasureDone,
    };
    use super::*;

    struct Inner {
        session: Session,
        events: LiveEvents,
        links: LiveLinks,
        history: Option<LiveHistory>,
    }

    #[derive(Default)]
    pub struct Ctl {
        inner: Mutex<Option<Inner>>,
        graph: Mutex<Option<Arc<Graph>>>,
        pub starts: AtomicUsize,
        pub stops: AtomicUsize,
        /// Refuse to start with this reason.
        pub refuse: Mutex<Option<String>>,
        /// A long catch-up while opening.
        pub open_delay: Mutex<Duration>,
        /// A change the catch-up found while opening, sent as an update
        /// before the live index is handed over (#273).
        pub catch_up: Mutex<Option<GraphChange>>,
        /// Measure runs asked for (#422), and when each was asked.
        pub measures: Mutex<Vec<Instant>>,
        /// The starter says its indexes keep links.
        pub links_on: AtomicBool,
    }

    pub struct Starter(pub Arc<Ctl>);

    struct Handle {
        ctl: Arc<Ctl>,
    }

    impl LiveStarter for Starter {
        fn start(
            &self,
            root: &Path,
            cache_root: &Path,
            events: LiveEvents,
            links: LiveLinks,
        ) -> atlas_core::Result<Box<dyn LiveIndex>> {
            self.open(root, cache_root, events, links, None)
        }

        fn start_with_history(
            &self,
            root: &Path,
            cache_root: &Path,
            events: LiveEvents,
            links: LiveLinks,
            history: LiveHistory,
        ) -> atlas_core::Result<Box<dyn LiveIndex>> {
            self.open(root, cache_root, events, links, Some(history))
        }

        fn links(&self) -> bool {
            self.0.links_on.load(Ordering::SeqCst)
        }
    }

    impl Starter {
        fn open(
            &self,
            root: &Path,
            cache_root: &Path,
            events: LiveEvents,
            links: LiveLinks,
            history: Option<LiveHistory>,
        ) -> atlas_core::Result<Box<dyn LiveIndex>> {
            let delay = *self.0.open_delay.lock().unwrap();
            std::thread::sleep(delay);
            if let Some(r) = self.0.refuse.lock().unwrap().clone() {
                return Err(AtlasError::Invalid(r));
            }
            let dir = super::super::place::cache_dir(cache_root, root)?;
            let session = Session::open(&dir)?;
            assert_eq!(session.role, Role::Writer, "the driver let the lock go");
            let graph = Graph::load(session.current().expect("current index"), Load::Structure)?;
            *self.0.graph.lock().unwrap() = Some(Arc::new(graph));
            if let Some(change) = self.0.catch_up.lock().unwrap().take() {
                events(IndexEvent::Updating { files: 1 });
                events(IndexEvent::Changed(change));
                events(IndexEvent::Updated);
            }
            *self.0.inner.lock().unwrap() = Some(Inner {
                session,
                events,
                links,
                history,
            });
            self.0.starts.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Handle {
                ctl: self.0.clone(),
            }))
        }
    }

    impl LiveIndex for Handle {
        fn snapshot(&self) -> Arc<Graph> {
            self.ctl.graph.lock().unwrap().clone().unwrap()
        }

        fn with_store(&self, f: &mut dyn FnMut(&Store)) -> atlas_core::Result<()> {
            let inner = self.ctl.inner.lock().unwrap();
            let store = inner
                .as_ref()
                .and_then(|i| i.session.current())
                .ok_or_else(|| AtlasError::Store("closed".into()))?;
            f(store);
            Ok(())
        }

        fn measure(&self, done: MeasureDone) {
            self.ctl.measures.lock().unwrap().push(Instant::now());
            done(Ok(Some(Default::default())));
        }

        fn shutdown(self: Box<Self>) -> atlas_index::StopTimes {
            *self.ctl.inner.lock().unwrap() = None;
            self.ctl.stops.fetch_add(1, Ordering::SeqCst);
            atlas_index::StopTimes::default()
        }
    }

    impl Ctl {
        pub fn running(&self) -> bool {
            self.inner.lock().unwrap().is_some()
        }

        /// New outgoing edges for some files in the live graph, as a link
        /// update applies them (#454), then the update's report.
        pub fn set_edges(&self, delta: &atlas_graph::EdgeDelta) {
            let files: Vec<NodeId> = delta.files.iter().map(|(f, _)| *f).collect();
            {
                let mut g = self.graph.lock().unwrap();
                let mut next = (**g.as_ref().expect("live graph")).clone();
                next.apply_edges(delta).unwrap();
                *g = Some(Arc::new(next));
            }
            self.links(files, 0);
        }

        /// One event of the history run as the index reports it (#443).
        pub fn history(&self, e: atlas_index::HistoryEvent) {
            let guard = self.inner.lock().unwrap();
            let inner = guard.as_ref().expect("live index running");
            (inner.history.as_ref().expect("started with history"))(&e);
        }

        /// A link update or background step as the index reports it
        /// (#422): `files` changed connections, `pending` files wait.
        pub fn links(&self, files: Vec<NodeId>, pending: u64) {
            let guard = self.inner.lock().unwrap();
            let inner = guard.as_ref().expect("live index running");
            (inner.links)(&atlas_index::LinkChange {
                stats: atlas_index::LinkUpdateStats {
                    files_written: files.len() as u64,
                    pending,
                    ..Default::default()
                },
                files,
            });
        }

        /// The store written and the graph reloaded with no event, as the
        /// measure stage does before it reports (#444).
        pub fn quietly(&self, write: impl FnOnce(&mut WriteTx<'_>) -> atlas_core::Result<()>) {
            let mut guard = self.inner.lock().unwrap();
            let inner = guard.as_mut().expect("live index running");
            let store = inner.session.current_mut().unwrap();
            store.write(write).unwrap();
            let g = Graph::load(store, Load::Structure).unwrap();
            *self.graph.lock().unwrap() = Some(Arc::new(g));
        }

        /// One update as the watcher thread runs it: `Updating`, `delay`
        /// of work, the store written and the graph reloaded, `Changed`
        /// when `change` is not empty, `Updated`.
        pub fn batch(
            &self,
            files: u64,
            delay: Duration,
            write: impl FnOnce(&mut WriteTx<'_>) -> atlas_core::Result<()>,
            change: GraphChange,
        ) {
            let mut guard = self.inner.lock().unwrap();
            let inner = guard.as_mut().expect("live index running");
            (inner.events)(IndexEvent::Updating { files });
            std::thread::sleep(delay);
            let store = inner.session.current_mut().unwrap();
            store.write(write).unwrap();
            let g = Graph::load(store, Load::Structure).unwrap();
            *self.graph.lock().unwrap() = Some(Arc::new(g));
            if !change.is_empty() {
                (inner.events)(IndexEvent::Changed(change));
            }
            (inner.events)(IndexEvent::Updated);
        }

        /// A burst: the store written once, then one update per change,
        /// back to back, as fast as a watcher thread can send them.
        pub fn burst(
            &self,
            write: impl FnOnce(&mut WriteTx<'_>) -> atlas_core::Result<()>,
            changes: Vec<GraphChange>,
        ) {
            let mut guard = self.inner.lock().unwrap();
            let inner = guard.as_mut().expect("live index running");
            let store = inner.session.current_mut().unwrap();
            store.write(write).unwrap();
            let g = Graph::load(store, Load::Structure).unwrap();
            *self.graph.lock().unwrap() = Some(Arc::new(g));
            for change in changes {
                (inner.events)(IndexEvent::Updating { files: 1 });
                (inner.events)(IndexEvent::Changed(change));
                (inner.events)(IndexEvent::Updated);
            }
        }
    }
}

use atlas_index::GraphChange;
use live_fake::{Ctl, Starter};

/// The id and row of the fake pipeline's file `i` (or any path).
fn row(path: &str) -> NodeRow {
    let p = RepoPath::try_from(path).unwrap();
    NodeRow {
        id: NodeId::derive(&p, path, NodeKind::File),
        parent: None,
        kind: NodeKind::File,
        subkind: Subkind::from(FileKind::Source),
        name: path.rsplit('/').next().unwrap().to_owned(),
        path: p,
        file: None,
        start_line: 0,
        end_line: 0,
        lang: Lang::Rust,
        flags: NodeFlags::EMPTY,
        content_hash: None,
    }
}

fn fake_path(i: usize) -> String {
    format!("src/m{}/f{i}.rs", i % 3)
}

fn open_with_live(files: usize) -> (tempfile::TempDir, PathBuf, PathBuf, Main, Arc<Ctl>) {
    let (tmp, root, cache) = dirs();
    let ctl = Arc::new(Ctl::default());
    let mut m = open_live(
        &root,
        &cache,
        Fake::new(files, 0),
        Arc::new(Starter(ctl.clone())),
    );
    m.until(LIMIT, |m| {
        m.live.iter().any(|l| l.on) && m.phase() == Some(IndexPhase::Ready)
    });
    (tmp, root, cache, m, ctl)
}

/// Runs `f` on a thread (the fake's watcher thread) while the main thread
/// keeps drawing until `done`.
fn on_watcher(m: &mut Main, f: impl FnOnce() + Send + 'static, done: impl Fn(&Main) -> bool) {
    let t = std::thread::spawn(f);
    m.until(LIMIT, done);
    t.join().unwrap();
}

#[test]
fn a_changed_file_reaches_the_scene_and_the_interface() {
    let (_tmp, _root, _cache, mut m, ctl) = open_with_live(9);
    assert_eq!(ctl.starts.load(Ordering::SeqCst), 1);
    let batches = m.batches;
    let r = row(&fake_path(4));
    let id = r.id;
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.batch(
                1,
                Duration::ZERO,
                |w| w.set_metrics(&[(id, MetricKey::Loc, 900.0)]),
                GraphChange {
                    updated: vec![id],
                    size_changed: vec![(id, 14, 900)],
                    ..GraphChange::default()
                },
            );
        },
        |m| !m.changes.is_empty() && m.phase() == Some(IndexPhase::Ready),
    );
    assert!(m.batches > batches, "a scene diff went out");
    let change = &m.changes[0];
    assert!(change.files.contains(&atlas_api::NodeId::from(id)));
    assert!(!change.more);
    assert!(change.timing.index_ms >= 0.0);
    assert!(m.repo.update_timing.is_some_and(|t| t.apply_ms.is_some()));
    assert!(
        m.repo
            .update_timing
            .unwrap()
            .line()
            .starts_with("atlas update: files=1 watch_to_index_ms=")
    );
}

/// The catch-up with the disk while the live index opens is shown, but
/// timed as a catch-up: its walk is not a save's delay (#273).
#[test]
fn the_catch_up_is_not_timed_as_a_save() {
    let (_tmp, root, cache) = dirs();
    let ctl = Arc::new(Ctl::default());
    let id = row(&fake_path(4)).id;
    *ctl.catch_up.lock().unwrap() = Some(GraphChange {
        updated: vec![id],
        ..GraphChange::default()
    });
    let mut m = open_live(
        &root,
        &cache,
        Fake::new(9, 0),
        Arc::new(Starter(ctl.clone())),
    );
    m.until(LIMIT, |m| {
        m.live.iter().any(|l| l.on)
            && m.phase() == Some(IndexPhase::Ready)
            && m.repo.update_timing.is_some_and(|t| t.apply_ms.is_some())
    });
    let first = m.repo.update_timing.unwrap();
    assert!(first.catch_up, "{first:?}");
    assert!(first.line().starts_with("atlas catch-up: catch_up_ms="));
    let changes = m.changes.len();
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.batch(
                1,
                Duration::ZERO,
                |w| w.set_metrics(&[(id, MetricKey::Loc, 900.0)]),
                GraphChange {
                    updated: vec![id],
                    size_changed: vec![(id, 14, 900)],
                    ..GraphChange::default()
                },
            );
        },
        |m| m.changes.len() > changes && m.phase() == Some(IndexPhase::Ready),
    );
    let save = m.repo.update_timing.unwrap();
    assert!(!save.catch_up, "{save:?}");
    assert!(save.line().starts_with("atlas update: files=1 "));
}

fn label(m: &Main, kind: LabelKind, index: u32) -> (NodeId, String) {
    let labels = m.labels.as_ref().expect("scene has a label source");
    let mut name = String::new();
    let target = LabelTarget {
        kind,
        index,
        floor: 0,
    };
    labels.text(target, &mut name);
    (NodeId(labels.id(kind, index)), name)
}

#[test]
fn adding_and_deleting_files_change_the_layout() {
    let (_tmp, _root, _cache, mut m, ctl) = open_with_live(9);
    let new = row("src/m0/new.rs");
    let new_id = new.id;
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.batch(
                1,
                Duration::ZERO,
                |w| {
                    w.upsert_nodes(&[new])?;
                    w.set_metrics(&[(new_id, MetricKey::Loc, 30.0)])
                },
                GraphChange {
                    added: vec![new_id],
                    ..GraphChange::default()
                },
            );
        },
        |m| !m.changes.is_empty(),
    );
    assert!(m.changes[0].layout_changed, "a new plot");
    let added = (new_id, "new.rs".to_owned());
    assert!((0..10).any(|i| label(&m, LabelKind::File, i) == added));
    assert!(
        m.changes[0]
            .nodes
            .as_ref()
            .unwrap()
            .file_path(new_id)
            .is_some()
    );
    let gone = row(&fake_path(2)).id;
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.batch(
                1,
                Duration::ZERO,
                |w| w.delete_nodes(&[gone]),
                GraphChange {
                    removed: vec![gone],
                    ..GraphChange::default()
                },
            );
        },
        |m| m.changes.len() >= 2,
    );
    let del = &m.changes[1];
    assert!(del.layout_changed, "a plot freed");
    assert!(del.files.contains(&atlas_api::NodeId::from(gone)));
    assert!(del.nodes.as_ref().unwrap().file_path(gone).is_none());
    assert!((0..9).any(|i| label(&m, LabelKind::File, i) == added));
    assert!((0..10).all(|i| label(&m, LabelKind::File, i).0 != gone));
    assert!(label(&m, LabelKind::File, 9).1.is_empty());
}

#[test]
fn the_phase_goes_updating_and_back_while_frames_keep_coming() {
    let (_tmp, _root, _cache, mut m, ctl) = open_with_live(9);
    m.index.clear();
    m.max_drain_ms = 0.0;
    m.max_gap_ms = 0.0;
    let id = row(&fake_path(1)).id;
    let c = ctl.clone();
    let frames = m.frames;
    on_watcher(
        &mut m,
        move || {
            // A slow pipeline: 400 ms between Updating and Changed.
            c.batch(
                1,
                Duration::from_millis(400),
                |w| w.set_metrics(&[(id, MetricKey::Loc, 99.0)]),
                GraphChange {
                    size_changed: vec![(id, 11, 99)],
                    ..GraphChange::default()
                },
            );
        },
        |m| !m.changes.is_empty() && m.phase() == Some(IndexPhase::Ready),
    );
    let phases: Vec<IndexPhase> = m.index.iter().map(|s| s.phase).collect();
    assert_eq!(phases, [IndexPhase::Updating, IndexPhase::Ready]);
    // The counts of the ready index stay through the update.
    assert_eq!(m.index[0].done, 9);
    // Frames kept coming while the 400 ms update ran: the count depends on
    // the runner (a loaded macOS runner drew 20), so only a floor of a few
    // frames is asserted here; the gap and drain bounds below are what show
    // the main thread never waited on the pipeline.
    assert!(m.frames - frames >= 3, "{} frames", m.frames - frames);
    assert!(m.max_drain_ms < 50.0, "a drain took {} ms", m.max_drain_ms);
    assert!(m.max_gap_ms < 250.0, "a frame gap of {} ms", m.max_gap_ms);

    // A batch that changes nothing still ends in Ready.
    m.index.clear();
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.batch(
                1,
                Duration::from_millis(100),
                |_| Ok(()),
                GraphChange::default(),
            )
        },
        |m| m.phase() == Some(IndexPhase::Ready),
    );
    let phases: Vec<IndexPhase> = m.index.iter().map(|s| s.phase).collect();
    assert_eq!(phases, [IndexPhase::Updating, IndexPhase::Ready]);
    assert_eq!(m.changes.len(), 1, "no change, no run");
}

#[test]
fn a_burst_of_a_thousand_files_is_shown_in_few_runs() {
    let (_tmp, _root, _cache, mut m, ctl) = open_with_live(1000);
    let frames = m.frames;
    m.max_drain_ms = 0.0;
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            // A branch checkout: one update per file, back to back.
            let ids: Vec<NodeId> = (0..1000).map(|i| row(&fake_path(i)).id).collect();
            let metrics: Vec<_> = ids.iter().map(|&id| (id, MetricKey::Loc, 500.0)).collect();
            let changes = ids
                .iter()
                .enumerate()
                .map(|(i, &id)| GraphChange {
                    size_changed: vec![(id, 10 + i as u32, 500)],
                    ..GraphChange::default()
                })
                .collect();
            c.burst(|w| w.set_metrics(&metrics), changes);
        },
        |m| {
            m.phase() == Some(IndexPhase::Ready)
                && m.changes.iter().map(|c| c.timing.files).sum::<u64>() == 1000
        },
    );
    let runs = m.changes.len();
    assert!(runs <= 10, "{runs} runs for 1,000 batches");
    assert!(m.changes.iter().any(|c| c.more), "over 100 nodes: `more`");
    assert!(m.max_drain_ms < 50.0, "a drain took {} ms", m.max_drain_ms);
    assert!(m.frames > frames);
}

#[test]
fn a_live_index_that_cannot_start_leaves_the_app_working() {
    let (_tmp, root, cache) = dirs();
    let ctl = Arc::new(Ctl::default());
    *ctl.refuse.lock().unwrap() = Some("too many watched folders".into());
    let fake = Fake::new(6, 0);
    let mut m = open_live(&root, &cache, fake.clone(), Arc::new(Starter(ctl.clone())));
    m.until(LIMIT, |m| {
        m.live.iter().any(|l| !l.on) && m.phase() == Some(IndexPhase::Ready)
    });
    let off = m.live.last().unwrap();
    assert!(
        off.reason
            .as_deref()
            .unwrap()
            .contains("too many watched folders")
    );
    assert_eq!(m.phase(), Some(IndexPhase::Ready));
    // Rebuild is the manual refresh, and it can start live updates again.
    *ctl.refuse.lock().unwrap() = None;
    m.repo.session.rebuild();
    m.until(LIMIT, |m| {
        m.live.last().is_some_and(|l| l.on) && m.phase() == Some(IndexPhase::Ready)
    });
    assert_eq!(fake.runs.load(Ordering::SeqCst), 2);
    assert_eq!(m.phase(), Some(IndexPhase::Ready));
}

#[test]
fn rebuild_stops_the_live_index_and_starts_it_again() {
    let (_tmp, _root, _cache, mut m, ctl) = open_with_live(6);
    m.repo.session.rebuild();
    m.until(LIMIT, |m| m.ready.len() == 2);
    m.until(LIMIT, |_| ctl.starts.load(Ordering::SeqCst) == 2);
    assert_eq!(ctl.stops.load(Ordering::SeqCst), 1);
    assert!(ctl.running());
}

#[test]
fn shutdown_with_live_updates_running_releases_the_index() {
    let (_tmp, root, cache, m, ctl) = open_with_live(6);
    assert!(ctl.running());
    let t = Instant::now();
    assert!(m.repo.session.shutdown(Duration::from_secs(2)));
    assert!(t.elapsed() < Duration::from_secs(2));
    assert!(!ctl.running(), "stopped before the session ended");
    let dir = place::cache_dir(&cache, &root).unwrap();
    let s = atlas_graph::session::Session::open(&dir).unwrap();
    assert_eq!(s.role, atlas_graph::session::Role::Writer);
}

#[test]
fn shutdown_does_not_wait_for_a_live_index_still_opening() {
    let (_tmp, root, cache) = dirs();
    let ctl = Arc::new(Ctl::default());
    *ctl.open_delay.lock().unwrap() = Duration::from_secs(3);
    let mut m = open_live(
        &root,
        &cache,
        Fake::new(6, 0),
        Arc::new(Starter(ctl.clone())),
    );
    m.until(LIMIT, |m| !m.ready.is_empty());
    let t = Instant::now();
    assert!(m.repo.session.shutdown(SHUTDOWN_LIMIT));
    assert!(t.elapsed() < SHUTDOWN_LIMIT);
    // Once it has opened, its thread finds the session gone and lets go.
    let end = Instant::now() + LIMIT;
    while ctl.starts.load(Ordering::SeqCst) == 0 || ctl.running() {
        assert!(Instant::now() < end, "the late live index was never shut");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_ready_index_publishes_every_lens_with_real_scales() {
    use atlas_api::LensScale;
    let (_tmp, root, cache) = dirs();
    let fake = Fake::new(10, 0);
    let mut m = open(&root, &cache, fake);
    m.until(LIMIT, |m| !m.ready.is_empty() && !m.lenses.is_empty());
    let l = m.lenses.last().unwrap();
    let ids: Vec<_> = l.iter().map(|i| i.id).collect();
    assert_eq!(
        ids,
        [
            LensId::Structure,
            LensId::Size,
            LensId::Dependencies,
            LensId::Cycles,
            LensId::Unused,
            LensId::Churn,
            LensId::Age,
            LensId::Owners,
            LensId::KnowledgeRisk,
            LensId::Complexity,
            LensId::Language,
            LensId::PublicApi,
            LensId::Custom,
        ]
    );
    // No history: the Owners legend names no author, every file is "Not
    // blamed".
    let LensScale::Classes { classes } = &l[7].scale else {
        panic!("{:?}", l[7].scale);
    };
    assert_eq!(
        classes.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["Others", "Not blamed"]
    );
    assert!(classes[1].files > 0 && classes[0].files == 0);
    assert_eq!(l[5].history, atlas_api::LensHistory::Window);
    assert_eq!(l[0].history, atlas_api::LensHistory::None);
    assert!(
        matches!(&l[0].scale, LensScale::Categorical { entries, .. } if !entries.is_empty()),
        "{:?}",
        l[0].scale
    );
    assert!(l[0].note.is_none());
    assert!(l[0].uses_connections && !l[1].uses_connections);
    assert!(
        matches!(&l[2].scale, LensScale::TwoHue { min, max, .. } if *min == 0.0 && *max == 0.0),
        "{:?}",
        l[2].scale
    );
    // No measures: every file is in the quiet class.
    let LensScale::Classes { classes } = &l[3].scale else {
        panic!("{:?}", l[3].scale);
    };
    assert_eq!(classes.len(), 2);
    assert!(classes[0].files > 0 && classes[1].files == 0);
    assert_eq!(classes[0].colour, None);
    assert_eq!(classes[1].colour.as_deref(), Some("#D55E00"));
    assert!(l[4].note.as_deref().is_some_and(|n| n.contains("M3")));
    let LensScale::Sequential { min, max, unit } = &l[1].scale else {
        panic!("{:?}", l[1].scale);
    };
    assert_eq!(unit, "lines");
    assert!(min <= max);
}

/// #561: before a lens file the Custom lens is flat and says how to load
/// one; with one, its range and its note (paths that are not in the
/// repository are counted) arrive as a new lens list, and the lens on
/// screen is rebuilt.
#[test]
fn a_custom_lens_file_gives_the_lens_its_range_and_note() {
    use atlas_api::LensScale;
    let (_tmp, root, cache) = dirs();
    let mut m = open(&root, &cache, Fake::new(10, 0));
    m.until(LIMIT, |m| !m.ready.is_empty() && !m.lenses.is_empty());
    let before = m.lenses.last().unwrap()[12].clone();
    assert_eq!(before.id, LensId::Custom);
    assert!(
        before
            .note
            .as_deref()
            .is_some_and(|n| n.contains("No file loaded"))
    );
    let mut values = atlas_scene::CustomValues::default();
    assert!(values.insert("src/m0/f0.rs", 2.0, None));
    assert!(values.insert("src/m1/f1.rs", 30.0, Some(7.0)));
    assert!(values.insert("src/gone.rs", 1.0, None));
    let seen = m.lenses.len();
    m.repo.session.set_custom_lens(Arc::new(values));
    m.repo.set_lens(LensId::Custom);
    // Wait for the list the file brings: a list from the Git lens values
    // (#558), read on their own thread after the city is shown, can land
    // first.
    m.until(LIMIT, |m| {
        m.lenses.len() > seen
            && m.lenses.last().unwrap()[12]
                .note
                .as_deref()
                .is_some_and(|n| !n.contains("No file loaded"))
    });
    let after = m.lenses.last().unwrap()[12].clone();
    assert!(
        after
            .note
            .as_deref()
            .is_some_and(|n| n.starts_with("1 of 3 paths")),
        "{:?}",
        after.note
    );
    let LensScale::Sequential { min, max, unit } = &after.scale else {
        panic!("{:?}", after.scale)
    };
    assert_eq!((*min, *max), (0.0, 30.0));
    assert_eq!(unit, "your units");
    // The other lenses do not change.
    assert_eq!(m.lenses.last().unwrap()[..5], m.lenses[seen - 1][..5]);
}

#[test]
fn replacing_custom_values_refreshes_facts_even_with_an_identical_legend() {
    let (_tmp, root, cache) = dirs();
    let mut m = open(&root, &cache, Fake::new(10, 0));
    m.until(LIMIT, |m| !m.ready.is_empty());
    m.repo.set_lens(LensId::Custom);
    let a = fake_path(1);
    let b = fake_path(2);
    for (n, (first, second)) in [(7.0, 3.0), (3.0, 7.0)].into_iter().enumerate() {
        let mut values = atlas_scene::CustomValues::default();
        assert!(values.insert(&a, 2.0, Some(first)));
        assert!(values.insert(&b, 2.0, Some(second)));
        let seen = m.lenses.len();
        m.repo.session.set_custom_lens(Arc::new(values));
        m.until(LIMIT, |m| m.custom_refreshes.len() > n);
        assert_eq!(m.custom_refreshes.len(), n + 1);
        assert!(m.custom_refreshes[n] > seen);
        assert_eq!(filter_fact(&m, row(&a).id, LensId::Custom).value, first);
        assert_eq!(filter_fact(&m, row(&b).id, LensId::Custom).value, second);
    }
    let legend = |i: usize| &m.lenses[m.custom_refreshes[i] - 1][12];
    assert_eq!(legend(0), legend(1));
}

#[test]
fn the_lens_list_is_the_same_for_the_same_graph() {
    let (_tmp, root, cache) = dirs();
    let mut first = open(&root, &cache, Fake::new(10, 0));
    first.until(LIMIT, |m| !m.ready.is_empty() && !m.lenses.is_empty());
    let a = first.lenses.last().unwrap().clone();
    assert!(first.repo.session.shutdown(SHUTDOWN_LIMIT));
    let mut second = open(&root, &cache, Fake::new(10, 0));
    second.until(LIMIT, |m| !m.ready.is_empty() && !m.lenses.is_empty());
    assert_eq!(&a, second.lenses.last().unwrap());
}

/// #422, SDD 17.3 "buildings, then connections": the city reaches Ready as
/// it would without links; the connections are being found after it, by
/// the live index, and measured as soon as its first pass ends.
#[test]
fn the_buildings_never_wait_for_the_connections() {
    let (_tmp, root, cache) = dirs();
    let ctl = Arc::new(Ctl::default());
    ctl.links_on.store(true, Ordering::SeqCst);
    let mut m = open_live(
        &root,
        &cache,
        Fake::new(9, 0),
        Arc::new(Starter(ctl.clone())),
    );
    m.until(LIMIT, |m| {
        m.live.iter().any(|l| l.on) && m.phase() == Some(IndexPhase::Ready)
    });
    let mut named: Vec<IndexStage> = m.index.iter().filter_map(|s| s.stage).collect();
    named.dedup();
    assert_eq!(
        named,
        [IndexStage::Walk, IndexStage::Place, IndexStage::Parse]
    );
    let l = m.links.last().unwrap();
    assert_eq!(l.phase, atlas_api::LinksPhase::Resolving);
    assert!(!l.measures_current);
    // A step of the first pass, more to come: still resolving, not measured.
    let id = row(&fake_path(4)).id;
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || c.links(vec![id], 3),
        |m| m.links.last().is_some_and(|l| l.files.is_some()),
    );
    assert_eq!(
        m.links.last().unwrap().phase,
        atlas_api::LinksPhase::Resolving
    );
    assert!(ctl.measures.lock().unwrap().is_empty());
    // The pass ends: ready, and measured at once.
    let ended = Instant::now();
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || c.links(Vec::new(), 0),
        |m| m.links.last().is_some_and(|l| l.measures_current),
    );
    assert_eq!(m.links.last().unwrap().phase, atlas_api::LinksPhase::Ready);
    let asked = ctl.measures.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].duration_since(ended) < super::driver::MEASURE_QUIET,
        "no quiet time after the first pass"
    );
    // Without links the connections are off.
    let (_tmp, root, cache) = dirs();
    let mut m = open(&root, &cache, Fake::new(4, 0));
    m.until(LIMIT, |m| !m.ready.is_empty() && !m.links.is_empty());
    assert_eq!(m.links.last().unwrap().phase, atlas_api::LinksPhase::Off);
}

/// #443: the history run's events become the status the interface shows:
/// reading, then blame against its total, then ready with whether the
/// history is whole and how far back it goes; data changes are flagged
/// once the rows reach the graph and again when the run ends.
#[test]
fn history_events_reach_the_interface() {
    use atlas_api::HistoryPhase as P;
    use atlas_index::{HistoryEvent as E, HistoryRun, HistorySummary};
    let (_tmp, _root, _cache, mut m, ctl) = open_with_live(9);
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.history(E::Started);
            c.history(E::Progress { commits: 40 });
        },
        |m| m.history.last().is_some_and(|h| h.commits == 40),
    );
    assert_eq!(m.history.last().unwrap().phase, P::Reading);
    assert!(m.history.iter().all(|h| !h.data_changed));
    // Blame starts: the history rows are in the graph.
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || c.history(E::BlameProgress { done: 0, total: 12 }),
        |m| m.history.last().is_some_and(|h| h.phase == P::Blaming),
    );
    let h = m.history.last().unwrap().clone();
    assert_eq!((h.blame_done, h.blame_total, h.data_changed), (0, 12, true));
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.history(E::BlameProgress {
                done: 12,
                total: 12,
            });
            c.history(E::Finished(HistorySummary {
                run: HistoryRun::Full,
                commits: 55,
                complete: false,
                oldest_time: 1_700_000_000,
                ..HistorySummary::default()
            }));
        },
        |m| m.history.last().is_some_and(|h| h.phase == P::Ready),
    );
    let h = m.history.last().unwrap();
    assert_eq!((h.commits, h.blame_done, h.blame_total), (55, 12, 12));
    assert!(!h.complete);
    assert_eq!(h.oldest_time, Some(1_700_000_000.0));
    assert!(h.data_changed);
    // A fast stream of counts is published a few times a second.
    let before = m.history.len();
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.history(E::Started);
            for n in 0..2000 {
                c.history(E::Progress { commits: n });
            }
        },
        |m| m.history.last().is_some_and(|h| h.commits == 1999),
    );
    let published = m.history.len() - before;
    assert!(published < 100, "{published} updates for 2,000 counts");
}

/// #422, open point A: link updates reach the interface with the files
/// they changed; measures go stale and are computed again only once the
/// background pass is done and updates have been quiet for
/// [`driver::MEASURE_QUIET`].
#[test]
fn link_changes_reach_the_interface_and_measures_wait_for_quiet() {
    let quiet = super::driver::MEASURE_QUIET;
    let (_tmp, _root, _cache, mut m, ctl) = open_with_live(9);
    // The fake pipeline has no links: the live index's first step brings
    // them (an index made before links were on).
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || c.links(Vec::new(), 0),
        |m| {
            m.links
                .last()
                .is_some_and(|l| l.phase == atlas_api::LinksPhase::Ready)
        },
    );
    // Opening asks for one measure once quiet (stored measures may be old).
    m.until(LIMIT, |m| {
        m.links.last().is_some_and(|l| l.measures_current)
    });
    assert_eq!(ctl.measures.lock().unwrap().len(), 1);
    let id = row(&fake_path(4)).id;

    // A save rewrote connections; 5 referrers wait for the background pass.
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || c.links(vec![id], 5),
        |m| m.links.last().is_some_and(|l| l.files.is_some()),
    );
    let l = m.links.last().unwrap().clone();
    assert_eq!(l.phase, atlas_api::LinksPhase::Updating);
    assert!(!l.measures_current);
    assert_eq!(l.files, Some((vec![atlas_api::NodeId::from(id)], false)));
    // Past the quiet time, still updating: no measure.
    let end = Instant::now() + quiet + Duration::from_millis(300);
    while Instant::now() < end {
        m.frame();
        std::thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(ctl.measures.lock().unwrap().len(), 1, "not while updating");
    // The background pass ends: measured at once (quiet long enough).
    let done_at = Instant::now();
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || c.links(Vec::new(), 0),
        |m| m.links.last().is_some_and(|l| l.measures_current),
    );
    {
        let asked = ctl.measures.lock().unwrap();
        assert_eq!(asked.len(), 2);
        assert!(asked[1] >= done_at);
    }
    assert_eq!(m.links.last().unwrap().phase, atlas_api::LinksPhase::Ready);

    // A body save: the measure waits for the quiet time after it.
    let saved_at = Instant::now();
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || c.links(vec![id], 0),
        |m| m.links.last().is_some_and(|l| !l.measures_current),
    );
    m.until(LIMIT, |m| {
        m.links.last().is_some_and(|l| l.measures_current)
    });
    let asked = ctl.measures.lock().unwrap();
    assert_eq!(asked.len(), 3);
    assert!(
        asked[2].duration_since(saved_at) >= quiet,
        "measured after {:?}",
        asked[2].duration_since(saved_at)
    );
}

fn block_flags(m: &Main, id: NodeId) -> u8 {
    use crate::api::NodePaths;
    use atlas_api::frame::{NodeListMeta, decode_node_list, encode_node_list};

    let paths = nodes::SharedPaths::default();
    paths.set(m.lookup.clone().unwrap());
    let rows = paths
        .block_metrics(&[id], LensId::Size, atlas_api::Theme::Blueprint, false)
        .unwrap();
    let meta = NodeListMeta {
        total: 1,
        value_unit: "normalised height".into(),
    };
    let bytes = encode_node_list(&meta, &rows).unwrap();
    let (_, decoded) = decode_node_list(&bytes).unwrap();
    assert_eq!(decoded[0].id, id.0);
    decoded[0].flags
}

fn filter_fact(m: &Main, id: NodeId, lens: LensId) -> atlas_api::frame::NodeRow {
    use crate::api::NodePaths;

    let paths = nodes::SharedPaths::default();
    paths.set(m.lookup.clone().unwrap());
    let ids = [row("gone.rs").id, id];
    let mut rows = paths
        .block_metrics(&ids, lens, atlas_api::Theme::Night, true)
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, id.0);
    rows.pop().unwrap()
}

#[test]
fn filter_facts_return_raw_values_and_skip_missing_ids() {
    let (_tmp, _root, _cache, m, _ctl) = open_with_live(11);
    let id = row(&fake_path(4)).id;
    let size = filter_fact(&m, id, LensId::Size);
    assert_eq!(size.flags, 1);
    assert_eq!(size.value, 14.0);
    assert_eq!(filter_fact(&m, id, LensId::Language).name, "Rust");
    for lens in [LensId::Custom, LensId::Complexity, LensId::Churn] {
        assert_eq!(filter_fact(&m, id, lens).flags, 0);
    }
}

#[test]
fn zero_exports_require_a_complete_parse_to_mean_internal() {
    let (_tmp, _root, _cache, mut m, ctl) = open_with_live(9);
    let mut failed = row(&fake_path(1));
    failed.flags.insert(NodeFlags::NOT_PARSED);
    let id = failed.id;
    let recovered = row(&fake_path(0)).id;
    let internal = row(&fake_path(2)).id;
    on_watcher(
        &mut m,
        move || {
            ctl.batch(
                3,
                Duration::ZERO,
                |w| {
                    w.upsert_nodes(&[failed])?;
                    w.set_metrics(&[
                        (id, MetricKey::ExportedCount, 0.0),
                        (id, MetricKey::FanIn, 2.0),
                        (id, MetricKey::MaxComplexity, 4.0),
                        (recovered, MetricKey::ExportedCount, 0.0),
                        (internal, MetricKey::ExportedCount, 0.0),
                    ])
                },
                GraphChange {
                    updated: vec![id, recovered, internal],
                    ..GraphChange::default()
                },
            );
        },
        |m| !m.changes.is_empty() && m.phase() == Some(IndexPhase::Ready),
    );
    for unknown in [id, recovered] {
        let api = filter_fact(&m, unknown, LensId::PublicApi);
        assert_eq!(api.flags, 0);
        assert!(api.name.is_empty());
    }
    for lens in [LensId::Complexity, LensId::Cycles, LensId::Unused] {
        let fact = filter_fact(&m, id, lens);
        assert_eq!(fact.flags, 0);
        assert!(fact.name.is_empty());
    }
    let incoming = filter_fact(&m, id, LensId::Dependencies);
    assert_eq!(incoming.flags, 1);
    assert_eq!(incoming.value, 2.0);
    let api = filter_fact(&m, internal, LensId::PublicApi);
    assert_eq!(api.flags, 1);
    assert_eq!(api.value, 0.0);
    assert_eq!(api.name, "Internal");
}

/// #444: when a measure run lands, the shown lens is sent to the scene
/// again with the new values and the legends carry the new ranges, with no
/// file change needed.
#[test]
fn new_measures_reach_the_lenses() {
    use atlas_api::LensScale;
    let (_tmp, _root, _cache, mut m, ctl) = open_with_live(11);
    let id = row(&fake_path(4)).id;
    assert!(m.spots.is_empty());
    assert_eq!(block_flags(&m, id), 0);
    let before_measure = filter_fact(&m, id, LensId::Cycles);
    assert_eq!(before_measure.flags, 0);
    assert!(before_measure.name.is_empty());
    assert!(!label(&m, LabelKind::District, 0).1.is_empty());
    let mut modules: Vec<_> = (0..3).map(|i| label(&m, LabelKind::Module, i).1).collect();
    modules.sort();
    assert_eq!(modules, ["m0", "m1", "m2"]);
    ctl.quietly(|w| {
        w.set_metrics(&[
            (id, atlas_core::MetricKey::FanOut, 4.0),
            (id, atlas_core::MetricKey::Reach, 6.0),
            (id, atlas_core::MetricKey::Hub, 1.0),
        ])
    });
    let before = m.lens_sets;
    let c = ctl.clone();
    // The measures as current, and the lens list with them. A lens list
    // from the Git lens values (#558), read after the city is shown, can
    // carry the new fan-out before the measures are published.
    let has_fan_out = |m: &Main| {
        m.links.last().is_some_and(|l| l.measures_current)
            && m.lenses
                .last()
                .is_some_and(|l| matches!(l[2].scale, LensScale::TwoHue { max, .. } if max == 4.0))
    };
    on_watcher(&mut m, move || c.links(Vec::new(), 0), has_fan_out);
    assert!(m.links.last().unwrap().measures_current);
    // Structure (shown) reads reach: the scene got the new values.
    m.until(LIMIT, |m| m.lens_sets > before);
    assert_eq!(m.spots.len(), 1);
    let spot = m.spots[0];
    assert_eq!(spot.flags, 0x30);
    assert_eq!(block_flags(&m, id), 0x30);
    let after_measure = filter_fact(&m, id, LensId::Cycles);
    assert_eq!(after_measure.flags, 1);
    assert_eq!(after_measure.value, 0.0);
    assert_eq!(after_measure.name, "Not in a cycle");
    assert_eq!(filter_fact(&m, id, LensId::Structure).value, 6.0);
    let file = label(&m, LabelKind::File, spot.file);
    assert_eq!(file, (id, "f4.rs".to_owned()));

    // A new measure on a lens that doesn't use links still replaces marks.
    let before = m.lens_sets;
    m.repo.set_lens(LensId::Size);
    m.repo.set_theme(atlas_api::Theme::Blueprint);
    m.until(LIMIT, |m| m.lens_sets > before);
    assert_eq!(label(&m, LabelKind::File, spot.file), file);
    let higher: Vec<_> = (0..11)
        .map(|i| row(&fake_path(i)).id)
        .filter(|&other| other != id)
        .map(|other| (other, MetricKey::Reach, 8.0))
        .collect();
    ctl.quietly(|w| {
        w.delete_metrics(&[id], &[MetricKey::Hub])?;
        w.set_metrics(&higher)
    });
    ctl.links(vec![id], 0);
    m.until(LIMIT, |m| m.spots.len() == 10);
    for s in m.spots.iter() {
        assert_ne!(label(&m, LabelKind::File, s.file).0, id);
    }
    assert_eq!(block_flags(&m, id), 0);
    assert_eq!(label(&m, LabelKind::File, spot.file), file);
}

fn ask(label: &str, nodes: Vec<NodeId>) -> Option<crate::session::HighlightAsk> {
    Some(crate::session::HighlightAsk {
        label: label.into(),
        nodes: nodes.into(),
        tiers: None,
    })
}

/// A highlight set (#348): files are lit and counted, unknown ids are
/// counted as not on the map, the set survives a file going away, and a
/// clear publishes `None`.
#[test]
fn a_highlight_lights_files_and_follows_changes() {
    let (_tmp, _root, _cache, mut m, ctl) = open_with_live(9);
    let lit: Vec<NodeId> = [0, 3, 6, 4]
        .iter()
        .map(|&i| row(&fake_path(i)).id)
        .collect();
    let mut nodes = lit.clone();
    nodes.push(NodeId(42));
    nodes.push(lit[0]);
    let batches = m.batches;
    m.repo.session.set_highlight(ask("Search: f", nodes));
    m.until(LIMIT, |m| m.highlights.iter().any(Option::is_some));
    assert!(m.batches > batches, "the scene blends to the lit lens");
    let h = m.highlights.last().unwrap().clone().unwrap();
    assert_eq!(h.info.label, "Search: f");
    assert_eq!((h.info.lit, h.info.not_on_map), (4, 1));
    // f0, f3, f6 are in src/m0 and f4 in src/m1.
    assert_eq!(
        h.info.districts as usize,
        h.counts.districts.iter().filter(|&&n| n > 0).count()
    );
    assert_eq!(h.counts.lit, 4);
    assert_eq!(h.marks.rows.len(), 4);
    assert_eq!(h.marks.meta.generation, h.info.generation);

    // A lit file goes: the set follows, one fewer lit.
    let gone = lit[1];
    let c = ctl.clone();
    let seen = m.highlights.len();
    on_watcher(
        &mut m,
        move || {
            c.batch(
                1,
                Duration::ZERO,
                |w| w.delete_nodes(&[gone]),
                GraphChange {
                    removed: vec![gone],
                    ..GraphChange::default()
                },
            );
        },
        move |m| m.highlights.len() > seen,
    );
    let after = m.highlights.last().unwrap().clone().unwrap();
    assert_eq!(after.info.lit, 3);
    assert!(after.info.generation > h.info.generation);

    m.repo.session.set_highlight(None);
    let seen = m.highlights.len();
    m.until(LIMIT, |m| m.highlights.len() > seen);
    assert_eq!(m.highlights.last(), Some(&None));
}

// --------------------------------------------------------- highways (#454)

/// An import from `from` to `to`, as the only outgoing edge of `from`.
fn import(from: usize, to: usize) -> (NodeId, Vec<atlas_graph::FileEdge>) {
    (
        row(&fake_path(from)).id,
        vec![atlas_graph::FileEdge {
            dst: row(&fake_path(to)).id,
            kind: atlas_core::EdgeKind::Imports,
            confidence: atlas_core::Confidence::Exact,
            count: 1,
        }],
    )
}

#[test]
fn highways_follow_the_connections_and_the_zoom_level() {
    use atlas_scene::ribbons::Grain;
    let (_tmp, root, cache) = dirs();
    let ctl = Arc::new(Ctl::default());
    ctl.links_on.store(true, Ordering::SeqCst);
    let mut m = open_live(
        &root,
        &cache,
        Fake::new(9, 0),
        Arc::new(Starter(ctl.clone())),
    );
    // The map is at Modules level from the start (the three folders of the
    // fake are three modules of one district).
    m.repo.set_grain(Some(Grain::Module));
    m.until(LIMIT, |m| {
        m.live.iter().any(|l| l.on) && m.phase() == Some(IndexPhase::Ready)
    });
    // A new index holds no connections: no highways yet.
    assert!(m.ribbons.iter().all(|r| r.ribbons.is_empty()));
    // The inspector holds the lookup from before background resolution.
    let nodes = m.lookup.clone().unwrap();
    let connections = || {
        let query = super::queries::Query::Connections {
            node: row(&fake_path(0)).id,
        };
        nodes.link_query_in(None, &query).unwrap().1
    };
    assert!(connections().is_empty());
    // The first pass finds an import between two modules: one highway.
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.set_edges(&atlas_graph::EdgeDelta {
                files: vec![import(0, 1)],
            })
        },
        |m| m.ribbons.last().is_some_and(|r| r.ribbons.len() == 1),
    );
    assert!(
        !m.ribbons_before_ready,
        "highways came before the buildings"
    );
    let last = m.ribbons.last().unwrap();
    assert_eq!(last.grain, Some(Grain::Module));
    assert_eq!(last.ribbons[0].count, 1);
    assert_eq!(last.ribbons[0].kind, atlas_core::EdgeKind::Imports);
    let rows = connections();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, row(&fake_path(1)).id.0);
    // A save adds an import between two other modules: a second highway.
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.set_edges(&atlas_graph::EdgeDelta {
                files: vec![import(3, 2)],
            })
        },
        |m| m.ribbons.last().is_some_and(|r| r.ribbons.len() == 2),
    );
    // One inside a module: no highway for it.
    let c = ctl.clone();
    let sent = m.ribbons.len();
    on_watcher(
        &mut m,
        move || {
            c.set_edges(&atlas_graph::EdgeDelta {
                files: vec![import(4, 1)],
            })
        },
        |m| m.links.last().is_some_and(|l| l.files.is_some()),
    );
    std::thread::sleep(Duration::from_millis(100));
    m.frame();
    assert_eq!(
        m.ribbons.len(),
        sent,
        "an edge inside a module changed the highways"
    );
    // Files level and closer: cleared; back to Modules: shown again.
    m.repo.set_grain(None);
    m.until(LIMIT, |m| {
        m.ribbons.last().is_some_and(|r| r.ribbons.is_empty())
    });
    m.repo.set_grain(Some(Grain::Module));
    m.until(LIMIT, |m| {
        m.ribbons.last().is_some_and(|r| r.ribbons.len() == 2)
    });
    // Systems level: one district, so no highway between districts.
    m.repo.set_grain(Some(Grain::District));
    m.until(LIMIT, |m| {
        m.ribbons.last().is_some_and(|r| r.ribbons.is_empty())
    });
    // A save that removes the first import takes its highway away.
    m.repo.set_grain(Some(Grain::Module));
    m.until(LIMIT, |m| {
        m.ribbons.last().is_some_and(|r| r.ribbons.len() == 2)
    });
    let c = ctl.clone();
    let gone = row(&fake_path(0)).id;
    on_watcher(
        &mut m,
        move || {
            c.set_edges(&atlas_graph::EdgeDelta {
                files: vec![(gone, Vec::new())],
            })
        },
        |m| m.ribbons.last().is_some_and(|r| r.ribbons.len() == 1),
    );
    // The repository closes: the ribbon thread ends with the driver, so
    // every sender of the updates is gone.
    assert!(m.repo.session.shutdown(SHUTDOWN_LIMIT));
    let end = Instant::now() + LIMIT;
    loop {
        match m.repo.rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            _ => {
                assert!(
                    Instant::now() < end,
                    "the ribbon thread outlived the driver"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// #536: a selection lights its connections once they are found, with a
/// ribbon to each far file; a new connection after a save is lit too; a
/// set the page lights later wins, and ending the focus leaves it lit.
#[test]
fn a_focus_lights_the_selection_and_its_connections() {
    use crate::session::focus_links::FocusAsk;
    let (_tmp, root, cache) = dirs();
    let ctl = Arc::new(Ctl::default());
    ctl.links_on.store(true, Ordering::SeqCst);
    let mut m = open_live(
        &root,
        &cache,
        Fake::new(9, 0),
        Arc::new(Starter(ctl.clone())),
    );
    m.until(LIMIT, |m| {
        m.live.iter().any(|l| l.on) && m.phase() == Some(IndexPhase::Ready)
    });
    let id = |i| row(&fake_path(i)).id;
    // Selected before the connections are found: nothing lit yet.
    m.repo.session.set_focus(Some(FocusAsk {
        node: id(0),
        include_possible: false,
    }));
    std::thread::sleep(Duration::from_millis(50));
    m.frame();
    assert!(m.focus.is_empty(), "lit before the connections were found");
    // Found: 0 imports 1, 3 imports 0.
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.set_edges(&atlas_graph::EdgeDelta {
                files: vec![import(0, 1), import(3, 0)],
            })
        },
        |m| m.focus.last().is_some_and(Option::is_some),
    );
    let f = m.focus.last().unwrap().clone().unwrap();
    assert_eq!(f.lit.node, id(0).into());
    assert_eq!((f.lit.uses, f.lit.used_by), (1, 1));
    assert_eq!(f.ribbons.len(), 2);
    m.until(LIMIT, |m| {
        m.highlights
            .last()
            .is_some_and(|h| h.as_ref().is_some_and(|h| h.info.lit == 3))
    });
    // A save adds an import from 0 to 4: lit too.
    let c = ctl.clone();
    on_watcher(
        &mut m,
        move || {
            c.set_edges(&atlas_graph::EdgeDelta {
                files: vec![(id(0), vec![import(0, 1).1[0], import(0, 4).1[0]])],
            })
        },
        |m| {
            m.focus
                .last()
                .is_some_and(|f| f.as_ref().is_some_and(|f| f.lit.uses == 2))
        },
    );
    m.until(LIMIT, |m| {
        m.highlights
            .last()
            .is_some_and(|h| h.as_ref().is_some_and(|h| h.info.lit == 4))
    });
    // The page lights a set after the selection: it wins, the focus ends.
    m.repo.session.set_highlight(ask("Search: f", vec![id(7)]));
    m.until(LIMIT, |m| m.focus.last().is_some_and(Option::is_none));
    m.until(LIMIT, |m| {
        m.highlights
            .last()
            .is_some_and(|h| h.as_ref().is_some_and(|h| h.info.label == "Search: f"))
    });
    // A new selection lights over it; clearing it brings the set back.
    m.repo.session.set_focus(Some(FocusAsk {
        node: id(1),
        include_possible: false,
    }));
    m.until(LIMIT, |m| m.focus.last().is_some_and(Option::is_some));
    m.repo.session.set_focus(None);
    m.until(LIMIT, |m| m.focus.last().is_some_and(Option::is_none));
    m.until(LIMIT, |m| {
        m.highlights
            .last()
            .is_some_and(|h| h.as_ref().is_some_and(|h| h.info.label == "Search: f"))
    });
}

/// #454: the shell passes the zoom level's grain every frame; only a
/// change reaches the driver, one message per change of level.
#[test]
fn the_grain_is_sent_once_per_change() {
    use atlas_scene::ribbons::Grain;
    let (tx, rx) = std::sync::mpsc::channel();
    let (_out, out_rx) = std::sync::mpsc::channel();
    let session = RepoSession {
        tx: Some(tx),
        stop: Arc::new(AtomicBool::new(false)),
        cancel: Arc::new(Mutex::new(Arc::new(AtomicBool::new(false)))),
        join: None,
    };
    let mut repo = OpenRepo {
        session,
        rx: out_rx,
        held: None,
        lens: LensId::Structure,
        time_window: atlas_api::TimeWindow::default(),
        theme: atlas_api::Theme::Night,
        grain: None,
        dead: false,
        timing: None,
        update_timing: None,
    };
    // A camera move over many frames: Systems, then Modules, then closer.
    let frames = [
        None,
        Some(Grain::District),
        Some(Grain::District),
        Some(Grain::District),
        Some(Grain::Module),
        Some(Grain::Module),
        None,
        None,
    ];
    for g in frames {
        repo.set_grain(g);
    }
    let sent: Vec<Option<Grain>> = rx
        .try_iter()
        .filter_map(|m| match m {
            driver::Msg::Grain(g) => Some(g),
            _ => None,
        })
        .collect();
    assert_eq!(sent, [Some(Grain::District), Some(Grain::Module), None]);
}

/// A tiered highlight (#449, blast radius by depth) lights and counts like
/// a plain one, and the same files at other tiers are lit again.
#[test]
fn a_tiered_highlight_lights_its_files() {
    let (_tmp, _root, _cache, mut m, _ctl) = open_with_live(9);
    let lit: Vec<NodeId> = [1, 2, 5].iter().map(|&i| row(&fake_path(i)).id).collect();
    let tiered = |tiers: Vec<u8>| {
        Some(crate::session::HighlightAsk {
            label: "Blast radius: f1".into(),
            nodes: lit.clone().into(),
            tiers: Some(tiers.into()),
        })
    };
    let batches = m.batches;
    m.repo.session.set_highlight(tiered(vec![0, 1, 2]));
    m.until(LIMIT, |m| m.highlights.iter().any(Option::is_some));
    assert!(m.batches > batches, "the scene blends to the lit lens");
    let h = m.highlights.last().unwrap().clone().unwrap();
    assert_eq!((h.info.lit, h.info.not_on_map), (3, 0));
    assert_eq!(h.info.label, "Blast radius: f1");
    // The same files at other tiers draw differently: the scene blends again.
    let batches = m.batches;
    m.repo.session.set_highlight(tiered(vec![2, 1, 0]));
    m.until(LIMIT, |m| m.batches > batches);
}
