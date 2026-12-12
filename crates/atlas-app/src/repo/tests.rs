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
use atlas_scene::SceneStage;
use atlas_scene::diff::SceneDiff;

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
struct Fake {
    cfg: Mutex<FakeCfg>,
    runs: AtomicUsize,
    files: usize,
}

impl Fake {
    fn new(files: usize, sleep_ms: u64) -> Arc<Fake> {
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
struct Main {
    repo: OpenRepo,
    index: Vec<IndexState>,
    stages: Vec<SceneStage>,
    batches: usize,
    ready: Vec<OpenTiming>,
    branch_seen: bool,
    frames: u64,
    /// The longest a drain took, ms.
    max_drain_ms: f64,
    /// The longest gap between two frames, ms.
    max_gap_ms: f64,
    last_frame: Option<Instant>,
}

fn open(root: &Path, cache: &Path, pipeline: Arc<dyn Pipeline>) -> Main {
    let options = RepoOptions {
        cache_root: cache.to_path_buf(),
        pipeline,
        lens: LensId::Structure,
        theme: atlas_api::Theme::Night,
    };
    let repo = OpenRepo::open(root.to_path_buf(), options, Arc::new(|| {})).unwrap();
    Main {
        repo,
        index: Vec::new(),
        stages: Vec::new(),
        batches: 0,
        ready: Vec::new(),
        branch_seen: false,
        frames: 0,
        max_drain_ms: 0.0,
        max_gap_ms: 0.0,
        last_frame: None,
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
                RepoUpdate::Scene(b) => {
                    self.batches += 1;
                    for d in &b.diffs {
                        if let SceneDiff::Stage(s) = d {
                            self.stages.push(*s);
                        }
                    }
                }
                RepoUpdate::Ready { timing, .. } => self.ready.push(timing),
                RepoUpdate::Branch(_) => self.branch_seen = true,
                RepoUpdate::City { .. } => {}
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
    m.until(LIMIT, |m| !m.ready.is_empty());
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
    m.until(LIMIT, |m| !m.ready.is_empty());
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
    m.until(LIMIT, |m| m.ready.len() == 2);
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
        RepoUpdate::Scene(atlas_scene::DiffBatch {
            version: v,
            diffs: vec![SceneDiff::Floors {
                offset: 0,
                words: vec![0u32; FRAME_BUDGET_BYTES / 4 / 2 + 1].into(),
            }],
        })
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
        theme: atlas_api::Theme::Night,
        dead: false,
        timing: None,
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
