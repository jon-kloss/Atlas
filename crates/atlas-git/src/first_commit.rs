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
    /// False when this history or a submodule's is shallow, a submodule
    /// could not be walked (its files are then left out), or renames could
    /// not be followed in some commit because old file contents are missing
    /// (a partial clone; that commit counts its new paths as additions).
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
/// `cancel` stops the walk with an error whose message is [`CANCELLED`]:
/// no new diff starts, and the call returns once the diffs already running
/// finish. A repository without a commit is an error; callers fall
/// back to path order.
pub fn first_commit_times_threads(
    repo: &GitRepo,
    threads: usize,
    progress: &dyn Fn(u64),
    cancel: &AtomicBool,
) -> Result<FirstCommits> {
    let mut ctx = Walk {
        threads: clamp_threads(threads),
        progress,
        cancel,
        walked: 0,
        visited: Vec::new(),
    };
    walk_repo(repo, None, &mut ctx, 0)
}

/// The most diff workers a walk starts, whatever the caller asks for.
pub const MAX_THREADS: usize = 256;

/// `threads` limited to `1..=`[`MAX_THREADS`].
pub fn clamp_threads(threads: usize) -> usize {
    threads.clamp(1, MAX_THREADS)
}

/// Submodules inside submodules are followed this deep at most.
const MAX_SUBMODULE_DEPTH: usize = 8;

struct Walk<'a> {
    threads: usize,
    progress: &'a dyn Fn(u64),
    cancel: &'a AtomicBool,
    walked: u64,
    /// Git directories already walked, so a submodule path that leads back
    /// to a repository on the way (a symbolic link, say) is not walked again.
    visited: Vec<std::path::PathBuf>,
}

/// Walk `repo` from `start`, or from its `HEAD` when `None`.
fn walk_repo(
    repo: &GitRepo,
    start: Option<gix::ObjectId>,
    ctx: &mut Walk<'_>,
    depth: usize,
) -> Result<FirstCommits> {
    let threads = ctx.threads;
    let cancel = ctx.cancel;
    let git_dir = repo.inner.git_dir();
    ctx.visited.push(
        git_dir
            .canonicalize()
            .unwrap_or_else(|_| git_dir.to_path_buf()),
    );
    let mut local = repo.inner.to_thread_local();
    local.object_cache_size_if_unset(16 * 1024 * 1024);
    let head = match start {
        Some(id) => gix::prelude::ObjectIdExt::attach(id, &local),
        None => local.head_id().map_err(|e| git_err("reading HEAD", e))?,
    };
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
    // Submodules as HEAD records them: path and commit.
    let mut gitlinks: Vec<(RepoPath, gix::ObjectId)> = Vec::new();
    for entry in recorder.records {
        let Ok(p) = repo.prefixed(entry.filepath.as_slice()) else {
            continue;
        };
        if entry.mode.is_blob_or_symlink() {
            files.push((p, entry.filepath));
        } else if entry.mode.is_commit() {
            gitlinks.push((p, entry.oid));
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
    type Outcome = Result<CommitEvents>;
    type Done = (usize, Outcome);
    let (job_tx, job_rx) = mpsc::sync_channel::<Job>(CHUNK);
    let job_rx = Mutex::new(job_rx);
    let (done_tx, done_rx) = mpsc::channel::<Done>();
    let progress = ctx.progress;
    let mut walked = ctx.walked;
    let mut all_renames = true;
    std::thread::scope(|scope| -> Result<()> {
        let job_tx = job_tx; // dropped when the walk ends, which stops the workers
        let mut started = 0;
        for _ in 0..threads {
            let job_rx = &job_rx;
            let done_tx = done_tx.clone();
            let spawned = std::thread::Builder::new().spawn_scoped(scope, move || {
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
            match spawned {
                Ok(_) => started += 1,
                // Run with the workers that did start; none is an error.
                Err(e) if started == 0 => {
                    return Err(AtlasError::Git(format!(
                        "could not start a history worker: {e}"
                    )));
                }
                Err(_) => break,
            }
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
                let CommitEvents {
                    time,
                    events,
                    renames_followed,
                } = result?;
                walked += 1;
                all_renames &= renames_followed;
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
            progress(walked);
        }
        Ok(())
    })?;

    ctx.walked = walked;

    let mut out: Vec<(RepoPath, i64)> = files.into_iter().map(|(p, _)| p).zip(times).collect();
    let mut complete = !shallow && all_renames;

    // Submodules: the commit HEAD records, walked in the submodule's own
    // history, with the submodule's path in front of its files. One that
    // cannot be walked leaves its files out and the result incomplete.
    if !gitlinks.is_empty()
        && let Some(workdir) = repo.inner.work_dir()
    {
        let base = repo.prefix.to_os(workdir);
        for (sub, commit) in &gitlinks {
            if cancel.load(Ordering::Relaxed) {
                return Err(cancelled());
            }
            let opened = match crate::open_detailed(&sub.to_os(&base)) {
                // `prefix` not at the top: not initialised, the folder
                // belongs to this repository.
                Ok(crate::Opened::Repo(r)) if r.prefix.is_root() => r,
                _ => {
                    complete = false; // not checked out
                    continue;
                }
            };
            let sub_git = opened.inner.git_dir();
            let sub_git = sub_git
                .canonicalize()
                .unwrap_or_else(|_| sub_git.to_path_buf());
            if depth >= MAX_SUBMODULE_DEPTH || ctx.visited.contains(&sub_git) {
                tracing::warn!(submodule = %sub.display(), "submodule loop or nesting too deep");
                complete = false;
                continue;
            }
            let inner = match walk_repo(&opened, Some(*commit), ctx, depth + 1) {
                Ok(inner) => inner,
                Err(AtlasError::Git(m)) if m == CANCELLED => return Err(cancelled()),
                Err(e) => {
                    tracing::warn!(submodule = %sub.display(), error = %e, "submodule history unreadable");
                    complete = false;
                    continue;
                }
            };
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
        commits_walked: ctx.walked,
        complete,
    })
}

/// What one commit contributes.
struct CommitEvents {
    /// Author time.
    time: i64,
    events: Vec<Event>,
    /// False when rename detection failed (old contents missing) and the
    /// commit's new paths all count as additions.
    renames_followed: bool,
}

/// The author time of `id` and what it adds and renames relative to its
/// first parent (everything, for a root).
fn commit_events(
    repo: &gix::Repository,
    id: gix::ObjectId,
    parent: Option<gix::ObjectId>,
) -> Result<CommitEvents> {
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
    let rewrites = gix::diff::Rewrites {
        copies: None,
        percentage: Some(0.5),
        limit: 1000,
        track_empty: false,
    };
    let with_renames = gix::diff::Options::default().with_rewrites(Some(rewrites));
    let mut renames_followed = true;
    let changes = match repo.diff_tree_to_tree(parent_tree.as_ref(), &tree, with_renames) {
        Ok(c) => c,
        Err(e) => {
            // Rename detection reads file contents, which a partial clone
            // may not have; the tree diff alone needs only trees.
            tracing::debug!(error = %e, "diff without renames");
            renames_followed = false;
            repo.diff_tree_to_tree(parent_tree.as_ref(), &tree, gix::diff::Options::default())
                .map_err(|e| git_err("diffing a commit", e))?
        }
    };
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
    Ok(CommitEvents {
        time,
        events,
        renames_followed,
    })
}
