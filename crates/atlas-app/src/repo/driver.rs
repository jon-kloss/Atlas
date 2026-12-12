//! The `atlas-repo` thread: owns the index session, runs the pipeline on
//! its own thread, lays out the city and builds the scene, and sends the
//! main thread everything already built (SDD 18.6).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use atlas_core::{AtlasError, NodeFlags, NodeKind};
use atlas_graph::session::{BUILDING_FILE, IndexState as StoreState, Role, Session};
use atlas_graph::{Graph, Load, Store};
use atlas_index::{IndexEvent, IndexSummary, is_cancelled};
use atlas_scene::from_graph::{OwnedSceneInput, lens_values, load_symbols, scene_input};
use atlas_scene::worker::{SceneMsg, SceneWorker, WorkerConfig};
use atlas_scene::{FloorTable, SceneStage};

use super::nodes::RepoNodes;
use super::pipeline::Pipeline;
use super::place::{self, Placed};
use super::progress::Progress;
use super::{OpenMode, OpenTiming, RepoUpdate, Waker, scene_lens};

/// The longest the driver sleeps without looking at the stop flag.
const POLL: Duration = Duration::from_millis(50);

/// The log file in the repository's cache folder.
pub const LOG_FILE: &str = "index.log";

/// A message to the driver.
pub(super) enum Msg {
    Rebuild,
    Lens(atlas_api::LensId),
    Theme(atlas_api::Theme),
    Stop,
    /// An event of run `id`.
    Event(u64, IndexEvent),
    /// Run `id` returned; its store comes back with it.
    Done(u64, Box<Store>, atlas_core::Result<IndexSummary>),
}

/// The cancel flag of the run in progress, shared with the handle so that
/// dropping it stops the run even while the driver is busy.
pub(super) type RunCancel = Arc<Mutex<Arc<AtomicBool>>>;

/// What the screen shows: the last good index.
struct Shown {
    graph: Arc<Graph>,
    input: OwnedSceneInput,
}

struct Run {
    id: u64,
    /// Build the scene in stages as they land (no city on screen yet).
    staged: bool,
    placed: Option<Placed>,
    first_plots: Option<f64>,
}

pub(super) struct Driver {
    pub root: PathBuf,
    pub cache_root: PathBuf,
    pub pipeline: Arc<dyn Pipeline>,
    pub rx: Receiver<Msg>,
    pub tx: Sender<Msg>,
    pub out: Sender<RepoUpdate>,
    pub wake: Waker,
    pub stop: Arc<AtomicBool>,
    pub cancel: RunCancel,
    pub opened: Instant,
    pub lens: atlas_api::LensId,
    pub theme: atlas_api::Theme,
}

struct State {
    d: Driver,
    repo_dir: PathBuf,
    name: String,
    index: Option<Session>,
    scene: SceneWorker,
    input_version: u64,
    clock: Instant,
    progress: Progress,
    shown: Option<Shown>,
    run: Option<Run>,
    next_run: u64,
    rebuild_after: bool,
    /// The thread of the last run started.
    runner: Option<std::thread::JoinHandle<()>>,
    /// The first open has reached Ready or Error (timing line printed).
    reported: bool,
    woke: bool,
}

impl Driver {
    pub fn run(self) {
        let name = super::repo_name(&self.root);
        let mut s = State {
            repo_dir: PathBuf::new(),
            name,
            index: None,
            scene: SceneWorker::new(WorkerConfig {
                ramps: super::theme_ramps(self.theme),
                ..WorkerConfig::default()
            }),
            input_version: 0,
            clock: Instant::now(),
            progress: Progress::default(),
            shown: None,
            run: None,
            next_run: 0,
            rebuild_after: false,
            runner: None,
            reported: false,
            woke: false,
            d: self,
        };
        s.main();
    }
}

impl State {
    fn now_ms(&self) -> f64 {
        self.clock.elapsed().as_secs_f64() * 1e3
    }

    fn stopping(&self) -> bool {
        self.d.stop.load(Ordering::Relaxed)
    }

    fn emit(&mut self, update: RepoUpdate) {
        if self.d.out.send(update).is_err() {
            // The main thread is gone: stop.
            self.d.stop.store(true, Ordering::Relaxed);
        }
        self.woke = true;
    }

    fn scene(&mut self, msg: SceneMsg) {
        let now = self.clock.elapsed().as_millis() as u64;
        let mut batches = Vec::new();
        self.scene.handle_with(msg, now, &mut |b| batches.push(b));
        for b in batches {
            self.emit(RepoUpdate::Scene(b));
        }
    }

    fn flush(&mut self) {
        let now = self.now_ms();
        if let Some(state) = self.progress.take(now) {
            self.emit(RepoUpdate::Index(state));
        }
        if self.woke {
            self.woke = false;
            (self.d.wake)();
        }
    }

    fn timeout(&self) -> Duration {
        let now = self.now_ms();
        let mut t = POLL.as_secs_f64() * 1e3;
        if let Some(d) = self.progress.deadline() {
            t = t.min((d - now).max(0.0));
        }
        if let Some(d) = self.scene.next_deadline() {
            t = t.min((d as f64 - now).max(0.0));
        }
        Duration::from_secs_f64(t / 1e3)
    }

    fn main(&mut self) {
        let branch = atlas_git::open(&self.d.root)
            .ok()
            .flatten()
            .and_then(|g| g.info().ok())
            .and_then(|i| i.branch);
        self.emit(RepoUpdate::Branch(branch));
        self.start();
        self.flush();
        while !self.stopping() {
            let msg = match self.d.rx.recv_timeout(self.timeout()) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            match msg {
                Some(Msg::Stop) => break,
                Some(Msg::Rebuild) => self.rebuild(),
                Some(Msg::Lens(l)) => self.set_lens(l),
                Some(Msg::Theme(t)) => self.set_theme(t),
                Some(Msg::Event(id, e)) => self.event(id, &e),
                Some(Msg::Done(id, store, r)) => self.done(id, *store, r),
                None => {}
            }
            if self
                .scene
                .next_deadline()
                .is_some_and(|d| d <= self.clock.elapsed().as_millis() as u64)
            {
                self.scene(SceneMsg::Tick);
            }
            self.flush();
        }
        // Stop the run and wait for its thread, which ends after the batch
        // in progress: its store must be closed before the index session's
        // lock is released (when `index` drops, after `d` and the store left
        // in its channel), or a new writer finds the building file in use
        // (Windows refuses to replace an open file).
        self.cancel_run();
        if let Some(j) = self.runner.take() {
            let _ = j.join();
        }
    }

    fn cancel_run(&self) {
        self.d
            .cancel
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .store(true, Ordering::Relaxed);
    }

    /// Opens the index session: warm with a current index, else cold.
    fn start(&mut self) {
        let opened = place::cache_dir(&self.d.cache_root, &self.d.root)
            .and_then(|dir| Session::open(&dir).map(|s| (dir, s)));
        let (dir, session) = match opened {
            Ok(v) => v,
            Err(e) => return self.fail(&e, "could not open the index"),
        };
        self.repo_dir = dir;
        let warm = session.state == StoreState::Current && session.current().is_some();
        self.index = Some(session);
        if warm {
            match self.warm() {
                Ok(()) => return,
                Err(e) => {
                    self.log(&format!("warm start failed, indexing again: {e}"));
                }
            }
        }
        self.cold();
    }

    fn warm(&mut self) -> Result<(), AtlasError> {
        let store = self
            .index
            .as_ref()
            .and_then(Session::current)
            .ok_or_else(|| AtlasError::Invalid("no index".into()))?;
        let graph = Graph::load(store, Load::Structure)?;
        let placed = place::place(&graph, &self.name, &self.d.root, &self.repo_dir, true)
            .ok_or_else(|| AtlasError::Invalid("no layout".into()))?;
        self.progress.start();
        self.show(graph, placed, OpenMode::Warm, None, None);
        Ok(())
    }

    /// Starts a cold run into the building file. The current index, if
    /// any, stays readable and on screen until the run finishes.
    fn cold(&mut self) {
        let Some(session) = self.index.as_mut() else {
            return;
        };
        if session.role != Role::Writer {
            let e = AtlasError::Invalid(
                "another Atlas process is indexing this repository; open it again when that \
                 index is ready"
                    .into(),
            );
            return self.fail(&e, "could not index");
        }
        let mut store = match session.begin_rebuild() {
            Ok(s) => s,
            Err(e) => return self.fail(&e, "could not start the index"),
        };
        let id = self.next_run;
        self.next_run += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        *self
            .d
            .cancel
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = cancel.clone();
        if self.stopping() {
            return;
        }
        let tx = self.d.tx.clone();
        let pipeline = self.d.pipeline.clone();
        let root = self.d.root.clone();
        let spawned = std::thread::Builder::new()
            .name("atlas-index".into())
            .spawn(move || {
                let events = |e: IndexEvent| {
                    // Finished and Failed come with `Done` below.
                    if !matches!(e, IndexEvent::Finished(_) | IndexEvent::Failed(_)) {
                        let _ = tx.send(Msg::Event(id, e));
                    }
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    pipeline.index(&root, &mut store, &events, &cancel)
                }))
                .unwrap_or_else(|_| {
                    Err(AtlasError::Invalid(
                        "the index pipeline stopped unexpectedly".into(),
                    ))
                });
                let _ = tx.send(Msg::Done(id, Box::new(store), result));
            });
        let spawned = spawned.map(|j| {
            // The previous run has sent its `Done`; its thread is ending.
            if let Some(old) = self.runner.replace(j) {
                let _ = old.join();
            }
        });
        if let Err(e) = spawned {
            if let Some(s) = self.index.as_mut() {
                s.abandon_rebuild();
            }
            let e = AtlasError::Invalid(format!("could not start the index thread: {e}"));
            return self.fail(&e, "could not start the index");
        }
        self.progress.start();
        self.run = Some(Run {
            id,
            staged: self.shown.is_none() && self.scene.stage().is_none(),
            placed: None,
            first_plots: None,
        });
    }

    fn rebuild(&mut self) {
        if self.index.is_none() {
            // The first open failed before the index session existed.
            return self.start();
        }
        if self.run.is_some() {
            // The running pass is cancelled; a new one starts when it
            // returns its store.
            self.rebuild_after = true;
            self.cancel_run();
        } else {
            self.cold();
        }
    }

    fn set_lens(&mut self, lens: atlas_api::LensId) {
        if lens == self.d.lens {
            return;
        }
        self.d.lens = lens;
        if let Some(s) = &self.shown {
            let values = lens_values(&s.graph, &s.input, scene_lens(lens));
            self.scene(SceneMsg::Lens(values));
        }
    }

    /// Lens colours in the theme's ramp: the shown lens is sent again so
    /// the map is recoloured (unit colours are the same in both themes).
    fn set_theme(&mut self, theme: atlas_api::Theme) {
        if theme == self.d.theme {
            return;
        }
        self.d.theme = theme;
        self.scene.set_ramps(super::theme_ramps(theme));
        if let Some(s) = &self.shown {
            let values = lens_values(&s.graph, &s.input, scene_lens(self.d.lens));
            self.scene(SceneMsg::Lens(values));
        }
    }

    /// The graph of the building file, read beside the running writer.
    fn building_graph(&self) -> Result<Graph, AtlasError> {
        let store = Store::open_read_only(&self.repo_dir.join(BUILDING_FILE))?;
        Graph::load(&store, Load::Structure)
    }

    fn event(&mut self, id: u64, e: &IndexEvent) {
        let Some(run) = self.run.as_ref().filter(|r| r.id == id) else {
            return;
        };
        let staged = run.staged && run.placed.is_none();
        self.progress.event(e);
        let survey = match e {
            IndexEvent::FilesReady { .. } if staged => false,
            IndexEvent::OrderReady { .. } if staged => true,
            _ => return,
        };
        // Stage 1 shows the city only when a lock places it; otherwise the
        // first survey waits for first-commit times (decision 0028).
        let graph = match self.building_graph() {
            Ok(g) => g,
            Err(e) => {
                self.log(&format!("could not read the index while it is built: {e}"));
                return;
            }
        };
        let Some(placed) = place::place(&graph, &self.name, &self.d.root, &self.repo_dir, survey)
        else {
            return;
        };
        let input = scene_input(&graph, &placed.layout);
        let extent = input.source.city.extent;
        let files = input.source.files.len();
        self.input_version += 1;
        self.scene(SceneMsg::Build {
            input_version: self.input_version,
            source: input.source.clone(),
            lens: None,
            upto: SceneStage::Buildings,
        });
        let world = nav_world(&input.source.city, &placed);
        self.emit(RepoUpdate::City {
            extent,
            files,
            world,
        });
        let t = self.d.opened.elapsed().as_secs_f64() * 1e3;
        if let Some(run) = self.run.as_mut() {
            run.first_plots = Some(t);
            run.placed = Some(placed);
        }
    }

    fn done(&mut self, id: u64, store: Store, result: atlas_core::Result<IndexSummary>) {
        if self.run.as_ref().is_none_or(|r| r.id != id) {
            return;
        }
        let Some(run) = self.run.take() else {
            return;
        };
        let Some(session) = self.index.as_mut() else {
            return;
        };
        let wanted_again = self.rebuild_after;
        match result {
            Ok(summary) => match session.finish_rebuild(store) {
                Err(e) => self.fail(&e, "could not store the index"),
                Ok(()) => {
                    if let Err(e) = self.finish(run, &summary) {
                        self.fail(&e, "could not show the index");
                    }
                }
            },
            Err(e) => {
                drop(store);
                session.abandon_rebuild();
                // A cancel for a rebuild, or for shutdown, is not an error.
                if !(is_cancelled(&e) && (wanted_again || self.stopping())) {
                    self.fail(&e, "indexing stopped");
                }
            }
        }
        // A rebuild asked for during the run starts now, whatever the run did.
        if self.rebuild_after && !self.stopping() {
            self.rebuild_after = false;
            self.cold();
        }
    }

    fn finish(&mut self, run: Run, summary: &IndexSummary) -> Result<(), AtlasError> {
        let store = self
            .index
            .as_ref()
            .and_then(Session::current)
            .ok_or_else(|| AtlasError::Invalid("the new index did not open".into()))?;
        let graph = Graph::load(store, Load::Structure)?;
        let placed = match run.placed {
            Some(p) => p,
            None => place::place(&graph, &self.name, &self.d.root, &self.repo_dir, true)
                .ok_or_else(|| AtlasError::Invalid("no layout".into()))?,
        };
        self.show(
            graph,
            placed,
            OpenMode::Cold,
            run.first_plots,
            Some(summary),
        );
        Ok(())
    }

    /// Shows a ready index: the measured scene, floors, nodes for the
    /// interface, `Ready`, and the timing line.
    fn show(
        &mut self,
        mut graph: Graph,
        placed: Placed,
        mode: OpenMode,
        first_plots: Option<f64>,
        summary: Option<&IndexSummary>,
    ) {
        for p in &placed.problems {
            self.log(p);
        }
        if placed.from.needs_save()
            && let Err(e) = place::save(&self.repo_dir, &placed.layout)
        {
            self.log(&format!("could not save the layout lock: {e}"));
        }
        let input = scene_input(&graph, &placed.layout);
        let lens = lens_values(&graph, &input, scene_lens(self.d.lens));
        self.input_version += 1;
        match self.scene.stage() {
            None => self.scene(SceneMsg::Build {
                input_version: self.input_version,
                source: input.source.clone(),
                lens: Some(lens),
                upto: SceneStage::Measured,
            }),
            Some(stage) => {
                self.scene(SceneMsg::Update {
                    input_version: self.input_version,
                    source: input.source.clone(),
                    changed: Vec::new(),
                    report: None,
                    lens: Some(lens.clone()),
                });
                if stage < SceneStage::Measured {
                    self.scene(SceneMsg::Measure(Some(lens)));
                }
            }
        }
        let files = input.source.files.len();
        self.emit(RepoUpdate::City {
            extent: input.source.city.extent,
            files,
            world: nav_world(&input.source.city, &placed),
        });
        let first_plots =
            first_plots.unwrap_or_else(|| self.d.opened.elapsed().as_secs_f64() * 1e3);
        let floors_start = Instant::now();
        let rss_before = super::resident_mb();
        self.floors(&mut graph, &input);
        let floors_ms = floors_start.elapsed().as_secs_f64() * 1e3;
        let floors_mb = rss_before
            .zip(super::resident_mb())
            .map(|(a, b)| (b - a).max(0.0));
        let parse_problems = input
            .graph_ix
            .iter()
            .filter(|&&ix| graph.flags(ix).contains(NodeFlags::PARSE_ERRORS))
            .count() as u64;
        let graph = Arc::new(graph);
        let nodes = Arc::new(RepoNodes::new(self.d.root.clone(), graph.clone()));
        self.shown = Some(Shown { graph, input });
        self.progress.ready(files as u64, parse_problems);
        let timing = OpenTiming {
            mode,
            files: files as u64,
            first_plots_ms: first_plots,
            ready_ms: self.d.opened.elapsed().as_secs_f64() * 1e3,
            files_parsed: summary.map_or(0, |s| s.files_parsed),
            floors_ms,
            floors_mb,
        };
        if !self.reported {
            self.reported = true;
            eprintln!("{}", timing.line());
        }
        self.emit(RepoUpdate::Ready { nodes, timing });
    }

    /// Loads the symbols of every file, one group per top-level node (a
    /// unit, a module or a file outside both), and sends the floor table.
    fn floors(&mut self, graph: &mut Graph, input: &OwnedSceneInput) {
        let Some(store) = self.index.as_ref().and_then(Session::current) else {
            return;
        };
        let units: Vec<_> = graph
            .nodes()
            .filter(|&ix| graph.parent(ix).is_none() && graph.kind(ix) != NodeKind::Symbol)
            .map(|ix| graph.id(ix))
            .collect();
        let mut table = FloorTable::new();
        let mut problem = None;
        for unit in units {
            if let Err(e) = load_symbols(graph, store, input, unit, &mut table) {
                problem = Some(e);
                break;
            }
        }
        if let Some(e) = problem {
            self.log(&format!("floors incomplete: {e}"));
        }
        let strips: Vec<(u32, u32)> = (0..input.source.files.len() as u32)
            .filter_map(|b| Some((b, table.strip_of(b))).filter(|&(_, s)| s != 0))
            .collect();
        if strips.is_empty() {
            return;
        }
        self.scene(SceneMsg::Floors {
            offset: 0,
            words: table.words().into(),
            strips,
        });
    }

    /// Indexing stopped: `Error` with the message and the log path. The
    /// scene on screen stays (SDD 17.3 "Index error").
    fn fail(&mut self, e: &AtlasError, what: &str) {
        let message = format!("{what}: {e}");
        let log = self.log(&message);
        self.progress.error(message, log);
        if !self.reported {
            self.reported = true;
            eprintln!(
                "atlas open: error after {:.0} ms",
                self.d.opened.elapsed().as_secs_f64() * 1e3
            );
        }
    }

    /// Appends a line to the log in the cache folder. Returns its path for
    /// the interface, if it could be written.
    fn log(&self, line: &str) -> Option<String> {
        use std::io::Write;
        let dir = if self.repo_dir.as_os_str().is_empty() {
            self.d.cache_root.clone()
        } else {
            self.repo_dir.clone()
        };
        let path = dir.join(LOG_FILE);
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let written = std::fs::create_dir_all(&dir).and_then(|()| {
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)?;
            writeln!(f, "{secs} {line}")
        });
        written.ok().map(|()| display(&path))
    }
}

fn display(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// The laid-out city for navigation (#129): built here, on the repository
/// thread, since it sorts every node.
fn nav_world(city: &Arc<atlas_layout::City>, placed: &Placed) -> Arc<crate::nav::world::NavWorld> {
    let annexes = placed
        .layout
        .annexes
        .iter()
        .map(|a| (a.annex, a.container))
        .collect();
    Arc::new(crate::nav::world::NavWorld::new(
        city.clone(),
        annexes,
        placed.names.clone(),
    ))
}
