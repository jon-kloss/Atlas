//! The `atlas-repo` thread: owns the index session, runs the pipeline on
//! its own thread, lays out the city and builds the scene, and sends the
//! main thread everything already built (SDD 18.6).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use atlas_core::{AtlasError, NodeFlags, NodeKind};
use atlas_graph::session::{BUILDING_FILE, IndexState as StoreState, Role, Session};
use atlas_graph::{Graph, Load, Store};
use atlas_index::measure::MeasureSummary;
use atlas_index::{GraphChange, IndexEvent, IndexSummary, LinkChange, StopTimes, is_cancelled};
use atlas_layout::model::{ContainerIn, Layout};
use atlas_layout::{BatchReport, LiveLayout};
use atlas_scene::from_graph::{
    LensExtras, OwnedSceneInput, lens_values_with, load_symbols, scene_input,
};
use atlas_scene::lens::LensHistory;
use atlas_scene::worker::{SceneMsg, SceneWorker, WorkerConfig};
use atlas_scene::{FloorTable, SceneStage};

use super::labels::RepoLabels;
use super::live::{self, LiveIndex, LiveStarter, UpdateTiming};
use super::nodes::{LinkGraph, RepoNodes};
use super::pipeline::Pipeline;
use super::place::{self, Placed};
use super::progress::Progress;
use super::ribbons::{self, RibbonMsg};
use super::windows::{GitCell, GitData};
use super::{
    HistoryUpdate, LinksUpdate, LiveChange, LiveStatus, OpenMode, OpenTiming, RepoUpdate, Waker,
    scene_lens,
};

/// The longest the driver sleeps without looking at the stop flag.
const POLL: Duration = Duration::from_millis(50);

/// The log file in the repository's cache folder.
pub const LOG_FILE: &str = "index.log";

/// Link updates must have been quiet this long before the measures are
/// computed again (#422, open point A of the M2 interface plan).
pub const MEASURE_QUIET: Duration = Duration::from_secs(2);

/// Measure runs tried in a row before the measures stay stale until the
/// next change of the connections.
const MEASURE_TRIES: u32 = 3;

/// Progress of the history run is published at most every this many ms
/// (#443).
const HISTORY_GAP_MS: f64 = 100.0;

/// A close that takes at least this long writes where its time went to
/// the log (#270).
pub const SLOW_CLOSE: Duration = Duration::from_millis(100);

/// A message to the driver.
pub(super) enum Msg {
    Rebuild,
    Lens(atlas_api::LensId),
    /// The time window of the Git lenses (#558).
    Window(atlas_api::TimeWindow),
    /// The Git values read as request number `seq` (#558).
    Git(u64, atlas_core::Result<GitData>),
    /// The values of the Custom lens (#561).
    CustomLens(Arc<atlas_scene::CustomValues>),
    Theme(atlas_api::Theme),
    /// Light a set of nodes, or nothing (#348).
    Highlight(Option<crate::session::HighlightAsk>),
    Stop,
    /// An event of run `id`.
    Event(u64, IndexEvent),
    /// Run `id` returned; its store comes back with it.
    Done(u64, Box<Store>, atlas_core::Result<IndexSummary>),
    /// An event of the live index started as number `epoch` (#141).
    Live(u64, IndexEvent),
    /// The live index `epoch` opened, or could not.
    LiveOpened(u64, atlas_core::Result<Box<dyn LiveIndex>>),
    /// Connections of the live index `epoch` changed (#422).
    Links(u64, LinkChange),
    /// A measure run of the live index `epoch` ended (#422).
    Measured(u64, atlas_core::Result<Option<MeasureSummary>>),
    /// The highway grain of the zoom level shown (#454).
    Grain(Option<atlas_scene::ribbons::Grain>),
    /// Focus on the selection, or on nothing (#536).
    Focus(Option<crate::session::focus_links::FocusAsk>),
    /// A symbol's own focus, read from the index for ask number `seq` over
    /// `input`, and how long it took (ms).
    FocusSymbol {
        seq: u64,
        built: Option<crate::session::focus_links::FocusBuilt>,
        input: Arc<OwnedSceneInput>,
        ms: f64,
    },
    /// How the live index `epoch` reads the git history (#443).
    History(u64, atlas_index::HistoryEvent),
}

/// The cancel flag of the run in progress, shared with the handle so that
/// dropping it stops the run even while the driver is busy.
pub(super) type RunCancel = Arc<Mutex<Arc<AtomicBool>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueSource {
    Connections,
    History,
}

/// What the screen shows: the last good index.
struct Shown {
    graph: Arc<Graph>,
    input: Arc<OwnedSceneInput>,
    layout: Layout,
    /// The container tree `layout` places.
    tree: ContainerIn,
    /// The layout under the rules for change, made at the first live
    /// change that needs it.
    live: Option<LiveLayout>,
    /// District and region names, for navigation (#129).
    names: Vec<(atlas_core::NodeId, String)>,
    /// `live` was built ahead of a change for this layout once already:
    /// a failed build is not tried again on every pass.
    live_tried: bool,
}

/// The live index (#141).
enum LiveMode {
    /// Not started: no index shown yet, or a rebuild runs.
    Idle,
    /// Opening on its helper thread.
    Starting,
    On(Box<dyn LiveIndex>),
    /// Could not start; the reason was published.
    Off,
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
    pub live: Arc<dyn LiveStarter>,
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
    live: LiveMode,
    /// Numbers live indexes; events of an older one are dropped.
    live_epoch: u64,
    live_opener: Option<std::thread::JoinHandle<()>>,
    /// Changes not shown yet, merged.
    pending: Option<GraphChange>,
    /// Updates started and not ended.
    outstanding: u32,
    /// When the first batch not shown yet was delivered.
    delivered: Option<Instant>,
    /// When the index last finished an update.
    indexed: Option<Instant>,
    /// Paths the batches not shown yet named.
    batch_files: u64,
    /// The changes not shown yet include the live index's catch-up with
    /// the disk while it opened (#273): timed as a catch-up, not a save.
    catch_up: bool,
    /// Work left for a quiet moment after live runs.
    /// Floors to send once quiet: `Some(true)` loads them again, `Some(false)`
    /// sends the last table again (an update resets the strips).
    floors_due: Option<bool>,
    /// The last floor message sent, for runs that changed no symbol.
    last_floors: Option<SceneMsg>,
    lock_due: bool,
    /// Times the rules for change could not follow a change and the city
    /// was placed again from the lock (never silent: logged and published).
    replaced: u32,
    /// The connections as last published (#422).
    links: LinksUpdate,
    /// When to measure again, once link updates are quiet.
    measure_due: Option<Instant>,
    /// A measure run of the live index is under way.
    measuring: bool,
    /// Measure runs that failed in a row.
    measure_failures: u32,
    /// The highlight set asked for and last published (#348).
    highlight: super::highlight::HighlightState,
    /// The focus, and which of it and the page's set is lit (#536).
    focus: super::focus::FocusState,
    /// The ribbon thread (#454), started with the first index shown;
    /// `None` before, or when it could not start.
    ribbons: Option<Sender<RibbonMsg>>,
    /// The highway grain asked for, passed on when the thread starts.
    grain: Option<atlas_scene::ribbons::Grain>,
    /// The git history as last published (#443), and when (ms), so counts
    /// that move fast are published a few times a second.
    history: HistoryUpdate,
    history_ms: f64,
    /// A newer state than the published one waits for its gap to pass.
    history_held: bool,
    /// Feeds the search service (#424).
    search: super::search::SearchFeed,
    /// The time window of the Git lenses (#558).
    window: atlas_api::TimeWindow,
    /// The Git values last read, also shared with the interface's queries.
    git: Option<Arc<GitData>>,
    git_cell: GitCell,
    link_graph: LinkGraph,
    /// Numbers Git reads; an older answer is dropped.
    git_seq: u64,
    /// The Custom lens's values, from the user's file (#561).
    custom: Option<Arc<atlas_scene::CustomValues>>,
    /// The Custom lens's note, counted once when the file is loaded (the
    /// count walks every path, too much for each live update).
    custom_note: Option<String>,
}

impl Driver {
    pub fn run(self) {
        let name = super::repo_name(&self.root);
        let mut s = State {
            custom: None,
            custom_note: None,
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
            live: LiveMode::Idle,
            live_epoch: 0,
            live_opener: None,
            pending: None,
            outstanding: 0,
            delivered: None,
            indexed: None,
            batch_files: 0,
            catch_up: false,
            floors_due: None,
            last_floors: None,
            lock_due: false,
            replaced: 0,
            links: LinksUpdate {
                phase: atlas_api::LinksPhase::Off,
                measures_current: false,
                files: None,
                edges: 0,
            },
            measure_due: None,
            measuring: false,
            measure_failures: 0,
            highlight: super::highlight::HighlightState::default(),
            focus: super::focus::FocusState::default(),
            ribbons: None,
            grain: None,
            history: HistoryUpdate::off(),
            history_ms: f64::NEG_INFINITY,
            history_held: false,
            // Search (#424): not ready until an index is shown.
            search: super::search::shared().attach(),
            window: atlas_api::TimeWindow::default(),
            git: None,
            git_cell: GitCell::default(),
            link_graph: LinkGraph::default(),
            git_seq: 0,
            d: self,
        };
        // Dropping `s` closes the search feed, also on a panic.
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
        self.scene_with_labels(msg, None);
    }

    fn scene_with_labels(&mut self, msg: SceneMsg, mut labels: Option<Box<RepoLabels>>) {
        let now = self.clock.elapsed().as_millis() as u64;
        let mut batches = Vec::new();
        self.scene.handle_with(msg, now, &mut |b| batches.push(b));
        for b in batches {
            self.emit(RepoUpdate::Scene(b, labels.take()));
        }
    }

    /// Resolves the highlight request again when it or the scene's input
    /// changed, hands the files to the scene, and publishes what is lit
    /// when the scene's mask changed (#348). Before an index is shown the
    /// request waits.
    fn refresh_highlight(&mut self) {
        let Some(s) = &self.shown else {
            return;
        };
        let key = (self.highlight.asked, self.input_version);
        if self.highlight.resolved_for != Some(key) {
            self.highlight.resolved_for = Some(key);
            let set = self.highlight.ask.as_ref().map(|a| {
                if let Some(tiers) = &a.tiers {
                    let (files, missed) =
                        super::highlight::resolve_tiered(&s.graph, &a.nodes, tiers);
                    self.highlight.not_on_map = missed;
                    atlas_scene::HighlightSet::tiered(files)
                } else {
                    let (files, missed) = super::highlight::resolve(&s.graph, &a.nodes);
                    self.highlight.not_on_map = missed;
                    atlas_scene::HighlightSet::nodes(files)
                }
            });
            // Ids of the set shown that left the graph light nothing
            // already (the worker's mask follows node ids): only a set
            // that differs in the files still there is sent, so a deleted
            // lit file does not cost a fresh lens set and blend.
            let still_file = |id: atlas_core::NodeId| {
                s.graph
                    .ix(id)
                    .is_some_and(|n| s.graph.kind(n) == NodeKind::File)
            };
            let shown_now = match self.scene.highlight() {
                Some(atlas_scene::HighlightSet::Nodes(ids)) => {
                    Some(atlas_scene::HighlightSet::Nodes(
                        ids.iter().copied().filter(|&id| still_file(id)).collect(),
                    ))
                }
                Some(atlas_scene::HighlightSet::Tiered(ids)) => {
                    Some(atlas_scene::HighlightSet::Tiered(
                        ids.iter()
                            .copied()
                            .filter(|&(id, _)| still_file(id))
                            .collect(),
                    ))
                }
                Some(atlas_scene::HighlightSet::Files(_)) | None => None,
            };
            let same_files = match (&set, &shown_now) {
                (Some(new), Some(old)) => new == old,
                (None, _) => self.scene.highlight().is_none(),
                _ => false,
            };
            if !same_files {
                self.scene(SceneMsg::Highlight(set));
            }
        }
        let lit = self.scene.lit().cloned();
        let asked = self.highlight.asked;
        // The layout (marks, counts per district) and the ids that light
        // nothing can change while the mask does not.
        let basis = (self.input_version, self.highlight.not_on_map);
        let same = self.highlight.published.as_ref().is_some_and(|(a, b, l)| {
            *a == asked
                && *b == basis
                && match (l, &lit) {
                    (None, None) => true,
                    (Some(x), Some(y)) => Arc::ptr_eq(x, y) || x == y,
                    _ => false,
                }
        });
        if same {
            return;
        }
        self.highlight.published = Some((asked, basis, lit.clone()));
        let shown = match (&self.highlight.ask, &lit, self.scene.source()) {
            (Some(ask), Some(lit), Some(src)) => {
                self.highlight.generation = self.highlight.generation.wrapping_add(1);
                Some(super::highlight::shown(
                    ask,
                    self.highlight.not_on_map,
                    &src.city,
                    lit,
                    self.highlight.generation,
                ))
            }
            _ => None,
        };
        self.emit(RepoUpdate::Highlight(shown));
    }

    /// Builds the focus again when the selection, the connections or the
    /// city changed (#536), lights it or the page's set, whichever is
    /// newer, and tells the main thread what the focus draws.
    fn refresh_focus(&mut self) {
        let ready = matches!(
            self.links.phase,
            atlas_api::LinksPhase::Ready | atlas_api::LinksPhase::Updating
        );
        let snapshot = match &self.live {
            LiveMode::On(li) if self.focus.node().is_some() => Some(li.snapshot()),
            _ => None,
        };
        let shown = self.shown.as_ref().map(|s| {
            let edges = self.focus.edges_for(snapshot, &s.graph);
            (edges, s.graph.clone(), s.input.clone())
        });
        let r = self
            .focus
            .refresh(shown.as_ref().map(|(e, g, i)| (e, g, i)), ready);
        if let (Some((seq, ask)), Some((_, graph, input))) = (r.symbol, shown) {
            self.focus_symbol(seq, ask, graph, input);
        }
        let want = self.focus.highlight();
        if want != self.highlight.ask {
            self.highlight.ask = want;
            self.highlight.asked += 1;
        }
        if let Some(update) = self.focus.take_update() {
            self.emit(RepoUpdate::Focus(update));
        }
    }

    /// Reads a symbol's own connections from the index on a worker (open
    /// point F): the file's focus is lit meanwhile.
    fn focus_symbol(
        &mut self,
        seq: u64,
        ask: crate::session::focus_links::FocusAsk,
        graph: Arc<Graph>,
        input: Arc<OwnedSceneInput>,
    ) {
        let path = atlas_graph::location::index_path(&self.repo_dir);
        let tx = self.d.tx.clone();
        let spawned = std::thread::Builder::new()
            .name("atlas-focus".into())
            .spawn(move || {
                let t = Instant::now();
                let built = Store::open_read_only(&path)
                    .and_then(|store| {
                        crate::session::focus_links::build_symbol(&graph, &input, &store, ask)
                    })
                    .unwrap_or_else(|e| {
                        eprintln!("atlas-app: could not read a symbol's connections: {e}");
                        None
                    });
                let ms = t.elapsed().as_secs_f64() * 1e3;
                let _ = tx.send(Msg::FocusSymbol {
                    seq,
                    built,
                    input,
                    ms,
                });
            });
        if let Err(e) = spawned {
            self.log(&format!("could not start the focus thread: {e}"));
        }
    }

    fn flush(&mut self) {
        let now = self.now_ms();
        if let Some(state) = self.progress.take(now) {
            self.emit(RepoUpdate::Index(state));
        }
        if self.history_held && now - self.history_ms >= HISTORY_GAP_MS {
            self.publish_history();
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
        if self.history_held {
            t = t.min((self.history_ms + HISTORY_GAP_MS - now).max(0.0));
        }
        let mut wait = Duration::from_secs_f64(t / 1e3);
        // A measure that waits for the background pass or for a run in
        // progress is looked at again when their messages come.
        if let Some(due) = self.measure_due
            && !self.measuring
            && !self.links_busy()
        {
            wait = wait.min(due.saturating_duration_since(Instant::now()));
        }
        wait
    }

    fn main(&mut self) {
        let info = atlas_git::open(&self.d.root)
            .ok()
            .flatten()
            .and_then(|g| g.info().ok());
        let git = match &info {
            None => atlas_api::GitState::None,
            Some(i) if i.shallow => atlas_api::GitState::Shallow,
            Some(_) => atlas_api::GitState::Full,
        };
        let detached = info.as_ref().and_then(detached_at);
        let branch = info.and_then(|i| i.branch);
        self.emit(RepoUpdate::Branch(branch));
        self.emit(RepoUpdate::Detached(detached));
        self.emit(RepoUpdate::Git(git));
        // A repository opened before this one: its connections are gone.
        self.publish_links(atlas_api::LinksPhase::Off, None);
        self.start();
        self.flush();
        'run: while !self.stopping() {
            match self.d.rx.recv_timeout(self.timeout()) {
                Ok(m) => {
                    if self.handle(m) {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            // Everything already waiting, each published as it is taken
            // (so `Updating` shows before its run), then one live run for
            // the changes merged meanwhile (#141).
            loop {
                self.flush();
                match self.d.rx.try_recv() {
                    Ok(m) => {
                        if self.handle(m) {
                            break 'run;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => break 'run,
                }
            }
            self.live_run();
            self.maybe_measure();
            self.refresh_focus();
            self.refresh_highlight();
            if let Some(line) = self.focus.take_timing() {
                eprintln!("{line}");
            }
            if self
                .scene
                .next_deadline()
                .is_some_and(|d| d <= self.clock.elapsed().as_millis() as u64)
            {
                self.scene(SceneMsg::Tick);
            }
            self.flush();
            self.settle();
            self.flush();
        }
        // A live index still opening is not waited for (its catch-up can be
        // long): its thread shuts it down when its message finds the
        // channel gone. One already opened and not yet taken is shut here.
        let starting = matches!(self.live, LiveMode::Starting);
        let t_close = Instant::now();
        let t = Instant::now();
        let mut live = self.stop_live();
        while let Ok(m) = self.d.rx.try_recv() {
            if let Msg::LiveOpened(_, Ok(li)) = m {
                let s = li.shutdown();
                live.get_or_insert(s);
            }
        }
        let live_ms = ms(t);
        let t = Instant::now();
        if let Some(j) = self.live_opener.take()
            && !starting
        {
            let _ = j.join();
        }
        let opener_ms = ms(t);
        let t = Instant::now();
        if self.lock_due {
            self.save_lock();
        }
        let lock_ms = ms(t);
        // Stop the run and wait for its thread, which ends after the batch
        // in progress: its store must be closed before the index session's
        // lock is released (when `index` drops, after `d` and the store left
        // in its channel), or a new writer finds the building file in use
        // (Windows refuses to replace an open file).
        let t = Instant::now();
        self.cancel_run();
        if let Some(j) = self.runner.take() {
            let _ = j.join();
        }
        let run_ms = ms(t);
        // Where a slow close went (#270); a quick one is not logged.
        if t_close.elapsed() < SLOW_CLOSE {
            return;
        }
        let live = live.map_or_else(
            || "none".to_owned(),
            |s| {
                format!(
                    "{live_ms:.1} (watcher {:.1}, history {:.1}, close {:.1})",
                    s.watcher.as_secs_f64() * 1e3,
                    s.history.as_secs_f64() * 1e3,
                    s.close.as_secs_f64() * 1e3,
                )
            },
        );
        self.log(&format!(
            "closed: live_ms={live} opener_ms={opener_ms:.1} lock_ms={lock_ms:.1} run_ms={run_ms:.1}"
        ));
    }

    /// Handles one message; true to stop.
    fn handle(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::Stop => return true,
            Msg::Rebuild => self.rebuild(),
            Msg::Lens(l) => self.set_lens(l),
            Msg::Window(w) => self.set_window(w),
            Msg::Git(seq, r) => self.git_read(seq, r),
            Msg::CustomLens(v) => self.set_custom_lens(v),
            Msg::Theme(t) => self.set_theme(t),
            Msg::Highlight(ask) => {
                // The focus may stay lit over it (#536).
                self.focus.page(ask);
                self.highlight.ask = self.focus.highlight();
                self.highlight.asked += 1;
            }
            Msg::Focus(ask) => self.focus.ask(ask),
            Msg::FocusSymbol {
                seq,
                built,
                input,
                ms,
            } => {
                if built.is_some() {
                    eprintln!("atlas focus: symbol connections read in {ms:.1} ms");
                }
                self.focus.symbol_built(seq, built, &input);
            }
            Msg::Event(id, e) => self.event(id, &e),
            Msg::Done(id, store, r) => self.done(id, *store, r),
            Msg::Live(epoch, e) => self.live_event(epoch, e),
            Msg::LiveOpened(epoch, r) => self.live_opened(epoch, r),
            Msg::Links(epoch, change) => self.links_changed(epoch, &change),
            Msg::Measured(epoch, r) => self.measured(epoch, r),
            Msg::Grain(g) => {
                self.grain = g;
                self.send_ribbons(RibbonMsg::Grain(g));
            }
            Msg::History(epoch, e) => self.history_event(epoch, &e),
        }
        false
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
        // The load reads the stored file-grain edges with the nodes.
        let graph = Graph::load(store, Load::Structure)?;
        // Links were written, or measured (a store of no connections).
        let linked = atlas_index::measure::links_version(store)? > 0
            || store
                .meta(atlas_index::measure::MEASURED_FOR)?
                .is_some_and(|v| !v.is_empty());
        let measured = linked && atlas_index::measure::is_current(store)?;
        let placed = place::place(&graph, &self.name, &self.d.root, &self.repo_dir, true)
            .ok_or_else(|| AtlasError::Invalid("no layout".into()))?;
        self.progress.start();
        (self.links.phase, self.links.measures_current) = if !self.d.live.links() {
            // Nothing keeps them current: shown as off.
            (atlas_api::LinksPhase::Off, false)
        } else if linked {
            (atlas_api::LinksPhase::Ready, measured)
        } else {
            // An index from before links were on: the live index finds them.
            (atlas_api::LinksPhase::Resolving, false)
        };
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
        match self.live {
            // The live index holds the writer lock: it is stopped first and
            // started again when the run is shown.
            LiveMode::On(_) => {
                self.stop_live();
                self.retake();
                return self.cold();
            }
            // Rebuilt once it has opened (or failed to).
            LiveMode::Starting => {
                self.rebuild_after = true;
                return;
            }
            LiveMode::Idle | LiveMode::Off => {}
        }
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
            let values = self.lens_values(&s.graph, &s.input, scene_lens(lens));
            self.scene(SceneMsg::Lens(values));
        }
    }

    /// The Custom lens's values arrived: show them when the lens is on, and
    /// describe the lens again (its legend range and its note).
    fn set_custom_lens(&mut self, values: Arc<atlas_scene::CustomValues>) {
        self.custom_note = self
            .shown
            .as_ref()
            .and_then(|s| super::lenses::custom_loaded_note(&s.graph, &s.input, &values));
        self.custom = Some(values);
        let Some(s) = &self.shown else {
            return;
        };
        self.link_graph
            .publish_blocks(&s.graph, &s.input, self.custom.as_ref());
        let infos = super::lenses::lens_infos_with(
            &s.graph,
            &s.input,
            &s.names,
            self.custom.as_deref(),
            self.custom_note.as_deref(),
            self.git.as_deref(),
        );
        if self.d.lens == atlas_api::LensId::Custom {
            let values = self.lens_values(&s.graph, &s.input, scene_lens(self.d.lens));
            self.scene(SceneMsg::Lens(values));
        }
        self.emit(RepoUpdate::Lenses(infos));
        // Notify only after publishing the new block source and catalogue.
        // Replacing a CSV need not switch lenses or change the legend.
        self.emit(RepoUpdate::CustomValues);
    }

    /// The values of `lens` over `input`, with the Custom lens's file and
    /// the Git values (#558).
    fn lens_values(
        &self,
        graph: &Graph,
        input: &OwnedSceneInput,
        lens: atlas_scene::LensId,
    ) -> atlas_scene::LensInput {
        lens_values_with(
            graph,
            input,
            lens,
            LensExtras {
                git: git_values(&self.git),
                custom: self.custom.as_deref(),
            },
        )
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
            let values = self.lens_values(&s.graph, &s.input, scene_lens(self.d.lens));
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
        let labels = RepoLabels::new(&graph, &input, &placed.names);
        self.scene_with_labels(
            SceneMsg::Build {
                input_version: self.input_version,
                source: input.source.clone(),
                lens: None,
                upto: SceneStage::Buildings,
            },
            Some(labels),
        );
        let world = nav_world(&input.source.city, &placed.layout, &placed.names);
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
        // A new index holds no connections: the live index finds them once
        // the city is shown (#422).
        self.links.phase = if self.d.live.links() {
            atlas_api::LinksPhase::Resolving
        } else {
            atlas_api::LinksPhase::Off
        };
        self.links.measures_current = false;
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
        let lens = self.lens_values(&graph, &input, scene_lens(self.d.lens));
        self.input_version += 1;
        let labels = RepoLabels::new(&graph, &input, &placed.names);
        let stage = self.scene.stage();
        let msg = match stage {
            None => SceneMsg::Build {
                input_version: self.input_version,
                source: input.source.clone(),
                lens: Some(lens.clone()),
                upto: SceneStage::Measured,
            },
            Some(_) => SceneMsg::Update {
                input_version: self.input_version,
                source: input.source.clone(),
                changed: Vec::new(),
                report: None,
                lens: Some(lens.clone()),
            },
        };
        self.scene_with_labels(msg, Some(labels));
        if stage.is_some_and(|s| s < SceneStage::Measured) {
            self.scene(SceneMsg::Measure(Some(lens)));
        }
        let files = input.source.files.len();
        self.emit(RepoUpdate::City {
            extent: input.source.city.extent,
            files,
            world: nav_world(&input.source.city, &placed.layout, &placed.names),
        });
        self.emit(RepoUpdate::Lenses(super::lenses::lens_infos_with(
            &graph,
            &input,
            &placed.names,
            self.custom.as_deref(),
            self.custom_note.as_deref(),
            self.git.as_deref(),
        )));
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
        self.links.edges = graph.out.target.len() as u64;
        let graph = Arc::new(graph);
        let input = Arc::new(input);
        self.link_graph = LinkGraph::default();
        self.link_graph
            .publish_blocks(&graph, &input, self.custom.as_ref());
        let nodes = Arc::new(
            RepoNodes::new(self.d.root.clone(), graph.clone())
                .with_links(self.link_graph.clone())
                .with_git(self.git_cell.clone()),
        );
        self.shown = Some(Shown {
            graph: graph.clone(),
            input: input.clone(),
            layout: placed.layout,
            tree: placed.tree,
            live: None,
            names: placed.names,
            live_tried: false,
        });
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
        self.search.open(
            self.d.root.clone(),
            self.repo_dir.join(atlas_graph::location::INDEX_FILE),
        );
        self.emit(RepoUpdate::Ready { nodes, timing });
        let phase = self.links.phase;
        self.publish_links(phase, None);
        // Highways after the buildings, on their own thread (#454).
        self.send_ribbons(RibbonMsg::Source { graph, input });
        // The Git lenses' values, from the history the store holds (#558).
        self.request_git();
        self.start_live();
    }

    /// Sends the ribbon thread a message, starting it first if needed. A
    /// thread that cannot start leaves the map without highways (logged).
    fn send_ribbons(&mut self, msg: RibbonMsg) {
        let msg = match &self.ribbons {
            None => msg,
            Some(tx) => match tx.send(msg) {
                Ok(()) => return,
                Err(std::sync::mpsc::SendError(m)) => {
                    // It stopped (a panic): started again below.
                    self.log("the highway thread stopped; starting it again");
                    self.ribbons = None;
                    // The map keeps nothing the new thread does not know.
                    self.emit(RepoUpdate::Ribbons(ribbons::RibbonsShown {
                        ribbons: Arc::from(Vec::new()),
                        grain: None,
                    }));
                    m
                }
            },
        };
        // A grain alone waits for the first city.
        if self.shown.is_none() && matches!(msg, RibbonMsg::Grain(_)) {
            return;
        }
        let tx = match ribbons::spawn(self.d.out.clone(), self.d.wake.clone()) {
            Ok(tx) => tx,
            Err(e) => {
                self.log(&format!("could not start the highway thread: {e}"));
                return;
            }
        };
        let _ = tx.send(RibbonMsg::Grain(self.grain));
        // A new thread knows no city: the one on screen first.
        if !matches!(msg, RibbonMsg::Source { .. })
            && let Some(s) = &self.shown
        {
            let _ = tx.send(RibbonMsg::Source {
                graph: s.graph.clone(),
                input: s.input.clone(),
            });
        }
        let _ = tx.send(msg);
        self.ribbons = Some(tx);
    }

    /// Loads the symbols of every file, one group per top-level node (a
    /// unit, a module or a file outside both), and sends the floor table.
    fn floors(&mut self, graph: &mut Graph, input: &OwnedSceneInput) {
        self.last_floors = None;
        let Some(store) = self.index.as_ref().and_then(Session::current) else {
            return;
        };
        let (msg, problem) = floor_msg(graph, store, input);
        if let Some(e) = problem {
            self.log(&e);
        }
        if let Some(m) = msg {
            self.last_floors = Some(m.clone());
            self.scene(m);
        }
    }

    // ------------------------------------------------------------ live (#141)

    /// Hands the index to a live index once one is shown: the writer
    /// session is released and the live index opened on a helper thread,
    /// so the map stays usable while it catches up with the disk.
    fn start_live(&mut self) {
        if self.stopping() || !matches!(self.live, LiveMode::Idle | LiveMode::Off) {
            return;
        }
        if self.index.as_ref().is_none_or(|s| s.role != Role::Writer) {
            if !matches!(self.live, LiveMode::Off) {
                self.live_off("another Atlas process is writing this index");
            }
            return;
        }
        // The lock goes with the session; the live index takes it again.
        self.index = None;
        self.live_epoch += 1;
        let epoch = self.live_epoch;
        let tx = self.d.tx.clone();
        let events_tx = std::sync::Mutex::new(self.d.tx.clone());
        let links_tx = std::sync::Mutex::new(self.d.tx.clone());
        let history_tx = std::sync::Mutex::new(self.d.tx.clone());
        let starter = self.d.live.clone();
        let root = self.d.root.clone();
        let cache = self.d.cache_root.clone();
        let spawned = std::thread::Builder::new()
            .name("atlas-live-open".into())
            .spawn(move || {
                let events: live::LiveEvents = Box::new(move |e| {
                    let tx = events_tx
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let _ = tx.send(Msg::Live(epoch, e));
                });
                let links: live::LiveLinks = Arc::new(move |c: &LinkChange| {
                    let tx = links_tx
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let _ = tx.send(Msg::Links(epoch, c.clone()));
                });
                let history: live::LiveHistory = Arc::new(move |e: &atlas_index::HistoryEvent| {
                    let tx = history_tx
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let _ = tx.send(Msg::History(epoch, e.clone()));
                });
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    starter.start_with_history(&root, &cache, events, links, history)
                }))
                .unwrap_or_else(|_| {
                    Err(AtlasError::Invalid(
                        "the live index stopped unexpectedly".into(),
                    ))
                });
                if let Err(std::sync::mpsc::SendError(Msg::LiveOpened(_, Ok(li)))) =
                    tx.send(Msg::LiveOpened(epoch, r))
                {
                    // The session is gone: release the index here.
                    li.shutdown();
                }
            });
        match spawned {
            Ok(j) => {
                if let Some(old) = self.live_opener.replace(j) {
                    let _ = old.join();
                }
                self.live = LiveMode::Starting;
            }
            Err(e) => {
                self.retake();
                self.live_off(&format!("could not start the live index thread: {e}"));
            }
        }
    }

    fn live_opened(&mut self, epoch: u64, r: atlas_core::Result<Box<dyn LiveIndex>>) {
        if epoch != self.live_epoch || !matches!(self.live, LiveMode::Starting) {
            if let Ok(li) = r {
                li.shutdown();
            }
            return;
        }
        match r {
            Ok(li) if !self.rebuild_after && !self.stopping() => {
                self.live = LiveMode::On(li);
                // Stored measures from older links are measured again.
                let quiet = Instant::now() + MEASURE_QUIET;
                self.measure_due = Some(self.measure_due.map_or(quiet, |d| d.min(quiet)));
                self.emit(RepoUpdate::Live(LiveStatus {
                    on: true,
                    reason: None,
                }));
            }
            Ok(li) => {
                li.shutdown();
                self.live = LiveMode::Idle;
                self.retake();
            }
            Err(e) => {
                self.retake();
                self.live_off(&format!("could not watch the folder: {e}"));
            }
        }
        if self.rebuild_after && !self.stopping() {
            self.rebuild_after = false;
            self.stop_live();
            if self.index.is_none() {
                self.retake();
            }
            self.cold();
        }
    }

    /// Live updates are off: the reason goes to the log and the interface.
    fn live_off(&mut self, reason: &str) {
        self.log(&format!("live updates off: {reason}"));
        let reason = format!("{} Cause: {reason}.", live::LIVE_OFF_NOTICE);
        self.live = LiveMode::Off;
        self.pending = None;
        self.outstanding = 0;
        self.delivered = None;
        self.batch_files = 0;
        self.catch_up = false;
        self.measure_due = None;
        self.measuring = false;
        self.progress.settled();
        self.emit(RepoUpdate::Live(LiveStatus {
            on: false,
            reason: Some(reason),
        }));
        // Nothing finds, follows or measures the connections now.
        self.links.measures_current = false;
        self.publish_links(atlas_api::LinksPhase::Off, None);
        self.history_off();
    }

    /// Stops the live index, if one runs, and drops what it had not shown.
    fn stop_live(&mut self) -> Option<StopTimes> {
        let mut times = None;
        match std::mem::replace(&mut self.live, LiveMode::Idle) {
            LiveMode::On(li) => {
                times = Some(li.shutdown());
                // Until it starts again (after a rebuild), say it is off.
                self.emit(RepoUpdate::Live(LiveStatus {
                    on: false,
                    reason: None,
                }));
            }
            LiveMode::Off => self.live = LiveMode::Off,
            LiveMode::Idle | LiveMode::Starting => {}
        }
        // Events still on their way belong to the old index.
        self.live_epoch += 1;
        self.history_off();
        self.measure_due = None;
        self.measuring = false;
        self.pending = None;
        self.outstanding = 0;
        self.delivered = None;
        self.batch_files = 0;
        self.catch_up = false;
        self.progress.settled();
        times
    }

    /// Takes the index's writer session again (after the live index let
    /// it go). A failure is the index error.
    fn retake(&mut self) {
        if self.index.is_some() {
            return;
        }
        match Session::open(&self.repo_dir) {
            Ok(s) => self.index = Some(s),
            Err(e) => self.fail(&e, "could not open the index"),
        }
    }

    fn live_event(&mut self, epoch: u64, e: IndexEvent) {
        if epoch != self.live_epoch {
            return;
        }
        match e {
            IndexEvent::Updating { files } => {
                self.outstanding += 1;
                self.batch_files += files;
                self.delivered.get_or_insert_with(Instant::now);
                // Updates before the live index is handed over are its
                // catch-up walk while opening; a save made during that walk
                // is merged into it and timed with it.
                self.catch_up |= matches!(self.live, LiveMode::Starting);
                if self.shown.is_some() {
                    self.progress.updating();
                }
            }
            IndexEvent::Changed(change) => {
                self.indexed = Some(Instant::now());
                match self.pending.as_mut() {
                    Some(p) => live::merge(p, change),
                    None => self.pending = Some(change),
                }
            }
            IndexEvent::Updated => {
                self.indexed = Some(Instant::now());
                self.outstanding = self.outstanding.saturating_sub(1);
                self.maybe_settled();
            }
            // From an update (its `Updated` follows) or from the history
            // walk after a `HEAD` move: neither ends an update here.
            IndexEvent::Failed(e) => self.fail(&e, "the index could not follow the disk"),
            // First-commit times after a `HEAD` move: plots stay put.
            _ => {}
        }
    }

    // ------------------------------------------------------- links (#422)

    /// Publishes the connections' state, with the files whose connections
    /// changed when there are any.
    fn publish_links(
        &mut self,
        phase: atlas_api::LinksPhase,
        files: Option<(Vec<atlas_api::NodeId>, bool)>,
    ) {
        self.links.phase = phase;
        self.links.files = files;
        if let LiveMode::On(li) = &self.live {
            // Make the query graph visible before the interface receives
            // the notification and requests connections or a path.
            let graph = li.snapshot();
            self.links.edges = graph.out.target.len() as u64;
            self.link_graph.publish(graph);
        }
        // Read by the session with the connections (#457).
        let scip = match &self.live {
            LiveMode::On(li) => li.scip().as_ref().map(super::scip::status_of),
            _ => None,
        };
        super::scip::publish(scip);
        let update = self.links.clone();
        self.emit(RepoUpdate::Links(update));
    }

    /// A link update or a step of the live index's background pass: the
    /// connections changed, and the measures wait for a quiet moment.
    fn links_changed(&mut self, epoch: u64, change: &LinkChange) {
        if epoch != self.live_epoch {
            return;
        }
        let phase = if change.stats.pending > 0 {
            atlas_api::LinksPhase::Updating
        } else {
            atlas_api::LinksPhase::Ready
        };
        let wrote = !change.files.is_empty() || change.stats.files_written > 0;
        // The first pass after the city was shown: measured as soon as it
        // ends, not after a quiet time.
        let found = self.links.phase == atlas_api::LinksPhase::Resolving;
        if wrote || found {
            self.links.measures_current = false;
            self.measure_due = Some(if found {
                Instant::now()
            } else {
                Instant::now() + MEASURE_QUIET
            });
        }
        let phase = if found && change.stats.pending > 0 {
            atlas_api::LinksPhase::Resolving
        } else {
            phase
        };
        let files = (!change.files.is_empty()).then(|| {
            let more = change.files.len() > live::MAX_CHANGED_NODES;
            let named = change
                .files
                .iter()
                .take(live::MAX_CHANGED_NODES)
                .map(|&id| atlas_api::NodeId::from(id))
                .collect();
            (named, more)
        });
        // The SCIP import's status moved on (#457), alone or with the rest.
        let scip_moved = match &self.live {
            LiveMode::On(li) => {
                li.scip().as_ref().map(super::scip::status_of) != super::scip::status()
            }
            _ => false,
        };
        if files.is_some() || phase != self.links.phase || wrote || scip_moved {
            self.publish_links(phase, files);
        }
        // The highways follow the connections (#454).
        if wrote && let LiveMode::On(li) = &self.live {
            let graph = li.snapshot();
            self.send_ribbons(RibbonMsg::Edges(graph));
        }
    }

    // ------------------------------------------------------ history (#443)

    /// Nothing reads the history now: say so, if it said anything.
    fn history_off(&mut self) {
        self.history_held = false;
        if self.history.phase != atlas_api::HistoryPhase::Off {
            self.history = HistoryUpdate::off();
            let update = self.history.clone();
            self.emit(RepoUpdate::History(update));
        }
    }

    /// One event of the live index's history run: the phase and counts for
    /// the status line, published at once on a change of phase and at most
    /// ten times a second between.
    fn history_event(&mut self, epoch: u64, e: &atlas_index::HistoryEvent) {
        use atlas_api::HistoryPhase as P;
        use atlas_index::{HistoryEvent as E, HistoryRun};
        if epoch != self.live_epoch {
            return;
        }
        let count = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
        let mut h = self.history.clone();
        h.data_changed = false;
        let mut urgent = true;
        match e {
            E::Started => h = HistoryUpdate::reading(),
            E::Progress { commits } => {
                h.phase = P::Reading;
                h.commits = count(*commits);
                urgent = false;
            }
            E::BlameProgress { done, total } => {
                h.phase = P::Blaming;
                h.blame_done = count(*done);
                h.blame_total = count(*total);
                // The history rows reached the graph just before this.
                h.data_changed = *done == 0;
                urgent = *done == 0 || done >= total;
            }
            E::Finished(s) => {
                h.phase = if s.run == HistoryRun::NoGit {
                    P::NoGit
                } else {
                    P::Ready
                };
                if s.run != HistoryRun::UpToDate {
                    h.commits = count(s.commits);
                }
                h.complete = s.complete;
                h.oldest_time = (s.oldest_time != 0).then_some(s.oldest_time as f64);
                h.blame_done = h.blame_done.max(h.blame_total);
                h.data_changed = s.run != HistoryRun::UpToDate;
            }
            E::Failed(err) => {
                self.log(&format!("could not read the git history: {err}"));
                h.phase = P::Failed;
                h.data_changed = true;
            }
        }
        let now = self.now_ms();
        let data_changed = h.data_changed;
        self.history = h;
        if data_changed {
            // New commit counts, times or blame: read the Git lenses'
            // values again (#558).
            self.request_git();
        }
        if urgent || now - self.history_ms >= HISTORY_GAP_MS {
            self.publish_history();
        } else {
            // Published by `flush` when the gap has passed.
            self.history_held = true;
        }
    }

    // ------------------------------------------------------ Git lenses (#558)

    fn set_window(&mut self, window: atlas_api::TimeWindow) {
        if window == self.window {
            return;
        }
        self.window = window;
        self.request_git();
    }

    /// Reads the Git lenses' values for the window on a worker thread, from
    /// the index as it is now. A newer request makes this one's answer
    /// stale.
    fn request_git(&mut self) {
        if self.shown.is_none() || self.stopping() {
            return;
        }
        self.git_seq += 1;
        let seq = self.git_seq;
        let path = atlas_graph::location::index_path(&self.repo_dir);
        let window = super::scene_window(self.window);
        let tx = self.d.tx.clone();
        let spawned = std::thread::Builder::new()
            .name("atlas-git-lens".into())
            .spawn(move || {
                let r = Store::open_read_only(&path)
                    .and_then(|s| super::windows::read(&s, super::windows::now(), window));
                let _ = tx.send(Msg::Git(seq, r));
            });
        if let Err(e) = spawned {
            self.log(&format!("could not start reading the git lens values: {e}"));
        }
    }

    fn git_read(&mut self, seq: u64, r: atlas_core::Result<GitData>) {
        if seq != self.git_seq {
            return;
        }
        match r {
            Ok(data) => {
                let data = Arc::new(data);
                super::windows::set(&self.git_cell, Some(data.clone()));
                self.git = Some(data);
                // History metrics in the graph moved with them (the history
                // run refreshes the live index's graph first).
                self.values_arrived(ValueSource::History);
                // The page fetches the lens list again when told the new
                // legends are in (a window switch fetches before they are).
                self.emit(RepoUpdate::GitValues);
            }
            // Counts only in the log: never a name.
            Err(e) => {
                self.log(&format!("could not read the git lens values: {e}"));
            }
        }
    }

    fn publish_history(&mut self) {
        self.history_ms = self.now_ms();
        self.history_held = false;
        let update = self.history.clone();
        self.emit(RepoUpdate::History(update));
    }

    /// The live index has link work queued: measuring now would measure
    /// connections about to change.
    fn links_busy(&self) -> bool {
        matches!(
            self.links.phase,
            atlas_api::LinksPhase::Updating | atlas_api::LinksPhase::Resolving
        )
    }

    /// Measures again once link updates have been quiet for
    /// [`MEASURE_QUIET`] and the background pass has nothing left.
    fn maybe_measure(&mut self) {
        let Some(due) = self.measure_due else {
            return;
        };
        if self.measuring || Instant::now() < due || self.links_busy() || self.stopping() {
            return;
        }
        let LiveMode::On(li) = &self.live else {
            return;
        };
        self.measure_due = None;
        self.measuring = true;
        let epoch = self.live_epoch;
        let tx = std::sync::Mutex::new(self.d.tx.clone());
        li.measure(Box::new(move |r| {
            let tx = tx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = tx.send(Msg::Measured(epoch, r));
        }));
    }

    fn measured(&mut self, epoch: u64, r: atlas_core::Result<Option<MeasureSummary>>) {
        if epoch != self.live_epoch {
            return;
        }
        self.measuring = false;
        if r.is_ok() {
            self.measure_failures = 0;
        }
        // New reach values: names rank by them (#424).
        if matches!(r, Ok(Some(_))) {
            self.search.measured();
        }
        match r {
            // Current unless connections changed while it ran (or there
            // are none to measure).
            Ok(_)
                if self.measure_due.is_none() && self.links.phase != atlas_api::LinksPhase::Off =>
            {
                // The new values first: the interface fetches the lens
                // list again when it hears the measures are current.
                if matches!(r, Ok(Some(_))) {
                    self.values_arrived(ValueSource::Connections);
                }
                if !self.links.measures_current {
                    self.links.measures_current = true;
                    let phase = self.links.phase;
                    self.publish_links(phase, None);
                }
            }
            Ok(_) => {}
            Err(e) => {
                self.log(&format!("could not measure the connections: {e}"));
                // Tried again after a quiet time, a few times.
                self.measure_failures += 1;
                if self.measure_failures < MEASURE_TRIES && self.measure_due.is_none() {
                    self.measure_due = Some(Instant::now() + MEASURE_QUIET);
                }
            }
        }
    }

    /// Refresh every legend and any lens that reads the new values. A
    /// pending change brings its own fresh input and legends instead.
    fn values_arrived(&mut self, source: ValueSource) {
        if self.pending.is_some() {
            return;
        }
        // The live index's graph, or the one shown while there is none.
        let graph = match (&self.live, &self.shown) {
            (LiveMode::On(li), _) => li.snapshot(),
            (_, Some(s)) => Arc::clone(&s.graph),
            (_, None) => return,
        };
        let Some(s) = self.shown.as_mut() else {
            return;
        };
        // The shown input's graph indexes must hold in the new graph.
        let same = s
            .input
            .source
            .files
            .iter()
            .zip(&s.input.graph_ix)
            .all(|(f, &ix)| graph.ix(f.node) == Some(ix));
        if !same {
            self.pending = Some(GraphChange::default());
            return;
        }
        s.graph = Arc::clone(&graph);
        // The first measure often finishes after the city is on screen.
        // A lens set alone cannot update the scene's landmark and hub spots.
        let marks = if source == ValueSource::Connections {
            s.input.refreshed_marks(&graph).map(|input| {
                s.input = Arc::new(input);
                s.input.source.clone()
            })
        } else {
            None
        };
        self.link_graph
            .publish_blocks(&graph, &s.input, self.custom.as_ref());
        let lens = scene_lens(self.d.lens);
        let extras = LensExtras {
            git: git_values(&self.git),
            custom: self.custom.as_deref(),
        };
        let resend = match source {
            ValueSource::Connections => lens.def().uses_connections,
            ValueSource::History => lens.history() != LensHistory::None,
        };
        let values = resend.then(|| lens_values_with(&graph, &s.input, lens, extras));
        let infos = super::lenses::lens_infos_with(
            &graph,
            &s.input,
            &s.names,
            self.custom.as_deref(),
            self.custom_note.as_deref(),
            self.git.as_deref(),
        );
        if let Some(source) = marks {
            self.input_version += 1;
            self.scene(SceneMsg::Update {
                input_version: self.input_version,
                source,
                changed: Vec::new(),
                report: None,
                lens: None,
            });
            // Updates clear the worker's floor strips. Restore them unless
            // a structural change already scheduled a fresh table.
            self.floors_due.get_or_insert(false);
        }
        if let Some(v) = values {
            self.scene(SceneMsg::Lens(v));
        }
        self.emit(RepoUpdate::Lenses(infos));
    }

    /// Nothing left to index or show: `Ready` again.
    fn maybe_settled(&mut self) {
        if self.outstanding == 0 && self.pending.is_none() {
            // Batches that changed nothing end here, with no timing line.
            self.progress.settled();
            self.delivered = None;
            self.batch_files = 0;
            self.catch_up = false;
        }
    }

    /// Shows the changes merged so far: rules for change, scene diff, and
    /// the change for the interface.
    fn live_run(&mut self) {
        if !matches!(self.live, LiveMode::On(_)) || self.shown.is_none() {
            return;
        }
        let Some(change) = self.pending.take() else {
            return;
        };
        self.search.changed(&change);
        let started = Instant::now();
        let graph = match &self.live {
            LiveMode::On(li) => li.snapshot(),
            _ => return,
        };
        self.link_graph.publish(graph.clone());
        let (layout, report, moved_plots) = self.relayout(&graph, &change);
        let input = Arc::new(scene_input(&graph, &layout));
        self.link_graph
            .publish_blocks(&graph, &input, self.custom.as_ref());
        let lens = self.lens_values(&graph, &input, scene_lens(self.d.lens));
        let mut changed: Vec<u32> = change
            .added
            .iter()
            .chain(&change.updated)
            .chain(&change.symbols_changed)
            .chain(change.size_changed.iter().map(|s| &s.0))
            .filter_map(|&id| graph.ix(id).and_then(|ix| input.building_of(ix)))
            .collect();
        changed.sort_unstable();
        changed.dedup();
        let old = self
            .shown
            .as_ref()
            .map(|s| (s.input.source.city.extent, s.input.source.files.len()));
        let extent = input.source.city.extent;
        let files = input.source.files.len();
        self.input_version += 1;
        let labels = self.shown.as_ref().and_then(|s| {
            (moved_plots || live::is_structural(&change))
                .then(|| RepoLabels::new(&graph, &input, &s.names))
        });
        self.scene_with_labels(
            SceneMsg::Update {
                input_version: self.input_version,
                source: input.source.clone(),
                changed,
                report,
                lens: Some(lens),
            },
            labels,
        );
        // Plots that moved or a new extent: navigation gets the new layout
        // too (#129).
        if old != Some((extent, files)) || moved_plots {
            let names = self
                .shown
                .as_ref()
                .map(|s| s.names.as_slice())
                .unwrap_or(&[]);
            let world = nav_world(&input.source.city, &layout, names);
            self.emit(RepoUpdate::City {
                extent,
                files,
                world,
            });
        }
        let names = self
            .shown
            .as_ref()
            .map(|s| s.names.as_slice())
            .unwrap_or(&[]);
        self.emit(RepoUpdate::Lenses(super::lenses::lens_infos_with(
            &graph,
            &input,
            names,
            self.custom.as_deref(),
            self.custom_note.as_deref(),
            self.git.as_deref(),
        )));
        let parse_problems = input
            .graph_ix
            .iter()
            .filter(|&&ix| graph.flags(ix).contains(NodeFlags::PARSE_ERRORS))
            .count() as u64;
        // Names and paths change only with a structural change; symbols only
        // when a file's symbols did. Otherwise the lookup in use stays (it
        // knows the symbols loaded with the floors).
        let reload = live::is_structural(&change)
            || !change.symbols_changed.is_empty()
            || self.last_floors.is_none();
        let nodes = reload.then(|| {
            Arc::new(
                RepoNodes::new(self.d.root.clone(), graph.clone())
                    .with_links(self.link_graph.clone())
                    .with_git(self.git_cell.clone()),
            )
        });
        // Highways (#454): a new table when plots or nodes changed, the
        // connections compared otherwise.
        let msg = if moved_plots || live::is_structural(&change) {
            RibbonMsg::Source {
                graph: graph.clone(),
                input: input.clone(),
            }
        } else {
            RibbonMsg::Edges(graph.clone())
        };
        self.send_ribbons(msg);
        if let Some(s) = self.shown.as_mut() {
            s.graph = graph;
            s.input = input;
        }
        let (named, more) = live::named_nodes(&change);
        let now = Instant::now();
        let timing = UpdateTiming {
            files: self.batch_files,
            watch_to_index_ms: match (self.delivered, self.indexed) {
                (Some(d), Some(i)) => i.saturating_duration_since(d).as_secs_f64() * 1e3,
                _ => 0.0,
            },
            index_ms: now.duration_since(started).as_secs_f64() * 1e3,
            apply_ms: None,
            catch_up: self.catch_up,
        };
        self.delivered = None;
        self.batch_files = 0;
        self.catch_up = false;
        self.floors_due = Some(self.floors_due.unwrap_or(false) || reload);
        self.lock_due |= moved_plots;
        if self.outstanding == 0 {
            self.progress.ready(files as u64, parse_problems);
        }
        self.emit(RepoUpdate::Changed(LiveChange {
            nodes,
            removed: change
                .removed
                .iter()
                .map(|&id| atlas_api::NodeId::from(id))
                .collect(),
            files: named.into_iter().map(atlas_api::NodeId::from).collect(),
            more,
            layout_changed: moved_plots,
            timing,
            sent: now,
        }));
    }

    /// Brings the shown layout to `graph` by the rules for change. Returns
    /// the layout, the batch report for the scene, and whether any plot or
    /// container changed. A batch the rules refuse is logged and the city
    /// placed again from the lock on disk.
    fn relayout(
        &mut self,
        graph: &Graph,
        change: &GraphChange,
    ) -> (Layout, Option<BatchReport>, bool) {
        let name = self.name.clone();
        let structural = live::is_structural(change);
        let Some(shown) = self.shown.as_mut() else {
            return (Layout::default(), None, false);
        };
        if shown.live.is_none() {
            match LiveLayout::from_layout(shown.layout.clone(), &shown.tree) {
                Ok(l) => shown.live = Some(l),
                Err(e) => {
                    let line = format!("layout could not follow changes ({e:?}): placed again");
                    return self.replace(graph, &line);
                }
            }
        }
        let tree = structural.then(|| {
            let plan = place::district_plan(graph, &name);
            shown.names = plan.names;
            plan.tree
        });
        let shown = self.shown.as_mut().expect("shown");
        let live_layout = shown.live.as_mut().expect("live layout");
        let changes = live::layout_changes(live_layout, graph, tree.as_ref(), change);
        if changes.is_empty() {
            if let Some(t) = tree {
                shown.tree = t;
            }
            return (shown.layout.clone(), None, false);
        }
        match live_layout.apply(&changes) {
            Ok(report) => {
                let layout = live_layout.layout();
                shown.layout = layout.clone();
                if let Some(t) = tree {
                    shown.tree = t;
                }
                let moved = !report.moved.is_empty()
                    || !report.grown.is_empty()
                    || !report.relocated.is_empty()
                    || !report.added.is_empty()
                    || !report.removed.is_empty()
                    || report.city_grew;
                (layout, Some(report), moved)
            }
            Err(e) => {
                let line = format!("rules for change refused a batch ({e}): placed again");
                self.replace(graph, &line)
            }
        }
    }

    /// Places the city again from the lock on disk, after `why`.
    fn replace(&mut self, graph: &Graph, why: &str) -> (Layout, Option<BatchReport>, bool) {
        self.log(why);
        // Plots the lock does not hold may move: the interface says so.
        self.replaced += 1;
        self.emit(RepoUpdate::Live(LiveStatus {
            on: true,
            reason: Some(format!(
                "the layout could not follow a change and was placed again from the saved \
                 lock ({} so far): {why}",
                self.replaced
            )),
        }));
        let placed = place::place(graph, &self.name, &self.d.root, &self.repo_dir, true);
        let Some(shown) = self.shown.as_mut() else {
            return (Layout::default(), None, false);
        };
        match placed {
            Some(p) => {
                shown.layout = p.layout.clone();
                shown.tree = p.tree;
                shown.names = p.names;
                shown.live = None;
                shown.live_tried = false;
                (p.layout, None, true)
            }
            None => (shown.layout.clone(), None, false),
        }
    }

    /// Work for a quiet moment after live runs: floors for the new city and
    /// the personal lock, once no change waits.
    fn settle(&mut self) {
        if self.pending.is_some() || self.outstanding > 0 {
            return;
        }
        if let Some(reload) = self.floors_due.take() {
            if reload {
                self.reload_floors();
            } else if let Some(m) = self.last_floors.clone() {
                self.scene(m);
            }
        }
        if self.lock_due {
            self.lock_due = false;
            self.save_lock();
        }
        // The rules for change, ready before the first save rather than
        // built during it (#273). Tried once per layout: after a failure
        // the next live run builds it again and, failing, places the city
        // again as before.
        if matches!(self.live, LiveMode::On(_))
            && let Some(shown) = self.shown.as_mut()
            && shown.live.is_none()
            && !shown.live_tried
        {
            shown.live_tried = true;
            shown.live = LiveLayout::from_layout(shown.layout.clone(), &shown.tree).ok();
        }
    }

    /// Loads the floors of the shown city again, from a read-only view of
    /// the index so the live index never waits for it, and hands the
    /// interface a lookup that knows the symbols.
    fn reload_floors(&mut self) {
        // A later marks-only update must never reapply strips indexed by
        // the previous file order, even when the new table is empty.
        self.last_floors = None;
        let Some(shown) = &self.shown else {
            return;
        };
        let path = atlas_graph::location::index_path(&self.repo_dir);
        let store = match Store::open_read_only(&path) {
            Ok(s) => s,
            Err(e) => {
                self.log(&format!("floors not loaded: {e}"));
                return;
            }
        };
        let mut graph = (*shown.graph).clone();
        let (msg, problem) = floor_msg(&mut graph, &store, &shown.input);
        drop(store);
        if let Some(p) = problem {
            self.log(&p);
        }
        if let Some(m) = msg {
            self.last_floors = Some(m.clone());
            self.scene(m);
        }
        let nodes = Arc::new(
            RepoNodes::new(self.d.root.clone(), Arc::new(graph))
                .with_links(self.link_graph.clone())
                .with_git(self.git_cell.clone()),
        );
        self.emit(RepoUpdate::Nodes(nodes));
    }

    fn save_lock(&mut self) {
        let Some(shown) = &self.shown else {
            return;
        };
        if let Err(e) = place::save_lock(&self.repo_dir, &shown.layout) {
            self.log(&format!("could not save the layout lock: {e}"));
        }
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

/// The Git values in `git`, for the lens table.
fn git_values(git: &Option<Arc<GitData>>) -> Option<&atlas_scene::lens::GitValues> {
    git.as_deref().map(|g| &g.values)
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

fn display(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// The laid-out city for navigation (#129): built here, on the repository
/// thread, since it sorts every node.
fn nav_world(
    city: &Arc<atlas_layout::City>,
    layout: &Layout,
    names: &[(atlas_core::NodeId, String)],
) -> Arc<crate::nav::world::NavWorld> {
    let annexes = layout
        .annexes
        .iter()
        .map(|a| (a.annex, a.container))
        .collect();
    Arc::new(crate::nav::world::NavWorld::new(
        city.clone(),
        annexes,
        names.to_vec(),
    ))
}

/// The floor table of every file: the symbols of each top-level node (a
/// unit, a module or a file outside both) loaded into `graph`. Returns the
/// message for the scene, if any file has floors, and a problem for the log.
fn floor_msg(
    graph: &mut Graph,
    store: &Store,
    input: &OwnedSceneInput,
) -> (Option<SceneMsg>, Option<String>) {
    let units: Vec<_> = graph
        .nodes()
        .filter(|&ix| graph.parent(ix).is_none() && graph.kind(ix) != NodeKind::Symbol)
        .map(|ix| graph.id(ix))
        .collect();
    let mut table = FloorTable::new();
    let mut problem = None;
    for unit in units {
        if let Err(e) = load_symbols(graph, store, input, unit, &mut table) {
            problem = Some(format!("floors incomplete: {e}"));
            break;
        }
    }
    let strips: Vec<(u32, u32)> = (0..input.source.files.len() as u32)
        .filter_map(|b| Some((b, table.strip_of(b))).filter(|&(_, s)| s != 0))
        .collect();
    if strips.is_empty() {
        return (None, problem);
    }
    let msg = SceneMsg::Floors {
        offset: 0,
        words: table.words().into(),
        strips,
    };
    (Some(msg), problem)
}

/// The short commit id of a detached `HEAD` (#587): seven hex digits.
pub(super) fn detached_at(info: &atlas_git::RepoInfo) -> Option<String> {
    let head = info.head.filter(|_| info.detached)?;
    Some(
        head[..4]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()[..7]
            .to_owned(),
    )
}

#[cfg(test)]
mod detached_tests {
    use super::detached_at;

    #[test]
    fn a_detached_head_gives_seven_hex_digits_and_a_branch_gives_none() {
        let mut info = atlas_git::RepoInfo {
            head: Some([
                0xab, 0xcd, 0xef, 0x12, 0x34, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ]),
            detached: true,
            ..Default::default()
        };
        assert_eq!(detached_at(&info).as_deref(), Some("abcdef1"));
        info.detached = false;
        info.branch = Some("main".into());
        assert_eq!(detached_at(&info), None);
        info.detached = true;
        info.head = None;
        assert_eq!(detached_at(&info), None);
    }
}
