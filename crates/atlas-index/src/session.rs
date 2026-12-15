//! A repository kept current while it is open (SDD 18.2, 18.6, story #82).
//!
//! [`IndexSession::open`] takes the writer lock of the repository's index,
//! runs the cold index when there is no usable one, brings the store up to
//! the tree on disk, loads the in-memory graph and starts the file watcher.
//! From then on each watcher batch is one incremental update: the store is
//! written, the change is applied to the graph under its write lock (held
//! only for [`Graph::apply`]) and a [`IndexEvent::Changed`] goes out, then
//! [`IndexEvent::Updated`], which ends every update that did not fail.
//!
//! Threads (SDD 18.6): the watcher's thread is the I/O thread; it owns the
//! store through a mutex that only updates and the history walk take. When
//! `HEAD` moves, first-commit times are read again on a background thread
//! and stored when done, followed by `OrderReady`. Readers of the graph
//! never wait for an update, only for an apply.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use atlas_core::{AtlasError, Result};
use atlas_graph::session::{IndexState, Role, Session};
use atlas_graph::{Graph, Load, Store};
use atlas_walk::{ChangeBatch, WalkOptions, WalkRules, WatchError, WatchMode, Watcher};

use crate::change::GraphChange;
use crate::events::IndexEvent;
use crate::history::{BlameMode, HistoryEvent, HistoryOptions, index_history};
use crate::links_update::{LinkChange, LinkOutcome, LinkState, LinkUpdateStats, STEP_MAX_FILES};
use crate::update::{UpdateStats, Updater};
use crate::{IndexOptions, index_cold};

/// Called after each link update and each background step (story #306),
/// on the thread that ran it: the watcher's for an update (after the graph
/// has the new edges, before `Changed`), the background pass's for a step.
pub type LinkListener = Arc<dyn Fn(&LinkChange) + Send + Sync>;

/// Told how the git history run goes (story #443), on the thread that runs
/// it: `Started`, `Progress`, `BlameProgress`, then `Finished` or `Failed`.
/// A run cancelled by shutdown or by a newer `HEAD` says nothing.
pub type HistoryListener = Arc<dyn Fn(&HistoryEvent) + Send + Sync>;

/// How to open a session.
#[derive(Clone)]
pub struct SessionOptions {
    /// The repository folder.
    pub root: PathBuf,
    /// Parse and history workers; 0 means the core count minus one.
    pub threads: usize,
    /// The cache root holding one folder per repository; `None` reads it
    /// from the environment (`ATLAS_CACHE_DIR`, else the OS cache folder).
    pub cache_root: Option<PathBuf>,
    /// Use the parse cache (SDD 18.2). Off only to measure.
    pub parse_cache: bool,
    /// Start the file watcher. Off when the caller feeds batches itself
    /// through [`IndexSession::apply_batch`] (tests, tools).
    pub watch: bool,
    /// Keep edges, edge sites and the name index current (story #306):
    /// files are parsed with references, each update re-resolves the files
    /// it touched and their referrers, and the in-memory graph holds the
    /// edges. Off by default.
    pub links: bool,
    /// Told which files' edges changed, when `links` is on.
    pub on_links: Option<LinkListener>,
    /// Compare every resolve on the kept resolver state with one on a
    /// state built afresh, and fail the update on a difference (story
    /// #410). Costs a full build per update; for tests. Off unless
    /// `ATLAS_LINK_CHECK=1`.
    pub link_check: bool,
    /// Store the git history (commit counts, last change, author counts,
    /// changes-with edges) and then blame, in the background (story #443).
    /// Starts once the links are written, never holds up opening or saves,
    /// and starts again when `HEAD` moves. Off by default.
    pub history: bool,
    /// Told how the history run goes, when `history` is on.
    pub on_history: Option<HistoryListener>,
}

impl std::fmt::Debug for SessionOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionOptions")
            .field("root", &self.root)
            .field("threads", &self.threads)
            .field("cache_root", &self.cache_root)
            .field("parse_cache", &self.parse_cache)
            .field("watch", &self.watch)
            .field("links", &self.links)
            .field("on_links", &self.on_links.as_ref().map(|_| "listener"))
            .field("link_check", &self.link_check)
            .field("history", &self.history)
            .field("on_history", &self.on_history.as_ref().map(|_| "listener"))
            .finish()
    }
}

impl SessionOptions {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        SessionOptions {
            root: root.into(),
            threads: 0,
            cache_root: None,
            parse_cache: true,
            watch: true,
            links: false,
            on_links: None,
            link_check: std::env::var("ATLAS_LINK_CHECK").as_deref() == Ok("1"),
            history: false,
            on_history: None,
        }
    }
}

type Events = Arc<dyn Fn(IndexEvent) + Send + Sync>;

struct Inner {
    /// Holds the writer lock and the store.
    session: Session,
    updater: Updater,
    /// A background link pass is running or about to start.
    link_worker: bool,
}

impl Inner {
    fn store(&mut self) -> Result<&mut Store> {
        self.session
            .current_mut()
            .ok_or_else(|| AtlasError::Store("the index is not open".into()))
    }
}

/// Everything the watcher callback and the history threads share.
struct Shared {
    inner: Mutex<Inner>,
    /// Apart from `inner`, so a reader holding the graph can ask for it.
    last: Mutex<UpdateStats>,
    /// Copy on write: an update clones the graph only while a reader holds
    /// a [`IndexSession::snapshot`] of it.
    graph: RwLock<Arc<Graph>>,
    events: Events,
    threads: usize,
    root: PathBuf,
    /// Set on shutdown: no new history walk starts.
    cancel: AtomicBool,
    /// The cancel flag of the newest history walk. A new `HEAD` sets the
    /// old walk's flag: its result is for a commit no longer checked out.
    walk_cancel: Mutex<Arc<AtomicBool>>,
    history: Mutex<Vec<JoinHandle<()>>>,
    /// Edges are kept current.
    links: bool,
    on_links: Option<LinkListener>,
    last_links: Mutex<LinkUpdateStats>,
    last_background: Mutex<LinkUpdateStats>,
    /// Callers waiting for the store (updates, `with_store`, history): the
    /// background link pass lets them go first.
    updates_waiting: std::sync::atomic::AtomicUsize,
    link_threads: Mutex<Vec<JoinHandle<()>>>,
    /// How long the last background measure held the store to write, ms.
    measure_lock_ms: Mutex<f64>,
    /// The index file, for the measure's read-only connection.
    index_file: PathBuf,
    /// The git history run is on (story #443).
    history_on: bool,
    on_history: Option<HistoryListener>,
    /// The cancel flag of the newest history run: a new `HEAD` or shutdown
    /// sets it.
    deep_cancel: Mutex<Arc<AtomicBool>>,
    /// Held by the history run that is going, so a newer run starts after it.
    deep_gate: Mutex<()>,
    /// History runs started so far (#538).
    deep_runs: std::sync::atomic::AtomicUsize,
}

/// How long each part of [`IndexSession::shutdown`] took (#270).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StopTimes {
    /// Stopping the watcher: its thread ends after the batch it is
    /// applying, if any.
    pub watcher: Duration,
    /// Waiting for history walks: one storing its times finishes first.
    pub history: Duration,
    /// Closing the store and releasing the writer lock.
    pub close: Duration,
}

/// An open repository whose index follows the files on disk.
pub struct IndexSession {
    shared: Arc<Shared>,
    watcher: Option<Watcher>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl IndexSession {
    /// Open `opts.root`: cold index if needed, catch up with the disk, load
    /// the graph, then watch. `events` gets every event, from the calling
    /// thread while opening and from the watcher and history threads after.
    /// Fails when another process holds the index.
    pub fn open(
        opts: &SessionOptions,
        events: Box<dyn Fn(IndexEvent) + Send + Sync>,
    ) -> Result<IndexSession> {
        let events: Events = Arc::from(events);
        let threads = atlas_parse::resolve_threads(opts.threads).map_err(AtlasError::Invalid)?;
        let root = opts
            .root
            .canonicalize()
            .map_err(|e| AtlasError::io_at(&opts.root, &e))?;
        let cache = match &opts.cache_root {
            Some(c) => c.clone(),
            None => atlas_graph::location::cache_root_from_env()?,
        };
        let dir = atlas_graph::location::repo_dir_for(&cache, &root)?;
        let mut session = Session::open(&dir)?;
        if session.role == Role::Reader {
            return Err(AtlasError::Invalid(
                "another Atlas process is writing this index".into(),
            ));
        }
        let cold = IndexOptions {
            threads,
            parse_cache: opts.parse_cache,
            refs: opts.links,
            ..IndexOptions::new(&root)
        };
        let never = AtomicBool::new(false);
        let forward = |e: IndexEvent| events(e);
        if session.state != IndexState::Current {
            let mut built = session.begin_rebuild()?;
            match index_cold(&cold, &mut built, &forward, &never) {
                Ok(_) => session.finish_rebuild(built)?,
                Err(e) => {
                    drop(built);
                    session.abandon_rebuild();
                    return Err(e);
                }
            }
        }
        let store = session
            .current_mut()
            .ok_or_else(|| AtlasError::Store("the index could not be opened".into()))?;
        let mut updater = Updater::load(&root, threads, opts.parse_cache, store)?;
        if opts.links {
            updater.link_state = Some(LinkState::new(
                &root,
                threads,
                opts.parse_cache,
                atlas_resolve::lang::all,
                opts.link_check,
            )?);
        }
        let mut graph = Graph::load(store, Load::Structure)?;
        if opts.links {
            graph.load_edges(store)?;
        }
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                session,
                updater,
                link_worker: false,
            }),
            last: Mutex::new(UpdateStats::default()),
            graph: RwLock::new(Arc::new(graph)),
            events,
            threads,
            root: root.clone(),
            cancel: AtomicBool::new(false),
            walk_cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
            history: Mutex::new(Vec::new()),
            links: opts.links,
            on_links: opts.on_links.clone(),
            last_links: Mutex::new(LinkUpdateStats::default()),
            last_background: Mutex::new(LinkUpdateStats::default()),
            updates_waiting: std::sync::atomic::AtomicUsize::new(0),
            link_threads: Mutex::new(Vec::new()),
            measure_lock_ms: Mutex::new(0.0),
            index_file: atlas_graph::location::index_path(&dir),
            history_on: opts.history,
            on_history: opts.on_history.clone(),
            deep_cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
            deep_gate: Mutex::new(()),
            deep_runs: std::sync::atomic::AtomicUsize::new(0),
        });
        // Dropping `this` on an error stops the watcher and any history
        // walk, so the writer lock is released.
        let mut this = IndexSession {
            shared,
            watcher: None,
        };
        // Watch first, then catch up: a save during the catch-up walk is
        // a batch that waits for it, never a lost change.
        if opts.watch {
            this.watcher = Some(start_watcher(&this.shared)?);
        }
        Shared::handle(
            &this.shared,
            &ChangeBatch {
                rescan: vec![atlas_core::RepoPath::root()],
                git_changed: true,
                ..ChangeBatch::default()
            },
        )?;
        // The catch-up is done and its link work queued: the history run
        // waits for the links, then reads the history in the background.
        // The catch-up of a git repository has already started it (its
        // `HEAD` is new to the session); a second run would cancel the
        // first, which may have stored the walk already, and then report
        // itself as Incremental (#538).
        if this.shared.deep_runs.load(Ordering::SeqCst) == 0 {
            Shared::start_deep_history(&this.shared);
        }
        Ok(this)
    }

    /// The in-memory graph (structure and metrics; symbols load on demand).
    /// Take the read lock for each frame; an update holds the write lock
    /// only while it applies a change.
    pub fn graph(&self) -> &RwLock<Arc<Graph>> {
        &self.shared.graph
    }

    /// The graph as it is now, shared and never changed (story #141). The
    /// next update copies the graph before it applies its change if this
    /// snapshot is still held, so a holder pays one copy per update at
    /// most and the session never holds two graphs for long.
    pub fn snapshot(&self) -> Arc<Graph> {
        Arc::clone(&self.shared.graph.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Apply one batch now, as the watcher does, and return what changed.
    pub fn apply_batch(&mut self, batch: ChangeBatch) -> Result<GraphChange> {
        Shared::handle(&self.shared, &batch)
    }

    /// What the last update did.
    pub fn last_stats(&self) -> UpdateStats {
        lock(&self.shared.last).clone()
    }

    /// What re-resolution did in the last update (story #306).
    pub fn last_link_stats(&self) -> LinkUpdateStats {
        lock(&self.shared.last_links).clone()
    }

    /// What the last step of the background link pass did.
    pub fn last_background_link_stats(&self) -> LinkUpdateStats {
        lock(&self.shared.last_background).clone()
    }

    /// Wait until the background link pass has nothing left to do: every
    /// file queued by an update or by opening is re-resolved and written.
    /// Returns at once when links are off.
    pub fn wait_for_links(&self) {
        loop {
            let pending: Vec<JoinHandle<()>> =
                std::mem::take(&mut *lock(&self.shared.link_threads));
            if pending.is_empty() {
                return;
            }
            for h in pending {
                let _ = h.join();
            }
        }
    }

    /// Measure again on a background thread (story #422): when the stored
    /// measures ([`crate::measure::KEYS`]) were computed from older links,
    /// the measures are computed on a snapshot of the graph with a
    /// read-only connection while updates go on, then written under the
    /// store, and the new values replace the old ones in the in-memory
    /// graph. `done` gets the run's summary, `None`
    /// when the measures were current already or the session is shutting
    /// down. The thread is joined by [`IndexSession::shutdown`] and by
    /// [`IndexSession::wait_for_links`]. Requires `links`; without it
    /// `done` gets `None`.
    pub fn measure_in_background(
        &self,
        done: impl FnOnce(Result<Option<crate::measure::MeasureSummary>>) + Send + 'static,
    ) {
        if !self.shared.links || self.shared.cancel.load(Ordering::Relaxed) {
            return done(Ok(None));
        }
        type Done = Box<dyn FnOnce(Result<Option<crate::measure::MeasureSummary>>) + Send>;
        let done: Arc<Mutex<Option<Done>>> = Arc::new(Mutex::new(Some(Box::new(done))));
        let shared = Arc::clone(&self.shared);
        let to_call = Arc::clone(&done);
        let spawned = std::thread::Builder::new()
            .name("atlas-measure".into())
            .spawn(move || {
                let r = shared.measure();
                if let Some(f) = lock(&to_call).take() {
                    f(r);
                }
            });
        match spawned {
            Ok(h) => {
                let mut threads = lock(&self.shared.link_threads);
                threads.retain(|t| !t.is_finished());
                threads.push(h);
            }
            Err(e) => {
                if let Some(f) = lock(&done).take() {
                    f(Err(AtlasError::Invalid(format!(
                        "could not start the measure thread: {e}"
                    ))));
                }
            }
        }
    }

    /// How long the last [`IndexSession::measure_in_background`] run held
    /// the store to write its result (updates waited meanwhile), ms; 0
    /// before any.
    pub fn last_measure_lock_ms(&self) -> f64 {
        *lock(&self.shared.measure_lock_ms)
    }

    /// Wait until every history walk started so far has stored its times.
    pub fn wait_for_history(&self) {
        loop {
            let pending: Vec<JoinHandle<()>> = std::mem::take(&mut *lock(&self.shared.history));
            if pending.is_empty() {
                return;
            }
            for h in pending {
                let _ = h.join();
            }
        }
    }

    /// Run `f` on the store, with updates held off meanwhile. Never call it
    /// while holding a lock on [`IndexSession::graph`]: an update holds the
    /// store while it waits for the graph's write lock.
    pub fn with_store<T>(&self, f: impl FnOnce(&Store) -> T) -> Result<T> {
        let mut inner = self.shared.lock_inner();
        Ok(f(inner.store()?))
    }

    /// Stop watching, stop a running history walk and release the index.
    /// Returns how long each part took.
    pub fn shutdown(mut self) -> StopTimes {
        let mut times = self.stop();
        let t = Instant::now();
        // The watcher and history threads have ended, so this is the last
        // reference to the store: dropping it closes the store and releases
        // the lock (the second `stop` in `Drop` finds nothing to do).
        drop(self);
        times.close = t.elapsed();
        times
    }

    fn stop(&mut self) -> StopTimes {
        // Cancel first: a history walk winds down while the watcher stops.
        self.shared.cancel.store(true, Ordering::Relaxed);
        lock(&self.shared.walk_cancel).store(true, Ordering::Relaxed);
        lock(&self.shared.deep_cancel).store(true, Ordering::Relaxed);
        let t = Instant::now();
        if let Some(w) = self.watcher.take() {
            w.stop();
        }
        // A batch that passed the cancel check just before it was set may
        // have swapped in a fresh walk flag: cancel that walk too.
        lock(&self.shared.walk_cancel).store(true, Ordering::Relaxed);
        lock(&self.shared.deep_cancel).store(true, Ordering::Relaxed);
        let watcher = t.elapsed();
        let t = Instant::now();
        let pending: Vec<JoinHandle<()>> = std::mem::take(&mut *lock(&self.shared.history));
        for h in pending {
            let _ = h.join();
        }
        let pending: Vec<JoinHandle<()>> = std::mem::take(&mut *lock(&self.shared.link_threads));
        for h in pending {
            let _ = h.join();
        }
        StopTimes {
            watcher,
            history: t.elapsed(),
            close: Duration::ZERO,
        }
    }
}

impl Drop for IndexSession {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl Shared {
    /// Take the store; the background link pass gives way to every caller
    /// waiting here between its chunks.
    fn lock_inner(&self) -> MutexGuard<'_, Inner> {
        self.updates_waiting.fetch_add(1, Ordering::SeqCst);
        let g = lock(&self.inner);
        self.updates_waiting.fetch_sub(1, Ordering::SeqCst);
        g
    }

    fn handle(this: &Arc<Shared>, batch: &ChangeBatch) -> Result<GraphChange> {
        let files = (batch.changed.len() + batch.removed.len() + batch.rescan.len()) as u64;
        (this.events)(IndexEvent::Updating { files });
        let outcome = {
            let mut inner = this.lock_inner();
            let inner = &mut *inner;
            let store = inner
                .session
                .current_mut()
                .ok_or_else(|| AtlasError::Store("the index is not open".into()))?;
            // A read lock while the update reads old values; the write lock
            // only for the apply.
            let mut outcome = {
                let g = this.graph.read().unwrap_or_else(|e| e.into_inner());
                inner.updater.update(store, &g, batch)?
            };
            let links = outcome.links.take();
            // The update is stored: queued link work must start even if the
            // graph cannot take the change below.
            let start = links.as_ref().is_some_and(|l| l.pending) && !inner.link_worker;
            if start {
                inner.link_worker = true;
            }
            let applied = (|| {
                let delta = match &links {
                    Some(l) => Some(edge_delta(store, &l.written)?),
                    None => None,
                };
                apply_or_reload(
                    &this.graph,
                    store,
                    &outcome.graph,
                    delta.as_ref(),
                    this.links,
                )
            })();
            *lock(&this.last) = outcome.stats.clone();
            (outcome, links, applied, start)
        };
        let (outcome, links, applied, start) = outcome;
        if start {
            Shared::start_links(this);
        }
        let changed = applied?;
        if let Some(l) = links {
            this.links_done(l, changed);
        }
        if outcome.head_moved {
            Shared::start_history(this);
            Shared::start_deep_history(this);
        }
        if !outcome.change.is_empty() {
            (this.events)(IndexEvent::Changed(outcome.change.clone()));
        }
        (this.events)(IndexEvent::Updated);
        Ok(outcome.change)
    }

    /// The body of [`IndexSession::measure_in_background`]. The measures
    /// are computed on a snapshot of the graph with a read-only connection,
    /// the store free meanwhile; only the write and the graph's update hold
    /// it. Links written meanwhile make the result stale: computed again,
    /// up to three times.
    fn measure(&self) -> Result<Option<crate::measure::MeasureSummary>> {
        let mut failed = None;
        for _ in 0..3 {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let (version, g) = {
                let mut inner = self.lock_inner();
                let store = inner.store()?;
                if crate::measure::is_current(store)? {
                    return Ok(None);
                }
                let g = Arc::clone(&self.graph.read().unwrap_or_else(|e| e.into_inner()));
                (crate::measure::links_version(store)?, g)
            };
            let reader = Store::open_read_only(&self.index_file)?;
            let (rows, mut summary) = crate::measure::measure_rows(&reader, &g, self.threads)?;
            // Shutting down: the rest is not waited for.
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let diff = rows.diff(&crate::measure::stored_measures(&reader)?);
            drop(reader);
            let change = measure_change(&g, rows.rows());
            drop(g);
            let mut inner = self.lock_inner();
            let held = Instant::now();
            let store = inner.store()?;
            if crate::measure::links_version(store)? != version {
                continue;
            }
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            // A node gone since the read fails the write, which is undone:
            // computed again; the last error is the one reported.
            summary.write_ms = match crate::measure::write_measure_diff(store, &diff, version) {
                Ok(ms) => ms,
                Err(e) => {
                    failed = Some(e);
                    continue;
                }
            };
            // Tests edges written or deleted (story #458): their sources'
            // rows as the store now holds them, so the graph keeps matching.
            let mut sources: Vec<atlas_core::NodeId> = diff
                .tests_set
                .iter()
                .map(|e| e.src)
                .chain(diff.tests_delete.iter().map(|&(src, _)| src))
                .collect();
            sources.sort_unstable();
            sources.dedup();
            let mut delta = atlas_graph::EdgeDelta::default();
            for f in sources {
                delta.files.push((f, store.file_edges_from(f)?));
            }
            let edges = (!delta.files.is_empty()).then_some(&delta);
            apply_or_reload(&self.graph, store, &change, edges, self.links)?;
            drop(inner);
            *lock(&self.measure_lock_ms) = held.elapsed().as_secs_f64() * 1e3;
            return Ok(Some(summary));
        }
        Err(failed.unwrap_or_else(|| {
            AtlasError::Invalid("the links kept changing while they were measured".into())
        }))
    }

    /// Record a link update and tell the listener.
    fn links_done(&self, l: LinkOutcome, changed: Vec<atlas_core::NodeId>) {
        if l.stats.background {
            *lock(&self.last_background) = l.stats.clone();
        } else {
            *lock(&self.last_links) = l.stats.clone();
        }
        if let Some(f) = &self.on_links {
            f(&LinkChange {
                files: changed,
                stats: l.stats,
            });
        }
    }

    /// Run the background link pass on a new thread until it has nothing
    /// left; each step holds the store for one batch of files.
    fn start_links(this: &Arc<Shared>) {
        let shared = Arc::clone(this);
        let spawned = std::thread::Builder::new()
            .name("atlas-links".into())
            .spawn(move || {
                loop {
                    // A save's update goes before the next step.
                    while shared.updates_waiting.load(Ordering::SeqCst) > 0
                        && !shared.cancel.load(Ordering::Relaxed)
                    {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    let done = {
                        let mut inner = lock(&shared.inner);
                        let inner = &mut *inner;
                        let stop = shared.cancel.load(Ordering::Relaxed);
                        let has_work = inner
                            .updater
                            .link_state
                            .as_ref()
                            .is_some_and(LinkState::has_work);
                        if stop || !has_work {
                            inner.link_worker = false;
                            return;
                        }
                        let Some(store) = inner.session.current_mut() else {
                            inner.link_worker = false;
                            return;
                        };
                        let Some(state) = inner.updater.link_state.as_mut() else {
                            inner.link_worker = false;
                            return;
                        };
                        let waiting = || {
                            shared.updates_waiting.load(Ordering::SeqCst) > 0
                                || shared.cancel.load(Ordering::Relaxed)
                        };
                        let step =
                            state
                                .step(store, STEP_MAX_FILES, &waiting)
                                .and_then(|o| match o {
                                    Some(o) => {
                                        let delta = edge_delta(store, &o.written)?;
                                        let empty = atlas_graph::GraphChange::default();
                                        let changed = apply_or_reload(
                                            &shared.graph,
                                            store,
                                            &empty,
                                            Some(&delta),
                                            true,
                                        )?;
                                        Ok(Some((o, changed)))
                                    }
                                    None => Ok(None),
                                });
                        if step.is_err() {
                            inner.link_worker = false;
                        }
                        step
                    };
                    match done {
                        Ok(Some((o, changed))) => shared.links_done(o, changed),
                        Ok(None) => {}
                        Err(e) => return (shared.events)(IndexEvent::Failed(e)),
                    }
                }
            });
        match spawned {
            Ok(h) => {
                let mut threads = lock(&this.link_threads);
                threads.retain(|t| !t.is_finished());
                threads.push(h);
            }
            Err(_) => lock(&this.inner).link_worker = false,
        }
    }

    /// Store the git history and blame of the current `HEAD` on a new
    /// thread (story #443). The run has a store connection of its own, so
    /// saves go on while it reads and blames; it writes in batches, and what
    /// it stored reaches the in-memory graph when the history rows are
    /// written and again when it ends. A run for an older `HEAD` is
    /// cancelled and the new one starts after it has stopped.
    fn start_deep_history(this: &Arc<Shared>) {
        if !this.history_on || this.cancel.load(Ordering::Relaxed) {
            return;
        }
        this.deep_runs.fetch_add(1, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        let old = std::mem::replace(&mut *lock(&this.deep_cancel), Arc::clone(&cancel));
        old.store(true, Ordering::Relaxed);
        let shared = Arc::clone(this);
        let spawned = std::thread::Builder::new()
            .name("atlas-history-deep".into())
            .spawn(move || shared.run_deep_history(&cancel));
        if let Ok(h) = spawned {
            let mut hs = lock(&this.history);
            hs.retain(|t| !t.is_finished());
            hs.push(h);
        }
    }

    fn run_deep_history(&self, cancel: &Arc<AtomicBool>) {
        let _gate = lock(&self.deep_gate);
        let stop = || cancel.load(Ordering::Relaxed) || self.cancel.load(Ordering::Relaxed);
        // After the links: the walk and the blame use the cores the
        // resolver would need.
        while !stop() && lock(&self.inner).link_worker {
            std::thread::sleep(Duration::from_millis(20));
        }
        if stop() {
            return;
        }
        let say = |e: &HistoryEvent| {
            if let Some(f) = &self.on_history {
                f(e);
            }
        };
        let mut store = match Store::open(&self.index_file) {
            Ok(s) => s,
            Err(e) => return say(&HistoryEvent::Failed(e)),
        };
        let opts = HistoryOptions {
            threads: (self.threads / 2).max(1),
            blame: BlameMode::All,
        };
        // Once the graph could not take the history, the run is reported as
        // failed and nothing after it is.
        let broke = std::cell::Cell::new(false);
        let events = |e: HistoryEvent| {
            if broke.get() {
                return;
            }
            match &e {
                // The history rows and metrics are stored; blame follows.
                HistoryEvent::BlameProgress { done: 0, .. } | HistoryEvent::Finished(_) => {
                    if let Err(err) = self.refresh_history_metrics() {
                        broke.set(true);
                        return say(&HistoryEvent::Failed(err));
                    }
                }
                HistoryEvent::Failed(err) if crate::is_cancelled(err) => return,
                HistoryEvent::Failed(_) => {
                    let _ = self.refresh_history_metrics();
                }
                _ => {}
            }
            say(&e);
        };
        let _ = index_history(&self.root, &opts, &mut store, &events, cancel);
    }

    /// Bring the history metrics of the in-memory graph up to what the
    /// store holds.
    fn refresh_history_metrics(&self) -> Result<()> {
        use atlas_core::MetricKey;
        const KEYS: [MetricKey; 5] = [
            MetricKey::CommitCount,
            MetricKey::LastCommitTime,
            MetricKey::AuthorCount,
            MetricKey::BlameLines,
            MetricKey::TopAuthorLines,
        ];
        let reader = Store::open_read_only(&self.index_file)?;
        let mut rows = Vec::new();
        for key in KEYS {
            rows.extend(reader.metrics(key)?.into_iter().map(|(id, v)| (id, key, v)));
        }
        drop(reader);
        let mut inner = self.lock_inner();
        let store = inner.store()?;
        let change = {
            let g = self.graph.read().unwrap_or_else(|e| e.into_inner());
            metrics_change(&g, &KEYS, &rows)
        };
        apply_or_reload(&self.graph, store, &change, None, self.links)?;
        Ok(())
    }

    /// Read first-commit times for the current `HEAD` on a new thread.
    fn start_history(this: &Arc<Shared>) {
        if this.cancel.load(Ordering::Relaxed) {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let old = std::mem::replace(&mut *lock(&this.walk_cancel), Arc::clone(&cancel));
        old.store(true, Ordering::Relaxed);
        let shared = Arc::clone(this);
        let spawned = std::thread::Builder::new()
            .name("atlas-history".into())
            .spawn(move || {
                let repo = match atlas_git::open(&shared.root) {
                    Ok(Some(r)) => r,
                    _ => return (shared.events)(IndexEvent::OrderReady { complete: false }),
                };
                let r = atlas_git::first_commit_times_threads(
                    &repo,
                    (shared.threads / 2).max(1),
                    &|_| {},
                    &cancel,
                );
                let fc = match r {
                    Ok(fc) => fc,
                    // Superseded by a newer HEAD, or shutting down.
                    Err(_) if cancel.load(Ordering::Relaxed) => return,
                    Err(_) => return (shared.events)(IndexEvent::OrderReady { complete: false }),
                };
                let stored = {
                    let mut inner = shared.lock_inner();
                    let inner = &mut *inner;
                    let Some(store) = inner.session.current_mut() else {
                        return;
                    };
                    let g = shared.graph.read().unwrap_or_else(|e| e.into_inner());
                    let r = inner.updater.store_history(store, &g, &fc);
                    drop(g);
                    match r {
                        Ok(Some(change)) => {
                            apply_or_reload(&shared.graph, store, &change, None, shared.links)
                                .map(|_| true)
                        }
                        Ok(None) => Ok(false),
                        Err(e) => Err(e),
                    }
                };
                match stored {
                    Ok(true) => (shared.events)(IndexEvent::OrderReady {
                        complete: fc.complete,
                    }),
                    Ok(false) => {}
                    Err(e) => (shared.events)(IndexEvent::Failed(e)),
                }
            });
        if let Ok(h) = spawned {
            lock(&this.history).push(h);
        }
    }
}

/// The new outgoing file-grain edges of each file in `files` the store
/// still holds (story #306).
fn edge_delta(store: &Store, files: &[atlas_core::NodeId]) -> Result<atlas_graph::EdgeDelta> {
    let mut delta = atlas_graph::EdgeDelta::default();
    for &f in files {
        if store
            .node(f)?
            .is_some_and(|n| n.kind == atlas_core::NodeKind::File)
        {
            delta.files.push((f, store.file_edges_from(f)?));
        }
    }
    Ok(delta)
}

/// The measure metrics set or cleared on the structure nodes of `g` where
/// `rows` (a measure run's values) differ from what `g` holds. Symbols'
/// values stay in the store (the graph does not hold symbol metrics).
fn measure_change(
    g: &Graph,
    rows: &[(atlas_core::NodeId, atlas_core::MetricKey, f64)],
) -> atlas_graph::GraphChange {
    metrics_change(g, &crate::measure::KEYS, rows)
}

/// The same for any `keys` (the history metrics, story #443).
fn metrics_change(
    g: &Graph,
    keys: &[atlas_core::MetricKey],
    rows: &[(atlas_core::NodeId, atlas_core::MetricKey, f64)],
) -> atlas_graph::GraphChange {
    let mut change = atlas_graph::GraphChange::default();
    for &key in keys {
        let mut new: std::collections::HashMap<u32, f64> = std::collections::HashMap::new();
        for &(id, k, v) in rows {
            if k == key
                && let Some(ix) = g.ix(id)
                && ix & atlas_graph::memory::SYMBOL_BIT == 0
            {
                new.insert(ix, v);
            }
        }
        for ix in g.nodes() {
            let old = g.metric(key, ix);
            let now = new.remove(&ix);
            if old.map(f64::to_bits) != now.map(f64::to_bits) {
                change.metrics.push((g.id(ix), key, now));
            }
        }
        for (ix, v) in new {
            change.metrics.push((g.id(ix), key, Some(v)));
        }
    }
    change
}

/// The ids of every node `sources` have an edge to in `g`.
fn targets(g: &Graph, sources: &[atlas_core::NodeId], out: &mut Vec<atlas_core::NodeId>) {
    for &s in sources {
        if let Some(x) = g.ix(s) {
            for i in g.out.row(x) {
                out.push(g.id(g.out.target[i]));
            }
        }
    }
}

/// Apply `change` to the graph, then `edges` when given. The store already
/// holds both, so if the graph refuses one the graph is loaded again from
/// the store: the two never drift apart. Returns the files whose outgoing
/// or incoming edges changed: the sources in `edges`, and their old and new
/// targets (empty without `edges`).
fn apply_or_reload(
    graph: &RwLock<Arc<Graph>>,
    store: &Store,
    change: &atlas_graph::GraphChange,
    edges: Option<&atlas_graph::EdgeDelta>,
    links: bool,
) -> Result<Vec<atlas_core::NodeId>> {
    let nothing = change.removed.is_empty()
        && change.upserted.is_empty()
        && change.symbols.is_empty()
        && change.metrics.is_empty();
    if nothing && edges.is_none_or(|d| d.files.is_empty()) {
        return Ok(Vec::new());
    }
    // A snapshot is held: copy under the read lock, so readers never wait
    // for the copy (the store mutex keeps this the only writer).
    let copy = {
        let g = graph.read().unwrap_or_else(|e| e.into_inner());
        (Arc::strong_count(&g) > 1).then(|| Graph::clone(&g))
    };
    let mut g = graph.write().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = copy {
        *g = Arc::new(c);
    }
    let mut changed = Vec::new();
    if let Some(d) = edges {
        let sources: Vec<atlas_core::NodeId> = d.files.iter().map(|(f, _)| *f).collect();
        changed.extend(sources.iter().copied());
        targets(&g, &sources, &mut changed);
        changed.extend(d.files.iter().flat_map(|(_, l)| l.iter().map(|e| e.dst)));
    }
    let applied = {
        let gm = Arc::make_mut(&mut g);
        gm.apply(change).and_then(|()| match edges {
            Some(d) => gm.apply_edges(d),
            None => Ok(()),
        })
    };
    if applied.is_err() {
        let mut fresh = Graph::load(store, Load::Structure)?;
        if links {
            fresh.load_edges(store)?;
        }
        *g = Arc::new(fresh);
    }
    changed.sort_unstable();
    changed.dedup();
    Ok(changed)
}

/// Watch with the walk's own rules, `skip_dirs` included, so changes in
/// vendored folders are never reported. Falls back to polling when the OS
/// refuses more watches.
fn start_watcher(shared: &Arc<Shared>) -> Result<Watcher> {
    let wopts = WalkOptions::new(&shared.root);
    let (config, _) = atlas_walk::load_config(&shared.root);
    let rules = Arc::new(WalkRules::new(&shared.root, &wopts.skip_dirs, &config).0);
    let start = |mode| {
        let s = Arc::clone(shared);
        Watcher::start(&shared.root, Arc::clone(&rules), mode, move |b| {
            if let Err(e) = Shared::handle(&s, &b) {
                // `Updated` still ends the update `Updating` started.
                (s.events)(IndexEvent::Failed(e));
                (s.events)(IndexEvent::Updated);
            }
        })
    };
    match start(WatchMode::Native) {
        Ok(w) => Ok(w),
        Err(WatchError::LimitReached) => start(WatchMode::Poll(atlas_walk::watch::POLL_INTERVAL))
            .map_err(|e| AtlasError::Invalid(e.to_string())),
        Err(e) => Err(AtlasError::Invalid(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> bool {
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        Command::new("git")
            .current_dir(dir)
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", null)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Author A")
            .env("GIT_AUTHOR_EMAIL", "a@example.invalid")
            .env("GIT_COMMITTER_NAME", "Author A")
            .env("GIT_COMMITTER_EMAIL", "a@example.invalid")
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// Opening a git repository starts one history run, not one from the
    /// catch-up and another from `open` that cancels it (#538).
    #[test]
    fn open_starts_one_history_run() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), "fn a() {}\n").unwrap();
        if !(git(&root, &["init", "-q"])
            && git(&root, &["add", "-A"])
            && git(&root, &["commit", "-q", "-m", "a"]))
        {
            eprintln!("skipped: the git binary is not available");
            return;
        }
        let opts = SessionOptions {
            threads: 2,
            cache_root: Some(tmp.path().join("cache")),
            watch: false,
            history: true,
            ..SessionOptions::new(&root)
        };
        let s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
        assert_eq!(s.shared.deep_runs.load(Ordering::SeqCst), 1);
        s.wait_for_history();
        s.shutdown();
    }
}
