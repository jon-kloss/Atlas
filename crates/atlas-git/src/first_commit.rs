//! The first-commit time of every file at `HEAD`, for the first survey's
//! order (SDD 4.3 step 1).
//!
//! Definition: for a path P at `HEAD`, the first-commit time is the smallest
//! author time among the commits reachable from `HEAD` in which P, or an
//! earlier path of the same file found by following renames, is added
//! relative to the commit's first parent. A root commit adds everything in its
//! tree. In a shallow history the boundary commits count as roots, so files
//! already present at the boundary get the boundary commit's time and
//! [`FirstCommits::complete`] is false.
//!
//! The rule is by path, as `git log --follow` is: when merged histories gave
//! two files the same earlier path, both take that path's earliest addition.
//!
//! Commits are walked newest first by commit time. Diffs run in parallel but
//! their results are applied in walk order, so the answer depends only on the
//! commit graph, never on scheduling, the thread count or a commit-graph file.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};

use atlas_core::{AtlasError, RepoPath, Result};
use gix::bstr::BString;

use crate::GitRepo;

/// The time given to a file at `HEAD` whose addition was never seen.
pub const NO_COMMIT_TIME: i64 = i64::MAX;

/// The message of the error returned when `cancel` was set.
pub const CANCELLED: &str = "cancelled";

/// Commits handed to the workers at a time; progress and cancellation are
/// checked between chunks and between commits.
const CHUNK: usize = 256;

/// First-commit times of the files at `HEAD`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstCommits {
    /// Seconds since the epoch (author time), sorted by path. Only paths
    /// present at `HEAD` under the opened folder, relative to the opened
    /// folder; files inside submodules carry the submodule's path in front.
    /// [`NO_COMMIT_TIME`] when no commit adding the file was found.
    pub times: Vec<(RepoPath, i64)>,
    /// The commit `HEAD` points at.
    pub head: [u8; 20],
    /// Commits walked, submodules included.
    pub commits_walked: u64,
    /// False when this history or a submodule's is shallow.
    pub complete: bool,
}

fn git_err(what: &str, e: impl std::fmt::Display) -> AtlasError {
    AtlasError::Git(format!("{what}: {e}"))
}

fn cancelled() -> AtlasError {
    AtlasError::Git(CANCELLED.into())
}

/// One change that matters for first-commit times.
enum Event {
    Added(BString),
    /// A rename from the first path to the second.
    Renamed(BString, BString),
}

/// [`first_commit_times_threads`] with one worker per available core.
pub fn first_commit_times(
    repo: &GitRepo,
    progress: &dyn Fn(u64),
    cancel: &AtomicBool,
) -> Result<FirstCommits> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    first_commit_times_threads(repo, threads, progress, cancel)
}

/// The first-commit time of every file at `HEAD`, diffing on `threads`
/// workers. `progress` gets the number of commits walked so far. Setting
/// `cancel` stops the walk between commits with an error whose message is
/// [`CANCELLED`]. A repository without a commit is an error; callers fall
/// back to path order.
pub fn first_commit_times_threads(
    repo: &GitRepo,
    threads: usize,
    progress: &dyn Fn(u64),
    cancel: &AtomicBool,
) -> Result<FirstCommits> {
    let mut walked = 0;
    walk_repo(repo, threads.max(1), progress, cancel, &mut walked)
}

fn walk_repo(
    repo: &GitRepo,
    threads: usize,
    progress: &dyn Fn(u64),
    cancel: &AtomicBool,
    walked: &mut u64,
) -> Result<FirstCommits> {
    let mut local = repo.inner.to_thread_local();
    local.object_cache_size_if_unset(16 * 1024 * 1024);
    let head = local.head_id().map_err(|e| git_err("reading HEAD", e))?;
    let head_bytes: [u8; 20] = head
        .as_bytes()
        .try_into()
        .map_err(|_| AtlasError::Git("not a SHA-1 commit id".into()))?;
    let shallow = local
        .is_shallow()
        .map_err(|e| git_err("reading shallow state", e))?;

    // The files at HEAD under the opened folder, work-tree-relative.
    let head_tree = head
        .object()
        .map_err(|e| git_err("reading HEAD commit", e))?
        .peel_to_tree()
        .map_err(|e| git_err("reading HEAD tree", e))?;
    let mut recorder = gix::traverse::tree::Recorder::default();
    head_tree
        .traverse()
        .breadthfirst(&mut recorder)
        .map_err(|e| git_err("listing HEAD tree", e))?;
    let mut files: Vec<(RepoPath, BString)> = Vec::new();
    for entry in recorder.records {
        if !entry.mode.is_blob_or_symlink() {
            continue;
        }
        if let Ok(p) = repo.prefixed(entry.filepath.as_slice()) {
            files.push((p, entry.filepath));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut times = vec![NO_COMMIT_TIME; files.len()];
    // "Path at this point in history" to the indices of the files at HEAD
    // that had that path then. Several files can share an old path when
    // histories were merged (two `src/lib.rs` from different repositories),
    // so each path holds a list: every file follows its own renames, as
    // `git log --follow` does for one file.
    let mut map: HashMap<BString, Vec<u32>> = files
        .iter()
        .enumerate()
        .map(|(i, (_, wt))| (wt.clone(), vec![i as u32]))
        .collect();

    let walk = local
        .rev_walk([head.detach()])
        .sorting(gix::revision::walk::Sorting::ByCommitTime(
            gix::traverse::commit::simple::CommitTimeOrder::NewestFirst,
        ))
        .use_commit_graph(true)
        .all()
        .map_err(|e| git_err("starting the history walk", e))?;

    // Workers each own a thread-local repository (it is not `Send`); the
    // walk stays on this thread and results are applied in walk order.
    type Job = (usize, gix::ObjectId, Option<gix::ObjectId>);
    type Outcome = Result<(i64, Vec<Event>)>;
    type Done = (usize, Outcome);
    let (job_tx, job_rx) = mpsc::sync_channel::<Job>(CHUNK);
    let job_rx = Mutex::new(job_rx);
    let (done_tx, done_rx) = mpsc::channel::<Done>();
    std::thread::scope(|scope| -> Result<()> {
        let job_tx = job_tx; // dropped when the walk ends, which stops the workers
        for _ in 0..threads {
            let job_rx = &job_rx;
            let done_tx = done_tx.clone();
            scope.spawn(move || {
                let mut r = repo.inner.to_thread_local();
                r.object_cache_size_if_unset(4 * 1024 * 1024);
                loop {
                    let job = job_rx
                        .lock()
                        .map_err(|_| ())
                        .and_then(|rx| rx.recv().map_err(|_| ()));
                    let Ok((seq, id, parent)) = job else { break };
                    let result = if cancel.load(Ordering::Relaxed) {
                        Err(cancelled())
                    } else {
                        commit_events(&r, id, parent)
                    };
                    if done_tx.send((seq, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(done_tx);

        let mut walk = walk.peekable();
        let mut slots: Vec<Option<Outcome>> = Vec::with_capacity(CHUNK);
        while walk.peek().is_some() {
            if cancel.load(Ordering::Relaxed) {
                return Err(cancelled());
            }
            let mut sent = 0;
            for info in walk.by_ref().take(CHUNK) {
                let info = info.map_err(|e| git_err("walking history", e))?;
                job_tx
                    .send((sent, info.id, info.parent_ids.first().copied()))
                    .map_err(|_| AtlasError::Git("history workers stopped".into()))?;
                sent += 1;
            }
            slots.clear();
            slots.resize_with(sent, || None);
            for _ in 0..sent {
                let (seq, result) = done_rx
                    .recv()
                    .map_err(|_| AtlasError::Git("history workers stopped".into()))?;
                slots[seq] = Some(result);
            }
            for slot in slots.drain(..) {
                let Some(result) = slot else {
                    return Err(AtlasError::Git("a history result went missing".into()));
                };
                let (time, events) = result?;
                *walked += 1;
                // Additions name paths in this commit's tree, so they use
                // the map as it is; then all renames of the commit move
                // together (a commit can rename A to B and C to A).
                let mut moved = Vec::new();
                for event in events {
                    match event {
                        Event::Added(p) => {
                            for &i in map.get(&p).into_iter().flatten() {
                                let t = &mut times[i as usize];
                                *t = (*t).min(time);
                            }
                        }
                        Event::Renamed(from, to) => {
                            if let Some(files) = map.remove(&to) {
                                moved.push((from, files));
                            }
                        }
                    }
                }
                for (from, files) in moved {
                    map.entry(from).or_default().extend(files);
                }
            }
            progress(*walked);
        }
        Ok(())
    })?;

    let mut out: Vec<(RepoPath, i64)> = files.into_iter().map(|(p, _)| p).zip(times).collect();
    let mut complete = !shallow;

    // Submodules: their own history, their paths in front.
    let info = repo.info()?;
    if !info.submodules.is_empty()
        && let Some(workdir) = repo.inner.work_dir()
    {
        let base = repo.prefix.to_os(workdir);
        for sub in &info.submodules {
            let dir = sub.to_os(&base);
            let opened = match crate::open_detailed(&dir) {
                Ok(crate::Opened::Repo(r)) => r,
                _ => continue, // not checked out: nothing at HEAD to time
            };
            if !opened.prefix.is_root() {
                continue; // not initialised: the folder belongs to the parent
            }
            let inner = walk_repo(&opened, threads, progress, cancel, walked)?;
            complete &= inner.complete;
            for (p, t) in inner.times {
                let mut bytes = sub.as_bytes().to_vec();
                bytes.push(b'/');
                bytes.extend_from_slice(p.as_bytes());
                out.push((RepoPath::from_bytes(bytes)?, t));
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
    }

    Ok(FirstCommits {
        times: out,
        head: head_bytes,
        commits_walked: *walked,
        complete,
    })
}

/// The author time of `id` and what it adds and renames relative to its
/// first parent (everything, for a root).
fn commit_events(
    repo: &gix::Repository,
    id: gix::ObjectId,
    parent: Option<gix::ObjectId>,
) -> Result<(i64, Vec<Event>)> {
    let commit = repo
        .find_commit(id)
        .map_err(|e| git_err("reading a commit", e))?;
    let time = commit
        .author()
        .map_err(|e| git_err("reading a commit author", e))?
        .seconds();
    let tree = commit
        .tree()
        .map_err(|e| git_err("reading a commit tree", e))?;
    let parent_tree = match parent {
        Some(p) => Some(
            repo.find_commit(p)
                .map_err(|e| git_err("reading a parent commit", e))?
                .tree()
                .map_err(|e| git_err("reading a parent tree", e))?,
        ),
        None => None,
    };
    let options = gix::diff::Options::default().with_rewrites(Some(gix::diff::Rewrites {
        copies: None,
        percentage: Some(0.5),
        limit: 1000,
        track_empty: false,
    }));
    let changes = repo
        .diff_tree_to_tree(parent_tree.as_ref(), &tree, options)
        .map_err(|e| git_err("diffing a commit", e))?;
    let mut events = Vec::new();
    for change in changes {
        use gix::object::tree::diff::ChangeDetached as C;
        match change {
            C::Addition {
                location,
                entry_mode,
                ..
            } if entry_mode.is_blob_or_symlink() => events.push(Event::Added(location)),
            C::Rewrite {
                source_location,
                location,
                entry_mode,
                copy: false,
                ..
            } if entry_mode.is_blob_or_symlink() => {
                events.push(Event::Renamed(source_location, location))
            }
            _ => {}
        }
    }
    Ok((time, events))
}
