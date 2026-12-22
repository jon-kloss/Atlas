//! The file watcher (SDD 18.2): changes under the repository root, collected
//! in fixed 50 ms windows, filtered by the same rules as the walk, with a
//! separate signal when `HEAD` or a ref moves.
//!
//! Layers, so that the timing logic can be tested without a file system:
//!
//! * [`Window`] and [`Filter`] are pure: raw events in, one [`ChangeBatch`] out.
//!   What is on disk is asked through a [`Probe`].
//! * [`run_loop`] is the batching loop over a [`Feed`] and a [`Clock`]; tests
//!   inject both.
//! * [`Watcher`] ties a `notify` backend, a channel and a thread together.
//!
//! Meaning of a batch: `changed` files exist now (created or modified);
//! `removed` paths are gone now, and anything under one is gone with it;
//! `rescan` folders must be walked again, and cover everything under them,
//! additions and removals both (`RepoPath::root()` means everything, after an
//! overflow or a backend error). Entries under a `rescan` folder are not
//! repeated in `changed` or `removed`.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use atlas_core::RepoPath;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify::event::{CreateKind, ModifyKind, RemoveKind, RenameMode};
use notify::{Config, EventKind, PollWatcher, RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::rules::WalkRules;

/// The repository's Atlas settings, relative to the root.
const CONFIG_PATH: &str = ".atlas/atlas.toml";

// Native event spelling can differ from lookup spelling. Only broaden
// the rescan signal on platforms with case-insensitive volumes. Keep
// every actual path (including manifest and query names) untouched.
fn project_path(rel: &Path, fixed: &str, descendants: bool) -> bool {
    let mut components = rel.iter();
    for expected in Path::new(fixed).iter() {
        let Some(actual) = components.next() else {
            return false;
        };
        let matches = if cfg!(any(windows, target_os = "macos")) {
            actual.eq_ignore_ascii_case(expected)
        } else {
            actual == expected
        };
        if !matches {
            return false;
        }
    }
    descendants || components.next().is_none()
}

/// Changes are collected for this long after the first one (SDD 18.2).
pub const BATCH_WINDOW: Duration = Duration::from_millis(50);

/// Poll interval when the OS refuses more watches (story #70 assumption).
pub const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// How to watch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchMode {
    /// The operating system's change notifications.
    Native,
    /// Compare the tree every interval; the fallback when `Native` hits the
    /// OS watch limit.
    Poll(Duration),
}

/// Something the watcher could not do. The caller shows it and may restart
/// in [`WatchMode::Poll`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchProblem {
    /// The OS refused more watches (inotify limit on Linux).
    LimitReached,
    /// Any other backend error, as text.
    Backend(String),
}

/// One batch of changes, paths relative to the root, each list sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangeBatch {
    pub changed: Vec<RepoPath>,
    pub removed: Vec<RepoPath>,
    pub rescan: Vec<RepoPath>,
    /// `HEAD`, `refs/**` or `packed-refs` changed.
    pub git_changed: bool,
    pub problems: Vec<WatchProblem>,
}

impl ChangeBatch {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
            && self.removed.is_empty()
            && self.rescan.is_empty()
            && !self.git_changed
            && self.problems.is_empty()
    }
}

/// Why a watcher did not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchError {
    /// The OS refused more watches; try [`WatchMode::Poll`].
    LimitReached,
    Backend(String),
}

impl fmt::Display for WatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WatchError::LimitReached => {
                f.write_str("the operating system's watch limit was reached")
            }
            WatchError::Backend(m) => write!(f, "watcher: {m}"),
        }
    }
}

impl std::error::Error for WatchError {}

fn problem_of(e: &notify::Error) -> WatchProblem {
    match e.kind {
        notify::ErrorKind::MaxFilesWatch => WatchProblem::LimitReached,
        _ => WatchProblem::Backend(e.to_string()),
    }
}

// ---------------------------------------------------------------- raw input

/// What the batching loop receives.
#[derive(Debug)]
pub enum Raw {
    Event(notify::Event),
    Error(notify::Error),
    Stop,
}

/// What exists at a path right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// A file, or a symlink (the walk lists symlinks as files).
    File,
    Dir,
}

/// Asks the file system what is there. Injected so tests need no disk.
pub trait Probe {
    fn entry(&self, abs: &Path) -> Option<Entry>;
}

/// The real file system, not following symlinks.
pub struct DiskProbe;

impl Probe for DiskProbe {
    fn entry(&self, abs: &Path) -> Option<Entry> {
        let m = std::fs::symlink_metadata(abs).ok()?;
        Some(if m.is_dir() { Entry::Dir } else { Entry::File })
    }
}

// ------------------------------------------------------------------ filter

/// Decides what is left out: the walk's [`WalkRules`], the `.gitignore` files
/// (each applying to its own folder, as in the walk), and `.git`.
pub struct Filter {
    rules: Arc<WalkRules>,
    /// The root as given and as the OS reports it (they differ on macOS).
    roots: Vec<PathBuf>,
    /// Real git folders to look at for `HEAD`, `refs/**`, `packed-refs`.
    git_dirs: Vec<PathBuf>,
    /// Folder (absolute) to its `.gitignore`, `None` if it has none.
    ignores: HashMap<PathBuf, Option<Gitignore>>,
    /// Whether "created, then gone" inside a window can be taken to mean a
    /// file that never mattered. macOS FSEvents keeps old flags on later
    /// events (a file created minutes ago and removed now reports both), so
    /// there a gone path is always reported removed; a removal of a path the
    /// index never had is harmless.
    pub trust_create: bool,
}

/// Where an absolute path sits.
enum Place {
    Repo(PathBuf),
    GitSignal,
    Ignored,
}

impl Filter {
    pub fn new(root: &Path, rules: Arc<WalkRules>) -> Self {
        let mut roots = Vec::new();
        if let Ok(c) = std::fs::canonicalize(root) {
            roots.push(c);
        }
        if !roots.iter().any(|r| r == root) {
            roots.push(root.to_path_buf());
        }
        let mut f = Filter {
            rules,
            roots,
            git_dirs: Vec::new(),
            ignores: HashMap::new(),
            trust_create: !cfg!(target_os = "macos"),
        };
        f.git_dirs = f.find_git_dirs();
        f
    }

    /// The real git folders: `<root>/.git`, or where a `.git` file points
    /// (linked worktree, submodule), plus the common folder of a worktree.
    fn find_git_dirs(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for r in self.roots.iter().take(1) {
            let dot = r.join(".git");
            match std::fs::symlink_metadata(&dot) {
                Ok(m) if m.is_dir() => out.push(dot),
                Ok(_) => {
                    if let Some(gd) = read_gitdir_file(&dot, r) {
                        if let Some(common) = read_commondir(&gd) {
                            out.push(common);
                        }
                        out.push(gd);
                    }
                }
                Err(_) => {}
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Git folders outside the root that must be watched, with whether to
    /// watch them recursively.
    fn extra_watches(&self) -> Vec<(PathBuf, RecursiveMode)> {
        let mut v = Vec::new();
        for g in &self.git_dirs {
            if self.roots.iter().any(|r| g.starts_with(r)) {
                continue;
            }
            // HEAD and packed-refs sit directly in the folder; refs below it.
            v.push((g.clone(), RecursiveMode::NonRecursive));
            let refs = g.join("refs");
            if refs.is_dir() {
                v.push((refs, RecursiveMode::Recursive));
            }
        }
        v
    }

    fn place(&self, abs: &Path) -> Place {
        // Deepest folder first: a worktree's own folder lies under the common one.
        let mut gits: Vec<&PathBuf> = self.git_dirs.iter().collect();
        gits.sort_by_key(|g| std::cmp::Reverse(g.components().count()));
        for g in gits {
            if let Ok(rel) = abs.strip_prefix(g) {
                return if is_git_signal(rel) {
                    Place::GitSignal
                } else {
                    Place::Ignored
                };
            }
        }
        for r in &self.roots {
            if let Ok(rel) = abs.strip_prefix(r) {
                // `.git` that is a file or an unknown layout: never content.
                if rel
                    .components()
                    .next()
                    .is_some_and(|c| c.as_os_str() == ".git")
                {
                    return if is_git_signal(rel.strip_prefix(".git").unwrap_or(rel)) {
                        Place::GitSignal
                    } else {
                        Place::Ignored
                    };
                }
                return Place::Repo(rel.to_path_buf());
            }
        }
        Place::Ignored
    }

    /// Forget the cached `.gitignore` of the folder holding `rel`.
    fn invalidate(&mut self, rel: &Path) {
        if is_ignore_file(rel) {
            let dir = rel.parent().unwrap_or(Path::new(""));
            for r in &self.roots {
                self.ignores.remove(&r.join(dir));
            }
        }
    }

    fn gitignore(&mut self, dir_abs: &Path) -> Option<&Gitignore> {
        if !self.ignores.contains_key(dir_abs) {
            // The walk honours both; `.ignore` wins where they disagree.
            let mut b = GitignoreBuilder::new(dir_abs);
            let mut any = false;
            for name in [".gitignore", ".ignore"] {
                let file = dir_abs.join(name);
                if file.is_file() {
                    b.add(&file);
                    any = true;
                }
            }
            let gi = if any { b.build().ok() } else { None };
            self.ignores.insert(dir_abs.to_path_buf(), gi);
        }
        self.ignores.get(dir_abs).and_then(|g| g.as_ref())
    }

    /// True if `rel` (a file or folder under the root) is left out: it or a
    /// parent is pruned by the walk rules or excluded by a `.gitignore`.
    fn is_excluded(&mut self, rel: &Path, is_dir: bool) -> bool {
        let comps: Vec<_> = rel.components().collect();
        let root = self.roots[0].clone();
        let mut prefix = PathBuf::new();
        for (i, c) in comps.iter().enumerate() {
            prefix.push(c);
            let dir = i + 1 < comps.len() || is_dir;
            if self.rules.is_pruned(&prefix, dir) {
                return true;
            }
            // Deepest folder's `.gitignore` first; a whitelist ends the search.
            let mut anc = prefix.parent().map(Path::to_path_buf);
            while let Some(a) = anc {
                let a_abs = root.join(&a);
                if let Some(gi) = self.gitignore(&a_abs) {
                    let m = gi.matched(root.join(&prefix), dir);
                    if m.is_ignore() {
                        return true;
                    }
                    if m.is_whitelist() {
                        break;
                    }
                }
                anc = if a.as_os_str().is_empty() {
                    None
                } else {
                    Some(a.parent().map(Path::to_path_buf).unwrap_or_default())
                };
            }
        }
        false
    }
}

fn is_ignore_file(rel: &Path) -> bool {
    rel.file_name()
        .is_some_and(|n| n == ".gitignore" || n == ".ignore")
}

fn is_git_signal(rel_in_git: &Path) -> bool {
    let mut it = rel_in_git.components();
    match it.next() {
        Some(c) if c.as_os_str() == "refs" => {
            it.next().is_some() && !rel_in_git.to_string_lossy().ends_with(".lock")
        }
        Some(c)
            if (c.as_os_str() == "HEAD" || c.as_os_str() == "packed-refs")
                && it.next().is_none() =>
        {
            true
        }
        _ => false,
    }
}

fn read_gitdir_file(file: &Path, base: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(file).ok()?;
    let rest = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    let p = Path::new(rest);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    };
    std::fs::canonicalize(abs).ok()
}

fn read_commondir(gitdir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    let p = Path::new(text.lines().next()?.trim());
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        gitdir.join(p)
    };
    std::fs::canonicalize(abs).ok()
}

// ------------------------------------------------------------------ window

#[derive(Default)]
struct Touch {
    /// The first event for this path in the window was a creation.
    first_create: bool,
    /// A creation or rename involved it: a folder needs a re-walk.
    structural: bool,
    /// The event said it was a folder (all there is to go on once it is gone).
    dir_hint: bool,
}

/// Events collected inside one window.
#[derive(Default)]
pub struct Window {
    touched: HashMap<PathBuf, Touch>,
    /// Windows notify sends adjacent From and To callbacks, one path each.
    rename_from: Option<PathBuf>,
    git: bool,
    root_rescan: bool,
    problems: Vec<WatchProblem>,
    any: bool,
}

impl Window {
    pub fn is_empty(&self) -> bool {
        !self.any
    }

    pub fn push(&mut self, raw: Raw, filter: &Filter) {
        match raw {
            Raw::Stop => {}
            Raw::Error(e) => {
                self.any = true;
                let p = problem_of(&e);
                // An error about one path is reported, not a reason to re-walk
                // a whole repository every poll.
                self.root_rescan |= p == WatchProblem::LimitReached
                    || matches!(e.kind, notify::ErrorKind::Generic(_) if e.paths.is_empty());
                if !self.problems.contains(&p) {
                    self.problems.push(p);
                }
            }
            Raw::Event(ev) => self.push_event(ev, filter),
        }
    }

    fn push_event(&mut self, ev: notify::Event, filter: &Filter) {
        if ev.need_rescan() {
            self.any = true;
            self.root_rescan = true;
            return;
        }
        let (create, structural, dir_hint) = match ev.kind {
            EventKind::Access(_) => return,
            EventKind::Create(k) => (true, true, k == CreateKind::Folder),
            EventKind::Modify(ModifyKind::Name(_)) => (false, true, false),
            EventKind::Modify(_) | EventKind::Any | EventKind::Other => (false, false, false),
            EventKind::Remove(k) => (false, false, k == RemoveKind::Folder),
        };
        let rename = |mode| cfg!(windows) && ev.kind == EventKind::Modify(ModifyKind::Name(mode));
        if rename(RenameMode::To) {
            // Even a destination outside the filter completes the pair.
            self.rename_from = None;
        }
        for abs in &ev.paths {
            match filter.place(abs) {
                Place::Ignored => {}
                Place::GitSignal => {
                    self.git = true;
                    self.any = true;
                }
                Place::Repo(rel) => {
                    self.any = true;
                    // Windows can report a moved-out directory as an
                    // untyped removal, with no child events.
                    let structural = structural
                        || (matches!(ev.kind, EventKind::Remove(_))
                            && project_path(&rel, ".atlas", false));
                    if rename(RenameMode::From) {
                        self.rename_from = Some(rel.clone());
                    }
                    match self.touched.get_mut(&rel) {
                        Some(t) => {
                            t.structural |= structural;
                            t.dir_hint |= dir_hint;
                        }
                        None => {
                            self.touched.insert(
                                rel,
                                Touch {
                                    first_create: create,
                                    structural,
                                    dir_hint,
                                },
                            );
                        }
                    }
                }
            }
        }
    }

    /// Turn the window into a batch, asking `probe` what exists now. Returns
    /// `None` if nothing is left to report after filtering.
    pub fn finish(self, filter: &mut Filter, probe: &dyn Probe) -> Option<ChangeBatch> {
        let root = filter.roots[0].clone();
        // `.gitignore` files first, so the rest of the batch sees them anew.
        for rel in self.touched.keys() {
            filter.invalidate(rel);
        }
        let mut b = ChangeBatch {
            git_changed: self.git,
            problems: self.problems,
            ..ChangeBatch::default()
        };
        // Resolve a project change through the guarded reader. Probing
        // individual paths could follow a newly substituted parent link.
        let reload = self.touched.iter().any(|(rel, touch)| {
            project_path(rel, CONFIG_PATH, false)
                || ((touch.structural || touch.dir_hint) && project_path(rel, ".atlas", false))
        });
        if reload {
            filter.rules = Arc::new(filter.rules.reloaded());
        }
        if self.root_rescan
            || reload
            || self
                .touched
                .keys()
                .any(|rel| project_path(rel, ".atlas/adapters", true))
        {
            b.rescan = vec![RepoPath::root()];
            return Some(b);
        }
        let mut changed = BTreeSet::new();
        let mut removed = BTreeSet::new();
        let mut rescan = BTreeSet::new();
        // A changed ignore file changes what the walk would list there.
        for rel in self.touched.keys().filter(|r| is_ignore_file(r)) {
            let dir = rel.parent().unwrap_or(Path::new(""));
            if let Ok(rp) = RepoPath::from_rel_os(dir)
                && (rp.is_root() || !filter.is_excluded(dir, true))
            {
                rescan.insert(rp);
            }
        }
        let mut paths: Vec<_> = self.touched.into_iter().collect();
        paths.sort_by(|a, b| a.0.cmp(&b.0));
        for (rel, t) in paths {
            let Ok(rp) = RepoPath::from_rel_os(&rel) else {
                continue;
            };
            if rp.is_root() {
                continue;
            }
            match probe.entry(&root.join(&rel)) {
                Some(Entry::File) => {
                    if !filter.is_excluded(&rel, false) {
                        changed.insert(rp);
                    }
                }
                Some(Entry::Dir) => {
                    if t.structural && !filter.is_excluded(&rel, true) {
                        rescan.insert(rp);
                    }
                }
                None => {
                    // Created and gone again inside the window: nothing.
                    if !(t.first_create && filter.trust_create)
                        && !filter.is_excluded(&rel, t.dir_hint)
                    {
                        if self.rename_from.as_ref() == Some(&rel) {
                            // The window closed between From and To. Reconcile
                            // the folder now so a same-folder rename can match
                            // by content before the old id is discarded.
                            rescan.insert(rp.parent().unwrap_or_default());
                        } else {
                            removed.insert(rp);
                        }
                    }
                }
            }
        }
        // A folder to re-walk covers what is under it, and under a folder
        // already listed.
        let all: Vec<RepoPath> = rescan.iter().cloned().collect();
        let covered = |p: &RepoPath, strict: bool| {
            all.iter().any(|r| p.starts_with(r) && (!strict || p != r))
        };
        b.rescan = all.iter().filter(|p| !covered(p, true)).cloned().collect();
        b.changed = changed.into_iter().filter(|p| !covered(p, false)).collect();
        b.removed = removed.into_iter().filter(|p| !covered(p, false)).collect();
        if b.is_empty() { None } else { Some(b) }
    }
}

// ------------------------------------------------------------ batching loop

/// Time, injectable.
pub trait Clock {
    fn now(&mut self) -> Instant;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&mut self) -> Instant {
        Instant::now()
    }
}

/// Where raw events come from, injectable.
pub trait Feed {
    /// Block until an event arrives; `None` when the source is closed.
    fn recv(&mut self) -> Option<Raw>;
    /// Wait at most `d`.
    fn recv_timeout(&mut self, d: Duration) -> Result<Raw, RecvTimeoutError>;
}

impl Feed for mpsc::Receiver<Raw> {
    fn recv(&mut self) -> Option<Raw> {
        mpsc::Receiver::recv(self).ok()
    }
    fn recv_timeout(&mut self, d: Duration) -> Result<Raw, RecvTimeoutError> {
        mpsc::Receiver::recv_timeout(self, d)
    }
}

/// The poll fallback can miss replacements with equal or older mtimes.
/// Keep the extra content check on the same loop and the same batch path.
struct PollFeed {
    rx: mpsc::Receiver<Raw>,
    root: PathBuf,
    every: Duration,
    last: Instant,
    hash: blake3::Hash,
}

impl Feed for PollFeed {
    fn recv(&mut self) -> Option<Raw> {
        loop {
            if self.last.elapsed() >= self.every {
                let hash = crate::project::poll_hash(&self.root);
                self.last = Instant::now();
                if hash != self.hash {
                    self.hash = hash;
                    let event =
                        notify::Event::new(EventKind::Any).add_path(self.root.join(CONFIG_PATH));
                    return Some(Raw::Event(event));
                }
            }
            match self
                .rx
                .recv_timeout(self.every.saturating_sub(self.last.elapsed()))
            {
                Ok(raw) => return Some(raw),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn recv_timeout(&mut self, d: Duration) -> Result<Raw, RecvTimeoutError> {
        self.rx.recv_timeout(d)
    }
}

/// Run until stopped or the feed closes. Blocks without any timer while
/// idle; after the first event of a window it collects for exactly
/// [`BATCH_WINDOW`] (fixed, not sliding), then emits one batch.
pub fn run_loop(
    feed: &mut dyn Feed,
    clock: &mut dyn Clock,
    probe: &dyn Probe,
    filter: &mut Filter,
    on_batch: &mut dyn FnMut(ChangeBatch),
) {
    loop {
        let Some(first) = feed.recv() else { return };
        if matches!(first, Raw::Stop) {
            return;
        }
        let start = clock.now();
        let mut win = Window::default();
        win.push(first, filter);
        let mut stop = false;
        loop {
            let left = BATCH_WINDOW.saturating_sub(clock.now().saturating_duration_since(start));
            if left.is_zero() {
                break;
            }
            match feed.recv_timeout(left) {
                Ok(Raw::Stop) => {
                    stop = true;
                    break;
                }
                Ok(raw) => win.push(raw, filter),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    stop = true;
                    break;
                }
            }
        }
        if stop {
            return;
        }
        if let Some(b) = win.finish(filter, probe) {
            on_batch(b);
        }
    }
}

// ----------------------------------------------------------------- watcher

/// Held only so that dropping it stops the backend.
#[allow(dead_code)]
enum Backend {
    Native(RecommendedWatcher),
    Poll(PollWatcher),
}

/// A running watcher. Dropping it stops it.
pub struct Watcher {
    backend: Option<Backend>,
    tx: Sender<Raw>,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// Watch `root` recursively and call `on_batch` on the watcher's own
    /// thread, one call per non-empty window.
    pub fn start(
        root: &Path,
        rules: Arc<WalkRules>,
        mode: WatchMode,
        on_batch: impl FnMut(ChangeBatch) + Send + 'static,
    ) -> Result<Watcher, WatchError> {
        let mut filter = Filter::new(root, rules);
        let (tx, rx) = mpsc::channel::<Raw>();
        let handler = {
            let tx = tx.clone();
            move |res: notify::Result<notify::Event>| {
                let _ = tx.send(match res {
                    Ok(e) => Raw::Event(e),
                    Err(e) => Raw::Error(e),
                });
            }
        };
        let extra = filter.extra_watches();
        let map_err = |e: notify::Error| match problem_of(&e) {
            WatchProblem::LimitReached => WatchError::LimitReached,
            WatchProblem::Backend(m) => WatchError::Backend(m),
        };
        let backend = match mode {
            WatchMode::Native => {
                let mut w = notify::recommended_watcher(handler).map_err(map_err)?;
                w.watch(root, RecursiveMode::Recursive).map_err(map_err)?;
                for (p, m) in &extra {
                    w.watch(p, *m).map_err(map_err)?;
                }
                Backend::Native(w)
            }
            WatchMode::Poll(every) => {
                let mut w = PollWatcher::new(handler, Config::default().with_poll_interval(every))
                    .map_err(map_err)?;
                w.watch(root, RecursiveMode::Recursive).map_err(map_err)?;
                for (p, m) in &extra {
                    w.watch(p, *m).map_err(map_err)?;
                }
                Backend::Poll(w)
            }
        };
        let mut feed: Box<dyn Feed + Send> = match mode {
            WatchMode::Native => Box::new(rx),
            WatchMode::Poll(every) => Box::new(PollFeed {
                rx,
                root: filter.roots[0].clone(),
                every: every.max(Duration::from_millis(1)),
                hash: crate::project::poll_hash(&filter.roots[0]),
                last: Instant::now(),
            }),
        };
        let on_batch = Mutex::new(on_batch);
        let thread = std::thread::Builder::new()
            .name("atlas-watch".into())
            .spawn(move || {
                let mut cb =
                    |b: ChangeBatch| (on_batch.lock().unwrap_or_else(|e| e.into_inner()))(b);
                run_loop(
                    feed.as_mut(),
                    &mut SystemClock,
                    &DiskProbe,
                    &mut filter,
                    &mut cb,
                );
            })
            .map_err(|e| WatchError::Backend(e.to_string()))?;
        Ok(Watcher {
            backend: Some(backend),
            tx,
            thread: Some(thread),
        })
    }

    /// Stop watching and wait for the thread; a batch still being collected
    /// is dropped.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        // Backend first: no new events, and its handler's sender goes away.
        self.backend = None;
        let _ = self.tx.send(Raw::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::RepoConfig;
    use notify::event::{CreateKind, DataChange, ModifyKind, RemoveKind};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    const ROOT: &str = "/r";

    struct FakeProbe(HashMap<PathBuf, Entry>);
    impl Probe for FakeProbe {
        fn entry(&self, abs: &Path) -> Option<Entry> {
            self.0.get(abs).copied()
        }
    }

    fn probe(items: &[(&str, Entry)]) -> FakeProbe {
        FakeProbe(
            items
                .iter()
                .map(|(p, e)| (Path::new(ROOT).join(p), *e))
                .collect(),
        )
    }

    fn filter_with(skip: &[&str], ignore: &[&str]) -> Filter {
        let mut cfg = RepoConfig::default();
        cfg.index.ignore = ignore.iter().map(|s| s.to_string()).collect();
        let skip: Vec<String> = skip.iter().map(|s| s.to_string()).collect();
        let (rules, _) = WalkRules::new(Path::new(ROOT), &skip, &cfg);
        let mut f = Filter::new(Path::new(ROOT), Arc::new(rules));
        f.trust_create = true; // the table is about exact events
        f
    }

    fn ev(kind: EventKind, paths: &[&str]) -> Raw {
        let mut e = notify::Event::new(kind);
        for p in paths {
            e = e.add_path(Path::new(ROOT).join(p));
        }
        Raw::Event(e)
    }

    fn create(p: &str) -> Raw {
        ev(EventKind::Create(CreateKind::File), &[p])
    }
    fn modify(p: &str) -> Raw {
        ev(EventKind::Modify(ModifyKind::Data(DataChange::Any)), &[p])
    }
    fn remove(p: &str) -> Raw {
        ev(EventKind::Remove(RemoveKind::File), &[p])
    }
    fn rename(from: &str, to: &str) -> Raw {
        ev(
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            &[from, to],
        )
    }

    fn rp(s: &str) -> RepoPath {
        RepoPath::try_from(s).unwrap()
    }
    fn rps(v: &[&str]) -> Vec<RepoPath> {
        v.iter().map(|s| rp(s)).collect()
    }

    fn run(events: Vec<Raw>, p: &FakeProbe, f: &mut Filter) -> Option<ChangeBatch> {
        let mut w = Window::default();
        for e in events {
            w.push(e, f);
        }
        w.finish(f, p)
    }

    #[test]
    fn coalescing_table() {
        let mut f = filter_with(&[], &[]);
        let there = |p: &str| probe(&[(p, Entry::File)]);
        let gone = probe(&[]);

        // created then removed: nothing
        assert_eq!(run(vec![create("a"), remove("a")], &gone, &mut f), None);
        // created, modified, then removed: nothing
        assert_eq!(
            run(vec![create("a"), modify("a"), remove("a")], &gone, &mut f),
            None
        );
        // removed then created: changed
        let b = run(vec![remove("a"), create("a")], &there("a"), &mut f).unwrap();
        assert_eq!((b.changed, b.removed), (rps(&["a"]), vec![]));
        // modified several times: one entry
        let b = run(
            vec![modify("a"), modify("a"), modify("a")],
            &there("a"),
            &mut f,
        )
        .unwrap();
        assert_eq!(b.changed, rps(&["a"]));
        // modified then removed: removed
        let b = run(vec![modify("a"), remove("a")], &gone, &mut f).unwrap();
        assert_eq!((b.changed, b.removed), (vec![], rps(&["a"])));
        // rename: removed old, changed new
        let b = run(vec![rename("old", "new")], &there("new"), &mut f).unwrap();
        assert_eq!((b.changed, b.removed), (rps(&["new"]), rps(&["old"])));
    }

    #[cfg(windows)]
    #[test]
    fn windows_rename_split_at_the_batch_boundary() {
        let mut f = filter_with(&[], &[]);
        let p = probe(&[("pkg1/renamed.rs", Entry::File)]);
        let name = |mode, path: &str| ev(EventKind::Modify(ModifyKind::Name(mode)), &[path]);
        let from = || name(RenameMode::From, "pkg1/added.rs");
        let to = || name(RenameMode::To, "pkg1/renamed.rs");

        // The rename has happened on disk, but only From made the cutoff.
        // Both names must reach the index before it drops the original id.
        let b = run(vec![from()], &p, &mut f).unwrap();
        assert_eq!(b.rescan, rps(&["pkg1"]));
        assert!(b.removed.is_empty());
        let next = run(vec![to()], &p, &mut f).unwrap();
        assert_eq!(next.changed, rps(&["pkg1/renamed.rs"]));

        // The common case still touches only the two paths.
        let b = run(vec![from(), to()], &p, &mut f).unwrap();
        assert!(b.rescan.is_empty());
        assert_eq!(b.removed, rps(&["pkg1/added.rs"]));
        assert_eq!(b.changed, rps(&["pkg1/renamed.rs"]));
    }

    #[test]
    fn editor_save_by_temp_and_rename() {
        let mut f = filter_with(&[], &[]);
        let p = probe(&[("src/a.rs", Entry::File)]);
        let b = run(
            vec![
                create("src/.a.rs.tmp"),
                modify("src/.a.rs.tmp"),
                rename("src/.a.rs.tmp", "src/a.rs"),
            ],
            &p,
            &mut f,
        )
        .unwrap();
        assert_eq!(b.changed, rps(&["src/a.rs"]));
        // The temp name was created in the window, so it is not reported removed.
        assert_eq!(b.removed, vec![]);
    }

    #[test]
    fn new_folder_is_rescan_and_covers_its_files() {
        let mut f = filter_with(&[], &[]);
        let p = probe(&[
            ("d", Entry::Dir),
            ("d/x", Entry::File),
            ("d/s", Entry::Dir),
            ("d/s/y", Entry::File),
        ]);
        let b = run(
            vec![
                ev(EventKind::Create(CreateKind::Folder), &["d"]),
                create("d/x"),
                ev(EventKind::Create(CreateKind::Folder), &["d/s"]),
                create("d/s/y"),
                create("other"),
            ],
            &FakeProbe(
                p.0.into_iter()
                    .chain([(Path::new(ROOT).join("other"), Entry::File)])
                    .collect(),
            ),
            &mut f,
        )
        .unwrap();
        assert_eq!(b.rescan, rps(&["d"]));
        assert_eq!(b.changed, rps(&["other"]));
    }

    #[test]
    fn modified_folder_is_not_a_rescan() {
        let mut f = filter_with(&[], &[]);
        let p = probe(&[("d", Entry::Dir)]);
        let e = ev(EventKind::Modify(ModifyKind::Any), &["d"]);
        assert_eq!(run(vec![e], &p, &mut f), None);
    }

    #[test]
    fn removed_and_moved_folders() {
        let mut f = filter_with(&[], &[]);
        let gone = probe(&[]);
        let b = run(
            vec![ev(EventKind::Remove(RemoveKind::Folder), &["d"])],
            &gone,
            &mut f,
        )
        .unwrap();
        assert_eq!(b.removed, rps(&["d"]));
        let b = run(
            vec![rename("d", "e")],
            &probe(&[("e", Entry::Dir), ("e/x", Entry::File)]),
            &mut f,
        )
        .unwrap();
        assert_eq!((b.rescan, b.removed), (rps(&["e"]), rps(&["d"])));
    }

    #[test]
    fn walk_rules_filter() {
        let mut f = filter_with(&["node_modules"], &["*.log", "gen/**"]);
        let p = probe(&[
            ("node_modules/x.js", Entry::File),
            ("a/node_modules/y.js", Entry::File),
            ("run.log", Entry::File),
            ("gen/z.rs", Entry::File),
            (".atlas/cache", Entry::File),
            ("keep.rs", Entry::File),
        ]);
        let evs = vec![
            modify("node_modules/x.js"),
            modify("a/node_modules/y.js"),
            modify("run.log"),
            modify("gen/z.rs"),
            modify(".atlas/cache"),
            modify("keep.rs"),
            remove("run.log"),
        ];
        let b = run(evs, &p, &mut f).unwrap();
        assert_eq!(b.changed, rps(&["keep.rs"]));
        assert_eq!(b.removed, vec![]);
    }

    #[test]
    fn mixed_case_configuration_events_only_broaden_the_rescan_signal() {
        let mut filter = filter_with(&[], &[]);
        for path in [
            ".atlas/ATLAS.TOML",
            ".atlas/Adapters/board.scm",
            ".ATLAS/adapters/board.toml",
        ] {
            let batch = run(
                vec![modify(path)],
                &probe(&[(path, Entry::File)]),
                &mut filter,
            );
            let rescanned = batch.is_some_and(|b| b.rescan == [RepoPath::root()]);
            assert_eq!(rescanned, cfg!(any(windows, target_os = "macos")), "{path}");
        }
        assert!(!project_path(
            Path::new(".atlas/Adapters-other/q.scm"),
            ".atlas/adapters",
            true
        ));
    }

    #[test]
    fn untyped_removal_of_the_atlas_parent_invalidates_rules() {
        let mut filter = filter_with(&[], &[]);
        let event = ev(EventKind::Remove(RemoveKind::Any), &[".atlas"]);
        let batch = run(vec![event], &probe(&[]), &mut filter).unwrap();
        assert_eq!(batch.rescan, vec![RepoPath::root()]);
    }

    #[test]
    fn adapter_events_rescan_the_root_even_under_pruned_directories() {
        let mut filter = filter_with(&[], &[]);
        let query = ".atlas/adapters/queries/register.scm";
        for event in [
            create(".atlas/adapters/board.toml"),
            modify(query),
            remove(query),
            rename(query, ".atlas/old.scm"),
            rename(".atlas/new.scm", query),
            rename(".atlas/adapters", ".atlas/backup"),
        ] {
            let b = run(vec![event], &probe(&[]), &mut filter).unwrap();
            assert_eq!(b.rescan, vec![RepoPath::root()]);
            assert!(b.changed.is_empty() && b.removed.is_empty());
        }
        let events = vec![modify(".atlas/adapters-old/x.scm"), modify("main.ts")];
        let b = run(events, &probe(&[("main.ts", Entry::File)]), &mut filter).unwrap();
        assert!(b.rescan.is_empty());
        assert_eq!(b.changed, rps(&["main.ts"]));
    }

    #[test]
    #[cfg(unix)]
    fn replacing_atlas_with_an_outside_link_cannot_import_ignore_rules() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let atlas = root.path().join(".atlas");
        std::fs::create_dir(&atlas).unwrap();
        std::fs::write(root.path().join("keep.rs"), "x").unwrap();
        std::fs::write(
            outside.path().join("atlas.toml"),
            "[index]\nignore = ['keep.rs']",
        )
        .unwrap();
        let (rules, _) = WalkRules::new(root.path(), &[], &RepoConfig::default());
        let mut filter = Filter::new(root.path(), Arc::new(rules));
        std::fs::remove_dir(&atlas).unwrap();
        std::os::unix::fs::symlink(outside.path(), &atlas).unwrap();
        let event = notify::Event::new(EventKind::Create(CreateKind::Folder)).add_path(atlas);
        let mut window = Window::default();
        window.push(Raw::Event(event), &filter);
        struct NoProbe;
        impl Probe for NoProbe {
            fn entry(&self, _: &Path) -> Option<Entry> {
                panic!("root rescan must not probe a substituted path")
            }
        }
        for child in [CONFIG_PATH, ".atlas/adapters/bad.toml"] {
            let event = notify::Event::new(EventKind::Any).add_path(root.path().join(child));
            window.push(Raw::Event(event), &filter);
        }
        let batch = window.finish(&mut filter, &NoProbe).unwrap();
        assert_eq!(batch.rescan, vec![RepoPath::root()]);
        assert!(!filter.is_excluded(Path::new("keep.rs"), false));
        let walked = crate::walk(&crate::WalkOptions::new(root.path()));
        assert!(
            walked
                .files
                .iter()
                .any(|f| f.rel_path == Path::new("keep.rs"))
        );
        assert!(!walked.config_problems.is_empty());
    }

    #[test]
    fn config_change_rewalks_everything_under_new_rules() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        std::fs::create_dir_all(root.join(".atlas")).unwrap();
        std::fs::write(root.join("gen.rs"), "x").unwrap();
        let (rules, _) = WalkRules::new(root, &[], &RepoConfig::default());
        let mut f = Filter::new(root, Arc::new(rules));
        f.trust_create = true;
        assert!(!f.is_excluded(Path::new("gen.rs"), false));
        std::fs::write(
            root.join(".atlas/atlas.toml"),
            "[index]\nignore = [\"gen.rs\"]\n",
        )
        .unwrap();
        let mut w = Window::default();
        let e = notify::Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Any)))
            .add_path(root.join(".atlas/atlas.toml"));
        w.push(Raw::Event(e), &f);
        let b = w.finish(&mut f, &DiskProbe).unwrap();
        assert_eq!(b.rescan, vec![RepoPath::root()]);
        assert!(f.is_excluded(Path::new("gen.rs"), false));
    }

    #[test]
    fn git_signals_and_noise() {
        let mut f = filter_with(&[], &[]);
        let p = probe(&[]);
        for ok in [".git/HEAD", ".git/refs/heads/main", ".git/packed-refs"] {
            let b = run(vec![modify(ok)], &p, &mut f).unwrap();
            assert!(b.git_changed, "{ok}");
            assert!(b.changed.is_empty());
        }
        for noise in [
            ".git/objects/ab/cdef",
            ".git/index",
            ".git/index.lock",
            ".git/refs",
            ".git/logs/HEAD",
            ".git/HEAD/x",
            ".git/FETCH_HEAD",
        ] {
            assert_eq!(run(vec![modify(noise)], &p, &mut f), None, "{noise}");
        }
    }

    #[test]
    fn rescan_flag_and_errors() {
        let mut f = filter_with(&[], &[]);
        let p = probe(&[("a", Entry::File)]);
        let mut e = notify::Event::new(EventKind::Other);
        e = e.set_flag(notify::event::Flag::Rescan);
        let b = run(vec![Raw::Event(e), modify("a")], &p, &mut f).unwrap();
        assert_eq!(b.rescan, vec![RepoPath::root()]);
        assert!(b.changed.is_empty());

        let b = run(
            vec![Raw::Error(notify::Error::new(
                notify::ErrorKind::MaxFilesWatch,
            ))],
            &p,
            &mut f,
        )
        .unwrap();
        assert_eq!(b.rescan, vec![RepoPath::root()]);
        assert_eq!(b.problems, vec![WatchProblem::LimitReached]);

        let b = run(vec![Raw::Error(notify::Error::generic("boom"))], &p, &mut f).unwrap();
        assert!(matches!(&b.problems[..], [WatchProblem::Backend(m)] if m.contains("boom")));
    }

    #[test]
    fn access_events_are_ignored() {
        let mut f = filter_with(&[], &[]);
        let e = ev(EventKind::Access(notify::event::AccessKind::Any), &["a"]);
        assert_eq!(run(vec![e], &probe(&[("a", Entry::File)]), &mut f), None);
    }

    #[test]
    fn output_is_sorted_and_unique() {
        let mut f = filter_with(&[], &[]);
        let p = probe(&[("b", Entry::File), ("a", Entry::File), ("c/d", Entry::File)]);
        let b = run(
            vec![modify("b"), modify("c/d"), modify("a"), modify("b")],
            &p,
            &mut f,
        )
        .unwrap();
        assert_eq!(b.changed, rps(&["a", "b", "c/d"]));
    }

    // ---- gitignore, on a real temp folder (no timing involved)

    #[test]
    fn gitignore_files_apply_to_their_folder_and_reload() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("sub/deep")).unwrap();
        std::fs::write(root.join(".gitignore"), "*.tmp\nbuild/\n").unwrap();
        std::fs::write(root.join("sub/.gitignore"), "local.txt\n!keep.tmp\n").unwrap();
        let (rules, _) = WalkRules::new(&root, &[], &RepoConfig::default());
        let mut f = Filter::new(&root, Arc::new(rules));
        assert!(f.is_excluded(Path::new("x.tmp"), false));
        assert!(f.is_excluded(Path::new("build"), true));
        assert!(f.is_excluded(Path::new("build/a.rs"), false));
        assert!(
            !f.is_excluded(Path::new("build"), false),
            "dir-only pattern"
        );
        assert!(f.is_excluded(Path::new("sub/local.txt"), false));
        assert!(
            !f.is_excluded(Path::new("local.txt"), false),
            "sub rule is local"
        );
        assert!(
            !f.is_excluded(Path::new("sub/keep.tmp"), false),
            "whitelist in sub"
        );
        assert!(f.is_excluded(Path::new("sub/deep/z.tmp"), false));
        // Editing the file is picked up once it shows in a batch.
        std::fs::write(root.join(".gitignore"), "*.rs\n").unwrap();
        assert!(
            f.is_excluded(Path::new("x.tmp"), false),
            "cached until told"
        );
        f.invalidate(Path::new(".gitignore"));
        assert!(!f.is_excluded(Path::new("x.tmp"), false));
        assert!(f.is_excluded(Path::new("a.rs"), false));
    }

    #[test]
    fn worktree_head_lock_files_and_ignore_files() {
        let mut f = filter_with(&[], &[]);
        f.git_dirs = vec![PathBuf::from("/c"), PathBuf::from("/c/worktrees/wt")];
        assert!(matches!(
            f.place(Path::new("/c/worktrees/wt/HEAD")),
            Place::GitSignal
        ));
        assert!(matches!(
            f.place(Path::new("/c/refs/heads/x")),
            Place::GitSignal
        ));
        assert!(matches!(
            f.place(Path::new("/c/refs/heads/x.lock")),
            Place::Ignored
        ));
        assert!(matches!(
            f.place(Path::new("/c/worktrees/wt/index")),
            Place::Ignored
        ));

        // A changed ignore file asks for a re-walk of its folder.
        let mut f = filter_with(&[], &[]);
        let p = probe(&[("sub/.gitignore", Entry::File), ("sub", Entry::Dir)]);
        let b = run(vec![modify("sub/.gitignore")], &p, &mut f).unwrap();
        assert_eq!(b.rescan, rps(&["sub"]));
        assert!(b.changed.is_empty(), "covered by the rescan");
        let b = run(
            vec![modify(".ignore")],
            &probe(&[(".ignore", Entry::File)]),
            &mut f,
        )
        .unwrap();
        assert_eq!(b.rescan, vec![RepoPath::root()]);

        // An error about one path does not re-walk everything.
        let e = notify::Error::generic("x").add_path(Path::new(ROOT).join("a"));
        let b = run(vec![Raw::Error(e)], &probe(&[]), &mut f).unwrap();
        assert!(b.rescan.is_empty() && b.problems.len() == 1);
    }

    // ---- the batching loop on a fake clock

    #[derive(Clone)]
    struct Fake(Rc<RefCell<FakeState>>);
    struct FakeState {
        t0: Instant,
        now: Duration,
        script: VecDeque<(Duration, Raw)>,
    }
    impl Clock for Fake {
        fn now(&mut self) -> Instant {
            let s = self.0.borrow();
            s.t0 + s.now
        }
    }
    impl Feed for Fake {
        fn recv(&mut self) -> Option<Raw> {
            let mut s = self.0.borrow_mut();
            let (at, raw) = s.script.pop_front()?;
            s.now = s.now.max(at);
            Some(raw)
        }
        fn recv_timeout(&mut self, d: Duration) -> Result<Raw, RecvTimeoutError> {
            let mut s = self.0.borrow_mut();
            let limit = s.now + d;
            match s.script.front() {
                Some((at, _)) if *at <= limit => {
                    let (at, raw) = s.script.pop_front().unwrap();
                    s.now = s.now.max(at);
                    Ok(raw)
                }
                Some(_) => {
                    s.now = limit;
                    Err(RecvTimeoutError::Timeout)
                }
                None => {
                    s.now = limit;
                    Err(RecvTimeoutError::Disconnected)
                }
            }
        }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn drive(script: Vec<(u64, Raw)>) -> Vec<(Duration, ChangeBatch)> {
        let st = Rc::new(RefCell::new(FakeState {
            t0: Instant::now(),
            now: Duration::ZERO,
            script: script.into_iter().map(|(t, r)| (ms(t), r)).collect(),
        }));
        let mut feed = Fake(st.clone());
        let mut clock = Fake(st.clone());
        let mut f = filter_with(&[], &[]);
        let all: HashMap<PathBuf, Entry> = (0..2000)
            .map(|i| (Path::new(ROOT).join(format!("f{i}")), Entry::File))
            .collect();
        let probe = FakeProbe(all);
        let out = RefCell::new(Vec::new());
        let st2 = st.clone();
        let mut cb = |b: ChangeBatch| out.borrow_mut().push((st2.borrow().now, b));
        run_loop(&mut feed, &mut clock, &probe, &mut f, &mut cb);
        out.into_inner()
    }

    #[test]
    fn window_is_fixed_not_sliding() {
        // Events every 10 ms for 200 ms: a sliding window would never close.
        let script: Vec<_> = (0..20)
            .map(|i| (i * 10, modify(&format!("f{i}"))))
            .collect();
        let out = drive(script);
        assert!(out.len() >= 3, "{} batches", out.len());
        assert_eq!(
            out[0].0,
            ms(50),
            "first batch ends 50 ms after its first event"
        );
        let total: usize = out.iter().map(|(_, b)| b.changed.len()).sum();
        // The last window is cut by the closed feed and dropped; all before it arrived.
        assert!(total >= 15);
    }

    #[test]
    fn nothing_is_delivered_before_the_window_ends() {
        let out = drive(vec![
            (100, modify("f1")),
            (120, modify("f2")),
            (149, modify("f3")),
            (151, modify("f4")),
        ]);
        // First window 100..150 holds f1..f3; delivered at 150, never earlier.
        assert_eq!(out[0].0, ms(150));
        assert_eq!(out[0].1.changed, rps(&["f1", "f2", "f3"]));
    }

    #[test]
    fn one_batch_lists_a_path_once_and_idle_emits_nothing() {
        let script: Vec<_> = (0..500)
            .map(|i| (i / 25, modify(&format!("f{}", i % 100))))
            .collect();
        let out = drive(script);
        for (_, b) in &out {
            let mut v = b.changed.clone();
            v.dedup();
            assert_eq!(v.len(), b.changed.len());
        }
        assert!(drive(vec![]).is_empty());
    }
}
