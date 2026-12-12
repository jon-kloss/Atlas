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
use crate::update::{UpdateStats, Updater};
use crate::{IndexOptions, index_cold};

/// How to open a session.
#[derive(Clone, Debug)]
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
}

impl SessionOptions {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        SessionOptions {
            root: root.into(),
            threads: 0,
            cache_root: None,
            parse_cache: true,
            watch: true,
        }
    }
}

type Events = Arc<dyn Fn(IndexEvent) + Send + Sync>;

struct Inner {
    /// Holds the writer lock and the store.
    session: Session,
    updater: Updater,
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
        let updater = Updater::load(&root, threads, opts.parse_cache, store)?;
        let graph = Graph::load(store, Load::Structure)?;
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner { session, updater }),
            last: Mutex::new(UpdateStats::default()),
            graph: RwLock::new(Arc::new(graph)),
            events,
            threads,
            root: root.clone(),
            cancel: AtomicBool::new(false),
            walk_cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
            history: Mutex::new(Vec::new()),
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
        let mut inner = lock(&self.shared.inner);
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
        let t = Instant::now();
        if let Some(w) = self.watcher.take() {
            w.stop();
        }
        // A batch that passed the cancel check just before it was set may
        // have swapped in a fresh walk flag: cancel that walk too.
        lock(&self.shared.walk_cancel).store(true, Ordering::Relaxed);
        let watcher = t.elapsed();
        let t = Instant::now();
        let pending: Vec<JoinHandle<()>> = std::mem::take(&mut *lock(&self.shared.history));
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
    fn handle(this: &Arc<Shared>, batch: &ChangeBatch) -> Result<GraphChange> {
        let files = (batch.changed.len() + batch.removed.len() + batch.rescan.len()) as u64;
        (this.events)(IndexEvent::Updating { files });
        let outcome = {
            let mut inner = lock(&this.inner);
            let inner = &mut *inner;
            let store = inner
                .session
                .current_mut()
                .ok_or_else(|| AtlasError::Store("the index is not open".into()))?;
            // A read lock while the update reads old values; the write lock
            // only for the apply.
            let outcome = {
                let g = this.graph.read().unwrap_or_else(|e| e.into_inner());
                inner.updater.update(store, &g, batch)?
            };
            apply_or_reload(&this.graph, store, &outcome.graph)?;
            *lock(&this.last) = outcome.stats.clone();
            outcome
        };
        if outcome.head_moved {
            Shared::start_history(this);
        }
        if !outcome.change.is_empty() {
            (this.events)(IndexEvent::Changed(outcome.change.clone()));
        }
        (this.events)(IndexEvent::Updated);
        Ok(outcome.change)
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
                    let mut inner = lock(&shared.inner);
                    let inner = &mut *inner;
                    let Some(store) = inner.session.current_mut() else {
                        return;
                    };
                    let g = shared.graph.read().unwrap_or_else(|e| e.into_inner());
                    let r = inner.updater.store_history(store, &g, &fc);
                    drop(g);
                    match r {
                        Ok(Some(change)) => {
                            apply_or_reload(&shared.graph, store, &change).map(|()| true)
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

/// Apply `change` to the graph. The store already holds it, so if the graph
/// refuses it the graph is loaded again from the store: the two never
/// drift apart.
fn apply_or_reload(
    graph: &RwLock<Arc<Graph>>,
    store: &Store,
    change: &atlas_graph::GraphChange,
) -> Result<()> {
    if change.removed.is_empty()
        && change.upserted.is_empty()
        && change.symbols.is_empty()
        && change.metrics.is_empty()
    {
        return Ok(());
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
    if Arc::make_mut(&mut g).apply(change).is_err() {
        *g = Arc::new(Graph::load(store, Load::Structure)?);
    }
    Ok(())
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
