//! Opening a repository in the shell (#125, SDD 18.2, 17.3, 18.6).
//!
//! [`RepoSession::open`] starts the `atlas-repo` thread, which owns the
//! repository's index session ([`atlas_graph::session`]):
//!
//! - **Warm start.** A current index of this schema version is loaded, laid
//!   out from its lock and shown at once; the pipeline does not run.
//! - **Cold start.** `atlas_index::index_cold` (the same code as
//!   `atlas index`) runs on its own `atlas-index` thread, with a pool of the
//!   core count minus one, into the index's building file. The city appears
//!   as the stages land: ground, plots and buildings as soon as a lock places
//!   them or first-commit times are stored, then heights, colours and floors
//!   when the parse is done. The building file replaces the index only when
//!   the run finishes, so the index on disk is always a complete run and an
//!   error leaves the last good index and scene in place.
//!
//! Everything the main thread receives is already built ([`RepoUpdate`]):
//! scene diff batches, index state (at most ten updates a second) and the
//! nodes for the interface. It drains them at the start of a frame with
//! [`OpenRepo::drain`], within a per-frame budget, and never waits.
//!
//! Nothing is written inside the opened folder: the index, the personal
//! layout lock and the log live in the cache folder (SDD 18.4, 20).

pub mod briefing;
pub mod custom_lens;
mod driver;
pub mod focus;
pub mod highlight;
pub mod history;
pub mod labels;
pub mod lenses;
pub mod live;
pub mod nodes;
pub mod overview;
pub mod pipeline;
pub mod place;
pub mod progress;
pub mod queries;
pub mod ribbons;
pub mod scip;
pub mod search;
pub mod windows;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use atlas_api::{ApiError, ErrorCode, IndexState, LensId};
use atlas_scene::DiffBatch;
use atlas_scene::diff::SceneDiff;

use driver::{Driver, Msg, RunCancel};
pub use driver::{LOG_FILE, SLOW_CLOSE};
use live::{LiveStarter, UpdateTiming};
use nodes::RepoNodes;
use pipeline::Pipeline;

/// Wakes the main thread after the driver sent something.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Scene bytes the main thread applies in one frame at most, unless a
/// single batch is larger (a batch is applied whole). Keeps a large first
/// scene from stalling forwarded input for many frames in a row (decision
/// 0025); the rest waits for the next frame.
pub const FRAME_BUDGET_BYTES: usize = 32 << 20;

/// How long [`RepoSession::shutdown`] waits for the driver by default.
pub const SHUTDOWN_LIMIT: Duration = Duration::from_millis(1500);

/// Checks that `path` is an existing folder (a symbolic link to one is
/// followed) and returns its canonical form, so two spellings of one folder
/// share an index.
pub fn validate_root(path: &Path) -> Result<PathBuf, ApiError> {
    let refused = |m: String| ApiError::new(ErrorCode::Refused, m);
    let meta = std::fs::metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            refused("no such folder".into())
        } else {
            refused(format!("cannot read the folder: {e}"))
        }
    })?;
    if !meta.is_dir() {
        return Err(refused("not a folder: open a folder, not a file".into()));
    }
    std::fs::canonicalize(path).map_err(|e| refused(format!("cannot resolve the folder: {e}")))
}

/// The repository's name: its folder name, lossy (SDD 21).
#[must_use]
pub fn repo_name(root: &Path) -> String {
    root.file_name().map_or_else(
        || "repository".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The scene's lens for an interface lens.
#[must_use]
pub fn scene_lens(lens: LensId) -> atlas_scene::LensId {
    match lens {
        LensId::Structure => atlas_scene::LensId::Structure,
        LensId::Size => atlas_scene::LensId::Size,
        LensId::Dependencies => atlas_scene::LensId::Dependencies,
        LensId::Cycles => atlas_scene::LensId::Cycles,
        LensId::Unused => atlas_scene::LensId::Unused,
        LensId::Churn => atlas_scene::LensId::Churn,
        LensId::Age => atlas_scene::LensId::Age,
        LensId::Owners => atlas_scene::LensId::Owners,
        LensId::KnowledgeRisk => atlas_scene::LensId::KnowledgeRisk,
        LensId::Complexity => atlas_scene::LensId::Complexity,
        LensId::Language => atlas_scene::LensId::Language,
        LensId::PublicApi => atlas_scene::LensId::PublicApi,
        LensId::Custom => atlas_scene::LensId::Custom,
    }
}

/// The scene's time window for an interface one (#558).
#[must_use]
pub fn scene_window(window: atlas_api::TimeWindow) -> atlas_scene::lens::TimeWindow {
    use atlas_api::TimeWindow as W;
    use atlas_scene::lens::TimeWindow as S;
    match window {
        W::Days30 => S::Days30,
        W::Days90 => S::Days90,
        W::Days365 => S::Days365,
        W::All => S::All,
    }
}

/// The lens colour ramps of an interface theme.
#[must_use]
pub fn theme_ramps(theme: atlas_api::Theme) -> atlas_scene::ThemeRamps {
    map_theme(theme).ramps()
}

/// The map's look for an interface theme.
#[must_use]
pub fn map_theme(theme: atlas_api::Theme) -> atlas_render::Theme {
    match theme {
        atlas_api::Theme::Night => atlas_render::ThemeId::Night,
        atlas_api::Theme::Blueprint => atlas_render::ThemeId::Blueprint,
    }
    .theme()
}

/// Resident memory of this process, MB, where the system says (Linux).
#[must_use]
pub fn resident_mb() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb: f64 = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    Some(kb / 1024.0)
}

/// Whether the open used an existing index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    Warm,
    Cold,
}

/// How long an open took, ms from [`RepoSession::open`].
#[derive(Clone, Debug, PartialEq)]
pub struct OpenTiming {
    pub mode: OpenMode,
    pub files: u64,
    /// The first city (ground, plots and buildings) was sent.
    pub first_plots_ms: f64,
    /// The measured city was sent and the index is ready.
    pub ready_ms: f64,
    /// Files the pipeline parsed: 0 on a warm start.
    pub files_parsed: u64,
    /// Loading every file's symbols into floors at Ready, ms.
    pub floors_ms: f64,
    /// Resident memory that load added, MB (Linux only; `None` elsewhere).
    pub floors_mb: Option<f64>,
}

impl OpenTiming {
    /// The one line printed per open. No paths.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "atlas open: mode={} files={} first_plots_ms={:.0} ready_ms={:.0} parsed={} \
             floors_ms={:.0} floors_mb={}",
            match self.mode {
                OpenMode::Warm => "warm",
                OpenMode::Cold => "cold",
            },
            self.files,
            self.first_plots_ms,
            self.ready_ms,
            self.files_parsed,
            self.floors_ms,
            self.floors_mb
                .map_or_else(|| "n/a".to_owned(), |m| format!("{m:.0}"))
        )
    }
}

/// What the driver sends the main thread, in order.
pub enum RepoUpdate {
    /// The checked-out branch, once read (`None`: detached or no git).
    Branch(Option<String>),
    /// The short commit id when `HEAD` is detached (#587); `None` otherwise.
    Detached(Option<String>),
    /// Whether the folder is a Git repository, and a shallow one (#136).
    Git(atlas_api::GitState),
    Index(IndexState),
    /// A replacement name table travels with the first batch that uses it.
    Scene(DiffBatch, Option<Box<labels::RepoLabels>>),
    /// The city on screen now has this extent in cells and this many files;
    /// `world` is it laid out, for navigation (#129), built on this thread.
    City {
        extent: (u32, u32),
        files: usize,
        world: Arc<crate::nav::world::NavWorld>,
    },
    /// The index is ready.
    Ready {
        nodes: Arc<RepoNodes>,
        timing: OpenTiming,
    },
    /// Live updates started, or could not (#141).
    Live(LiveStatus),
    /// A change on disk is on the map: its scene diff went out just
    /// before (#141).
    Changed(LiveChange),
    /// The nodes with the symbols loaded for the floors, after live runs:
    /// the lookup to use from now on (#141).
    Nodes(Arc<RepoNodes>),
    /// The lens descriptions with the city's real ranges (#135).
    Lenses(Vec<atlas_api::LensInfo>),
    /// Where the connections are, and which files' connections changed
    /// (#422).
    Links(LinksUpdate),
    /// How reading the git history and blame goes (#443).
    History(HistoryUpdate),
    /// New Git lens values are in the legends sent just before (#558):
    /// the history generation moves so the page fetches them.
    GitValues,
    /// Custom values and their legend have been replaced, even if the
    /// displayed lens and the range of its values are unchanged (#772).
    CustomValues,
    /// What is lit on the map now (#348); its scene diff went out just
    /// before.
    Highlight(Option<crate::session::HighlightShown>),
    /// The highways to draw from now on (#454), built on the ribbon thread
    /// after the scene batch of their city.
    Ribbons(ribbons::RibbonsShown),
    /// The focus is lit with these ribbons, or ended (#536); its highlight
    /// goes out as `Highlight`.
    Focus(Option<focus::FocusShown>),
}

/// The connections of the open repository, for the interface (#422).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinksUpdate {
    pub phase: atlas_api::LinksPhase,
    /// Measures were computed from the connections as they are.
    pub measures_current: bool,
    /// The files whose connections changed, at most
    /// [`live::MAX_CHANGED_NODES`], and whether there were more; `None`
    /// when only the phase or the measures changed.
    pub files: Option<(Vec<atlas_api::NodeId>, bool)>,
    /// File-to-file connections in the live index's graph, as last read.
    pub edges: u64,
}

/// The git history of the open repository, for the interface (#443). Counts
/// only: no author name is ever in it.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryUpdate {
    pub phase: atlas_api::HistoryPhase,
    pub commits: u32,
    pub blame_done: u32,
    pub blame_total: u32,
    pub complete: bool,
    pub oldest_time: Option<f64>,
    /// History data in the map's graph changed (commit counts, last
    /// changes, authors, blame lines): lenses and panels that show it
    /// refresh.
    pub data_changed: bool,
}

impl HistoryUpdate {
    /// Nothing reads the history.
    #[must_use]
    pub fn off() -> Self {
        HistoryUpdate {
            phase: atlas_api::HistoryPhase::Off,
            commits: 0,
            blame_done: 0,
            blame_total: 0,
            complete: false,
            oldest_time: None,
            data_changed: false,
        }
    }

    /// The history run started.
    #[must_use]
    pub fn reading() -> Self {
        HistoryUpdate {
            phase: atlas_api::HistoryPhase::Reading,
            ..Self::off()
        }
    }
}

/// Whether changes on disk reach the map, and why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveStatus {
    pub on: bool,
    pub reason: Option<String>,
}

/// One live run, for the interface (#141).
#[derive(Clone)]
pub struct LiveChange {
    /// The nodes of the index as it is now, when names, paths or symbols
    /// changed; `None` keeps the lookup in use.
    pub nodes: Option<Arc<RepoNodes>>,
    /// Nodes the change removed: a selection or hover on one is cleared.
    pub removed: Vec<atlas_api::NodeId>,
    /// Nodes the change named, at most [`live::MAX_CHANGED_NODES`].
    pub files: Vec<atlas_api::NodeId>,
    /// The change named more nodes than `files` holds.
    pub more: bool,
    /// A plot or container was added, removed, moved or resized.
    pub layout_changed: bool,
    /// The run's timing; `apply_ms` is filled by the main thread.
    pub timing: UpdateTiming,
    /// When the repository thread sent it.
    pub sent: Instant,
}

impl RepoUpdate {
    /// Bytes of instance data a scene batch carries; 0 for the rest.
    #[must_use]
    pub fn scene_bytes(&self) -> usize {
        let RepoUpdate::Scene(b, _) = self else {
            return 0;
        };
        b.diffs
            .iter()
            .map(|d| match d {
                SceneDiff::Replace { bytes, .. }
                | SceneDiff::Write { bytes, .. }
                | SceneDiff::LensSet { bytes, .. } => bytes.len(),
                SceneDiff::Floors { words, .. } => words.len() * 4,
                _ => 0,
            })
            .sum()
    }
}

/// What a session is started with.
#[derive(Clone)]
pub struct RepoOptions {
    /// The cache folder (SDD 18.4); the repository's index lives in a
    /// subfolder named by its root.
    pub cache_root: PathBuf,
    pub pipeline: Arc<dyn Pipeline>,
    /// The lens to measure the city with.
    pub lens: LensId,
    /// The theme whose ramp lens colours use.
    pub theme: atlas_api::Theme,
    /// What follows the folder once the index is shown (#141).
    pub live: Arc<dyn LiveStarter>,
}

/// The main thread's handle on the `atlas-repo` thread. Sending never
/// blocks. Dropping it stops the thread and the run in progress without
/// waiting.
pub struct RepoSession {
    tx: Option<Sender<Msg>>,
    stop: Arc<AtomicBool>,
    cancel: RunCancel,
    join: Option<JoinHandle<()>>,
}

impl RepoSession {
    /// Starts the session for the canonical folder `root` (see
    /// [`validate_root`]). Updates go to `out`; `wake` is called after each
    /// burst of them.
    pub fn open(
        root: PathBuf,
        options: RepoOptions,
        out: Sender<RepoUpdate>,
        wake: Waker,
    ) -> std::io::Result<RepoSession> {
        let opened = Instant::now();
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel: RunCancel = Arc::new(Mutex::new(Arc::new(AtomicBool::new(false))));
        let driver = Driver {
            root,
            cache_root: options.cache_root,
            pipeline: options.pipeline,
            rx,
            tx: tx.clone(),
            out,
            wake,
            stop: stop.clone(),
            cancel: cancel.clone(),
            opened,
            lens: options.lens,
            theme: options.theme,
            live: options.live,
        };
        let join = std::thread::Builder::new()
            .name("atlas-repo".into())
            .spawn(move || driver.run())?;
        Ok(RepoSession {
            tx: Some(tx),
            stop,
            cancel,
            join: Some(join),
        })
    }

    fn send(&self, msg: Msg) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(msg);
        }
    }

    /// Index again from scratch; the scene on screen stays until it is done.
    pub fn rebuild(&self) {
        self.send(Msg::Rebuild);
    }

    pub fn set_lens(&self, lens: LensId) {
        self.send(Msg::Lens(lens));
    }

    /// The time window of the Git lenses (#558).
    pub fn set_time_window(&self, window: atlas_api::TimeWindow) {
        self.send(Msg::Window(window));
    }

    pub fn set_theme(&self, theme: atlas_api::Theme) {
        self.send(Msg::Theme(theme));
    }

    /// The values of the Custom lens, read from the user's file (#561).
    pub fn set_custom_lens(&self, values: Arc<atlas_scene::CustomValues>) {
        self.send(Msg::CustomLens(values));
    }

    /// Light a set of nodes, or nothing (#348).
    pub fn set_highlight(&self, ask: Option<crate::session::HighlightAsk>) {
        self.send(Msg::Highlight(ask));
    }

    /// The grain of highways for the zoom level shown (#454).
    pub fn set_grain(&self, grain: Option<atlas_scene::ribbons::Grain>) {
        self.send(Msg::Grain(grain));
    }

    /// Focus on the selection, or on nothing (#536).
    pub fn set_focus(&self, ask: Option<crate::session::focus_links::FocusAsk>) {
        self.send(Msg::Focus(ask));
    }

    fn signal_stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.cancel
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .store(true, Ordering::Relaxed);
        self.send(Msg::Stop);
        self.tx = None;
    }

    /// Stops the session and waits up to `limit` for its thread. Returns
    /// whether it ended in time; the index thread ends on its own after
    /// the write batch in progress.
    pub fn shutdown(mut self, limit: Duration) -> bool {
        // Nothing asked for this repository reaches the next one (#457).
        scip::repository_closed();
        self.signal_stop();
        let Some(join) = self.join.take() else {
            return true;
        };
        let deadline = Instant::now() + limit;
        while !join.is_finished() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = join.join();
        true
    }
}

impl Drop for RepoSession {
    fn drop(&mut self) {
        self.signal_stop();
    }
}

/// The open repository as the main thread holds it: the session and the
/// updates not yet applied.
pub struct OpenRepo {
    pub session: RepoSession,
    rx: Receiver<RepoUpdate>,
    held: Option<RepoUpdate>,
    lens: LensId,
    /// The time window last passed on (#558).
    time_window: atlas_api::TimeWindow,
    theme: atlas_api::Theme,
    /// The grain of highways last passed on (#454).
    grain: Option<atlas_scene::ribbons::Grain>,
    /// The repository thread ended on its own (a panic): reported once.
    dead: bool,
    /// The last open's timing, for the status area.
    pub timing: Option<OpenTiming>,
    /// The last live run's timing, for diagnostics (#141).
    pub update_timing: Option<UpdateTiming>,
}

impl OpenRepo {
    /// Opens `root` (canonical) with the receiving end made here.
    pub fn open(root: PathBuf, options: RepoOptions, wake: Waker) -> std::io::Result<OpenRepo> {
        let (tx, rx) = mpsc::channel();
        let lens = options.lens;
        let theme = options.theme;
        let session = RepoSession::open(root, options, tx, wake)?;
        Ok(OpenRepo {
            session,
            rx,
            held: None,
            lens,
            time_window: atlas_api::TimeWindow::default(),
            theme,
            grain: None,
            dead: false,
            timing: None,
            update_timing: None,
        })
    }

    /// Passes the theme on when it changed.
    pub fn set_theme(&mut self, theme: atlas_api::Theme) {
        if theme != self.theme {
            self.theme = theme;
            self.session.set_theme(theme);
        }
    }

    /// Passes the lens on when it changed.
    pub fn set_lens(&mut self, lens: LensId) {
        if lens != self.lens {
            self.lens = lens;
            self.session.set_lens(lens);
        }
    }

    /// Passes the time window on when it changed (#558).
    pub fn set_time_window(&mut self, window: atlas_api::TimeWindow) {
        if window != self.time_window {
            self.time_window = window;
            self.session.set_time_window(window);
        }
    }

    /// The highway grain last passed on (#454).
    #[must_use]
    pub fn grain(&self) -> Option<atlas_scene::ribbons::Grain> {
        self.grain
    }

    /// Passes the zoom level's highway grain on when it changed (#454).
    pub fn set_grain(&mut self, grain: Option<atlas_scene::ribbons::Grain>) {
        if grain != self.grain {
            self.grain = grain;
            self.session.set_grain(grain);
        }
    }

    /// Hands waiting updates to `apply` in order, at most
    /// [`FRAME_BUDGET_BYTES`] of scene data (and always at least one
    /// batch). Never blocks. Returns whether anything was applied.
    pub fn drain(&mut self, mut apply: impl FnMut(RepoUpdate)) -> bool {
        let mut used = 0usize;
        let mut any = false;
        loop {
            let next = match self.held.take() {
                Some(u) => u,
                None => match self.rx.try_recv() {
                    Ok(u) => u,
                    Err(TryRecvError::Empty) => return any,
                    Err(TryRecvError::Disconnected) => {
                        // The session holds a sender until it is dropped, so
                        // only a thread that died gets here.
                        if !self.dead {
                            self.dead = true;
                            apply(RepoUpdate::Index(IndexState {
                                phase: atlas_api::IndexPhase::Error,
                                error: Some(atlas_api::IndexError {
                                    message: "the repository thread stopped unexpectedly".into(),
                                    log_path: None,
                                }),
                                ..IndexState::default()
                            }));
                            return true;
                        }
                        return any;
                    }
                },
            };
            let bytes = next.scene_bytes();
            if used > 0 && used + bytes > FRAME_BUDGET_BYTES {
                self.held = Some(next);
                return any;
            }
            used += bytes;
            if let RepoUpdate::Ready { timing, .. } = &next {
                self.timing = Some(timing.clone());
            }
            // Its scene diff came before it and is applied by now.
            let live_run = match &next {
                RepoUpdate::Changed(c) => Some((c.timing, c.sent)),
                _ => None,
            };
            apply(next);
            if let Some((mut timing, sent)) = live_run {
                timing.apply_ms = Some(sent.elapsed().as_secs_f64() * 1e3);
                eprintln!("{}", timing.line());
                self.update_timing = Some(timing);
            }
            any = true;
        }
    }

    /// Updates are waiting that the budget held back: the frame loop must
    /// come back for them.
    #[must_use]
    pub fn backlog(&self) -> bool {
        self.held.is_some()
    }
}
