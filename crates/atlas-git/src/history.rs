//! The commit history with per-file line changes and authors, for the
//! history lenses (SDD 6.1, 9, 18.2 stage 6, 18.4 `history`).
//!
//! Every commit reachable from `HEAD` is read once and diffed against its
//! first parent (a root commit against the empty tree), like
//! `git log --numstat -M --first-parent`-per-commit:
//!
//! - Merge commits are left out (counted in [`History::merges`]): their
//!   changes belong to the commits they merge.
//! - Line counts are a line diff of the stored blobs, no filters and no
//!   `textconv`. Binary files, Git LFS pointer files and blobs over
//!   [`HistoryOptions::max_blob_bytes`] count 0 and 0.
//! - Renames are followed with git's default rename settings, so history
//!   before a rename is credited to the file's path at `HEAD`.
//! - Authors are the commit authors after the `.mailmap` stored in the
//!   `HEAD` tree; times are committer times.
//!
//! Commits are walked newest first by commit time and diffed in parallel,
//! but results are applied in walk order and sorted at the end, so the
//! output depends only on the commit graph, never on the thread count.
//!
//! Submodules are walked from the commit `HEAD` records, as the first-commit
//! walk does, with the submodule's path in front of their files.
//!
//! [`walk_history_cached`] takes the diffs of earlier walks by commit id
//! (story #613): a commit found there is not diffed again. Everything else
//! (times, authors after the current `.mailmap`, renames followed from the
//! current `HEAD`) is done as in a full walk, so the result is the same.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};

use atlas_core::{AtlasError, RepoPath, Result};
use gix::bstr::{BStr, BString, ByteSlice};

use crate::GitRepo;
use crate::changes::{git_err, oid_bytes, rename_options};
use crate::first_commit::{CANCELLED, clamp_threads};

/// Commits handed to the workers at a time.
const CHUNK: usize = 256;

/// Submodules inside submodules are followed this deep at most.
const MAX_SUBMODULE_DEPTH: usize = 8;

/// Git looks this far into a blob for a NUL byte to call it binary.
pub(crate) const BINARY_PROBE: usize = 8000;

/// The first line of a Git LFS pointer file.
pub(crate) const LFS_HEADER: &[u8] = b"version https://git-lfs.github.com/spec/v1";

/// Settings for [`walk_history`].
#[derive(Clone, Debug)]
pub struct HistoryOptions {
    /// Diff workers; clamped to `1..=`[`crate::MAX_THREADS`].
    pub threads: usize,
    /// A commit changing more files than this records its files but counts
    /// no lines ([`CommitInfo::lines_counted`] is false).
    pub max_files_per_commit: usize,
    /// Blobs larger than this are not line-diffed; the change counts 0 and
    /// 0 and [`History::blobs_skipped`] counts it.
    pub max_blob_bytes: u64,
}

/// Default for [`HistoryOptions::max_files_per_commit`].
pub const DEFAULT_MAX_FILES_PER_COMMIT: usize = 1000;

/// Default for [`HistoryOptions::max_blob_bytes`]: 2 MB, the parse limit
/// of SDD 18.2.
pub const DEFAULT_MAX_BLOB_BYTES: u64 = 2 * 1024 * 1024;

impl Default for HistoryOptions {
    fn default() -> Self {
        HistoryOptions {
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            max_files_per_commit: DEFAULT_MAX_FILES_PER_COMMIT,
            max_blob_bytes: DEFAULT_MAX_BLOB_BYTES,
        }
    }
}

/// A commit author after `.mailmap`. Bytes that are not UTF-8 are replaced.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Author {
    pub name: String,
    pub email: String,
}

/// One file's change in one commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStat {
    /// The file's path at `HEAD` when [`FileStat::at_head`]; otherwise the
    /// path it had in this commit (a file deleted before `HEAD`). Relative
    /// to the opened folder.
    pub path: RepoPath,
    /// True when the change belongs to a file present at `HEAD`, followed
    /// across renames.
    pub at_head: bool,
    pub added: u32,
    pub removed: u32,
}

/// One non-merge commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitInfo {
    pub id: [u8; 20],
    /// Committer time, seconds since the epoch. Can be zero or out of
    /// order in real histories.
    pub time: i64,
    /// Index into [`History::authors`].
    pub author: u32,
    /// False when the commit changed more than
    /// [`HistoryOptions::max_files_per_commit`] files: its files are listed
    /// with 0 and 0.
    pub lines_counted: bool,
    /// Files and symbolic links changed under the opened folder, sorted by
    /// path. Submodule entries are left out.
    pub files: Vec<FileStat>,
}

/// The history of the opened repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct History {
    /// Non-merge commits, newest first: by time descending, then id.
    pub commits: Vec<CommitInfo>,
    /// Sorted by name, then email.
    pub authors: Vec<Author>,
    /// The commit `HEAD` points at.
    pub head: [u8; 20],
    /// False for a shallow clone (of this repository or a submodule), a
    /// submodule that could not be walked, or a commit whose renames or
    /// blobs could not be read (a partial clone).
    pub complete: bool,
    /// The oldest committer time seen, merges included.
    pub oldest_time: i64,
    /// Merge commits seen and left out.
    pub merges: u64,
    /// File changes not line-diffed because a blob was over the size limit
    /// or could not be read.
    pub blobs_skipped: u64,
    /// True when a `.mailmap` was found in a `HEAD` tree and applied.
    pub mailmap: bool,
}

fn cancelled() -> AtlasError {
    AtlasError::Git(CANCELLED.into())
}

/// Walk every commit reachable from `HEAD`. `progress` gets the number of
/// commits read so far. Setting `cancel` stops the walk with an error whose
/// message is [`CANCELLED`]. A repository without a commit is an error.
pub fn walk_history(
    repo: &GitRepo,
    opts: &HistoryOptions,
    progress: &dyn Fn(u64),
    cancel: &AtomicBool,
) -> Result<History> {
    walk_history_cached(repo, opts, &DiffCache::new(), progress, cancel).map(|w| w.history)
}

/// Diffs of earlier walks: commit id to an encoded diff, as
/// [`CachedWalk::new_diffs`] gives them. The encoding is private to this
/// crate and carries the walk limits and the opened folder, so an entry made
/// under other settings is not used.
pub type DiffCache = HashMap<[u8; 20], Vec<u8>>;

/// What [`walk_history_cached`] returns.
#[derive(Clone, Debug)]
pub struct CachedWalk {
    /// The same as [`walk_history`] gives.
    pub history: History,
    /// Diffs of the commits this walk computed, to keep for the next one.
    /// Commits whose renames or blobs could not all be read are left out.
    pub new_diffs: Vec<([u8; 20], Vec<u8>)>,
    /// Non-merge commits whose diff came from the cache.
    pub reused: u64,
}

/// [`walk_history`], reusing the diffs in `cache` (story #613).
pub fn walk_history_cached(
    repo: &GitRepo,
    opts: &HistoryOptions,
    cache: &DiffCache,
    progress: &dyn Fn(u64),
    cancel: &AtomicBool,
) -> Result<CachedWalk> {
    let mut ctx = Ctx {
        opts,
        threads: clamp_threads(opts.threads),
        progress,
        cancel,
        walked: 0,
        visited: Vec::new(),
        authors: Authors::default(),
        cache,
        new_diffs: Vec::new(),
        reused: 0,
        out: History {
            commits: Vec::new(),
            authors: Vec::new(),
            head: [0; 20],
            complete: true,
            oldest_time: i64::MAX,
            merges: 0,
            blobs_skipped: 0,
            mailmap: false,
        },
    };
    let head = walk_repo(repo, None, None, &mut ctx, 0)?;
    let Ctx {
        authors,
        mut out,
        mut new_diffs,
        reused,
        ..
    } = ctx;
    new_diffs.sort_unstable_by_key(|a| a.0);
    new_diffs.dedup_by(|a, b| a.0 == b.0);
    out.head = head;
    // Authors sorted, indices remapped.
    let mut order: Vec<u32> = (0..authors.list.len() as u32).collect();
    order.sort_by(|&a, &b| authors.list[a as usize].cmp(&authors.list[b as usize]));
    let mut remap = vec![0u32; order.len()];
    for (new, &old) in order.iter().enumerate() {
        remap[old as usize] = new as u32;
    }
    for c in &mut out.commits {
        c.author = remap[c.author as usize];
    }
    let mut list = authors.list;
    out.authors = order
        .iter()
        .map(|&i| std::mem::take(&mut list[i as usize]))
        .collect();
    out.commits
        .sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.id.cmp(&b.id)));
    Ok(CachedWalk {
        history: out,
        new_diffs,
        reused,
    })
}

#[derive(Default)]
struct Authors {
    list: Vec<Author>,
    index: HashMap<Author, u32>,
}

impl Authors {
    fn intern(&mut self, a: Author) -> u32 {
        if let Some(&i) = self.index.get(&a) {
            return i;
        }
        let i = self.list.len() as u32;
        self.list.push(a.clone());
        self.index.insert(a, i);
        i
    }
}

struct Ctx<'a> {
    opts: &'a HistoryOptions,
    threads: usize,
    progress: &'a dyn Fn(u64),
    cancel: &'a AtomicBool,
    walked: u64,
    visited: Vec<std::path::PathBuf>,
    authors: Authors,
    out: History,
    cache: &'a DiffCache,
    new_diffs: Vec<([u8; 20], Vec<u8>)>,
    reused: u64,
}

/// The `.mailmap` stored at the top of `tree`, if any.
pub(crate) fn mailmap_of(
    repo: &gix::Repository,
    tree: &gix::Tree<'_>,
) -> Option<gix::mailmap::Snapshot> {
    let entry = tree.find_entry(".mailmap")?;
    if !entry.mode().is_blob() {
        return None;
    }
    let blob = repo.find_object(entry.object_id()).ok()?;
    Some(gix::mailmap::Snapshot::from_bytes(&blob.data))
}

/// The author of `commit` after `mailmap`.
pub(crate) fn author_of(
    commit: &gix::Commit<'_>,
    mailmap: Option<&gix::mailmap::Snapshot>,
) -> Result<Author> {
    let sig = commit
        .author()
        .map_err(|e| git_err("reading a commit author", e))?;
    let (mut name, mut email): (&BStr, &BStr) = (sig.name, sig.email);
    if let Some(m) = mailmap
        && let Some(r) = m.try_resolve_ref(sig)
    {
        name = r.name.unwrap_or(name);
        email = r.email.unwrap_or(email);
    }
    Ok(Author {
        name: name.to_str_lossy().into_owned(),
        email: email.to_str_lossy().into_owned(),
    })
}

/// A change in work-tree paths, with its line counts.
enum Kind {
    Added(BString),
    Deleted(BString),
    Modified(BString),
    Renamed(BString, BString),
}

struct Raw {
    kind: Kind,
    added: u32,
    removed: u32,
}

/// What a worker returns for one commit.
struct CommitOut {
    id: gix::ObjectId,
    time: i64,
    merge: bool,
    author: Author,
    changes: Vec<Raw>,
    lines_counted: bool,
    blobs_skipped: u64,
    /// False when renames or blobs could not be read.
    readable: bool,
    /// True when the changes came from the diff cache.
    cached: bool,
    /// The changes encoded for the diff cache, when they were computed here
    /// and are worth keeping.
    encoded: Option<Vec<u8>>,
}

/// Walk `repo` from `start`, or its `HEAD`; `sub` is the submodule path put
/// in front of its files. Returns the start commit.
fn walk_repo(
    repo: &GitRepo,
    start: Option<gix::ObjectId>,
    sub: Option<&RepoPath>,
    ctx: &mut Ctx<'_>,
    depth: usize,
) -> Result<[u8; 20]> {
    let threads = ctx.threads;
    let cancel = ctx.cancel;
    let opts = ctx.opts;
    let cache = ctx.cache;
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
    let head_bytes = oid_bytes(&head)?;
    if local
        .is_shallow()
        .map_err(|e| git_err("reading shallow state", e))?
    {
        ctx.out.complete = false;
    }
    let head_tree = head
        .object()
        .map_err(|e| git_err("reading HEAD commit", e))?
        .peel_to_tree()
        .map_err(|e| git_err("reading HEAD tree", e))?;
    let mailmap = mailmap_of(&local, &head_tree);
    ctx.out.mailmap |= mailmap.is_some();

    let mut recorder = gix::traverse::tree::Recorder::default();
    head_tree
        .traverse()
        .breadthfirst(&mut recorder)
        .map_err(|e| git_err("listing HEAD tree", e))?;
    // Files at HEAD under the opened folder: path for output, keyed by
    // their work-tree path.
    let mut head_paths: Vec<RepoPath> = Vec::new();
    let mut map: HashMap<BString, Vec<u32>> = HashMap::new();
    let mut gitlinks: Vec<(RepoPath, gix::ObjectId)> = Vec::new();
    for entry in recorder.records {
        let Some(p) = repo.scoped(entry.filepath.as_slice()) else {
            continue;
        };
        if entry.mode.is_blob_or_symlink() {
            map.entry(entry.filepath)
                .or_default()
                .push(head_paths.len() as u32);
            head_paths.push(with_sub(sub, &p)?);
        } else if entry.mode.is_commit() {
            gitlinks.push((p, entry.oid));
        }
    }
    gitlinks.sort_by(|a, b| a.0.cmp(&b.0));

    let walk = local
        .rev_walk([head.detach()])
        .sorting(gix::revision::walk::Sorting::ByCommitTime(
            gix::traverse::commit::simple::CommitTimeOrder::NewestFirst,
        ))
        .use_commit_graph(true)
        .all()
        .map_err(|e| git_err("starting the history walk", e))?;

    type Job = (usize, gix::ObjectId, Option<gix::ObjectId>, bool);
    type Done = (usize, Result<CommitOut>);
    let (job_tx, job_rx) = mpsc::sync_channel::<Job>(CHUNK);
    let job_rx = Mutex::new(job_rx);
    let (done_tx, done_rx) = mpsc::channel::<Done>();
    let progress = ctx.progress;
    let mailmap = mailmap.as_ref();
    std::thread::scope(|scope| -> Result<()> {
        let job_tx = job_tx;
        let mut started = 0;
        for _ in 0..threads {
            let job_rx = &job_rx;
            let done_tx = done_tx.clone();
            let spawned = std::thread::Builder::new().spawn_scoped(scope, move || {
                let mut r = repo.inner.to_thread_local();
                r.object_cache_size_if_unset(4 * 1024 * 1024);
                let mut buffers = Buffers::default();
                loop {
                    let job = job_rx
                        .lock()
                        .map_err(|_| ())
                        .and_then(|rx| rx.recv().map_err(|_| ()));
                    let Ok((seq, id, parent, merge)) = job else {
                        break;
                    };
                    let result = if cancel.load(Ordering::Relaxed) {
                        Err(cancelled())
                    } else {
                        // A panic in one commit must not leave the walk
                        // waiting for its result.
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let known = if merge {
                                None
                            } else {
                                cache
                                    .get(id.as_bytes())
                                    .and_then(|e| decode_diff(e, repo, opts))
                            };
                            commit_stats(
                                repo,
                                &r,
                                id,
                                parent,
                                merge,
                                mailmap,
                                opts,
                                known,
                                &mut buffers,
                            )
                        }))
                        .unwrap_or_else(|_| {
                            buffers = Buffers::default();
                            Err(AtlasError::Git("a history worker panicked".into()))
                        })
                    };
                    if done_tx.send((seq, result)).is_err() {
                        break;
                    }
                }
            });
            match spawned {
                Ok(_) => started += 1,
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
        let mut slots: Vec<Option<Result<CommitOut>>> = Vec::with_capacity(CHUNK);
        while walk.peek().is_some() {
            if cancel.load(Ordering::Relaxed) {
                return Err(cancelled());
            }
            let mut sent = 0;
            for info in walk.by_ref().take(CHUNK) {
                let info = info.map_err(|e| git_err("walking history", e))?;
                let merge = info.parent_ids.len() > 1;
                job_tx
                    .send((sent, info.id, info.parent_ids.first().copied(), merge))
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
                let result =
                    slot.ok_or_else(|| AtlasError::Git("a history result went missing".into()))?;
                ctx.walked += 1;
                match result {
                    Ok(mut out) => {
                        if out.cached {
                            ctx.reused += 1;
                        }
                        if let Some(e) = out.encoded.take() {
                            ctx.new_diffs.push((oid_bytes(&out.id)?, e));
                        }
                        apply(repo, sub, out, &mut map, &head_paths, ctx)?
                    }
                    Err(AtlasError::Git(m)) if m == CANCELLED => return Err(cancelled()),
                    // One unreadable commit (a malformed signature, a
                    // missing tree) is left out; the history is then
                    // incomplete.
                    Err(e) => {
                        tracing::warn!(error = %e, "commit skipped");
                        ctx.out.complete = false;
                    }
                }
            }
            progress(ctx.walked);
        }
        Ok(())
    })?;

    // Submodules, as the first-commit walk handles them.
    if !gitlinks.is_empty()
        && let Some(workdir) = repo.inner.work_dir()
    {
        let base = repo.prefix.to_os(workdir);
        for (path, commit) in &gitlinks {
            if cancel.load(Ordering::Relaxed) {
                return Err(cancelled());
            }
            let opened = match crate::open_detailed(&path.to_os(&base)) {
                Ok(crate::Opened::Repo(r)) if r.prefix.is_root() => r,
                _ => {
                    ctx.out.complete = false;
                    continue;
                }
            };
            let sub_git = opened.inner.git_dir();
            let sub_git = sub_git
                .canonicalize()
                .unwrap_or_else(|_| sub_git.to_path_buf());
            if depth >= MAX_SUBMODULE_DEPTH || ctx.visited.contains(&sub_git) {
                tracing::warn!(submodule = %path.display(), "submodule loop or nesting too deep");
                ctx.out.complete = false;
                continue;
            }
            let full = with_sub(sub, path)?;
            // A submodule that fails part way leaves what it added; the
            // result is marked incomplete.
            match walk_repo(&opened, Some(*commit), Some(&full), ctx, depth + 1) {
                Ok(_) => {}
                Err(AtlasError::Git(m)) if m == CANCELLED => return Err(cancelled()),
                Err(e) => {
                    tracing::warn!(submodule = %path.display(), error = %e, "submodule history unreadable");
                    ctx.out.complete = false;
                }
            }
        }
    }
    Ok(head_bytes)
}

fn with_sub(sub: Option<&RepoPath>, p: &RepoPath) -> Result<RepoPath> {
    match sub {
        None => Ok(p.clone()),
        Some(s) => {
            let mut bytes = s.as_bytes().to_vec();
            bytes.push(b'/');
            bytes.extend_from_slice(p.as_bytes());
            RepoPath::from_bytes(bytes)
        }
    }
}

/// Fold one commit's result into the output and move the rename map back
/// past it.
fn apply(
    repo: &GitRepo,
    sub: Option<&RepoPath>,
    c: CommitOut,
    map: &mut HashMap<BString, Vec<u32>>,
    head_paths: &[RepoPath],
    ctx: &mut Ctx<'_>,
) -> Result<()> {
    let out = &mut ctx.out;
    out.oldest_time = out.oldest_time.min(c.time);
    if c.merge {
        out.merges += 1;
        return Ok(());
    }
    out.blobs_skipped += c.blobs_skipped;
    out.complete &= c.readable;
    let author = ctx.authors.intern(c.author);
    let mut files: Vec<FileStat> = Vec::new();
    for r in &c.changes {
        let new_path = match &r.kind {
            Kind::Added(p) | Kind::Modified(p) | Kind::Renamed(_, p) => Some(p),
            Kind::Deleted(_) => None,
        };
        let targets = new_path.and_then(|p| map.get(p));
        match targets {
            Some(list) if !list.is_empty() => {
                for &i in list {
                    files.push(FileStat {
                        path: head_paths[i as usize].clone(),
                        at_head: true,
                        added: r.added,
                        removed: r.removed,
                    });
                }
            }
            _ => {
                let p = match &r.kind {
                    Kind::Added(p) | Kind::Modified(p) | Kind::Deleted(p) | Kind::Renamed(_, p) => {
                        p
                    }
                };
                if let Some(path) = repo.scoped(p) {
                    files.push(FileStat {
                        path: with_sub(sub, &path)?,
                        at_head: false,
                        added: r.added,
                        removed: r.removed,
                    });
                }
            }
        }
    }
    // Before this commit: an added path held no file (an older file there
    // is another one), and renamed files had their old names. All renames
    // of the commit move together.
    let mut moved = Vec::new();
    for r in c.changes {
        match r.kind {
            Kind::Added(p) => {
                map.remove(&p);
            }
            Kind::Renamed(from, to) => {
                if let Some(list) = map.remove(&to) {
                    moved.push((from, list));
                }
            }
            Kind::Deleted(_) | Kind::Modified(_) => {}
        }
    }
    for (from, list) in moved {
        map.entry(from).or_default().extend(list);
    }
    files.sort_by(|a, b| a.path.cmp(&b.path).then(b.at_head.cmp(&a.at_head)));
    // One path twice in a commit (two old files merged into one `HEAD`
    // path, or a deleted file sharing a name): add them up.
    files.dedup_by(|b, a| {
        if a.path == b.path && a.at_head == b.at_head {
            a.added = a.added.saturating_add(b.added);
            a.removed = a.removed.saturating_add(b.removed);
            true
        } else {
            false
        }
    });
    out.commits.push(CommitInfo {
        id: oid_bytes(&c.id)?,
        time: c.time,
        author,
        lines_counted: c.lines_counted,
        files,
    });
    Ok(())
}

#[derive(Default)]
struct Buffers {
    old: Vec<u8>,
    new: Vec<u8>,
}

/// Line counts of a change, or why there are none.
enum Count {
    Lines(u32, u32),
    /// Binary or an LFS pointer: 0 and 0.
    Binary,
    /// Over the size limit or unreadable: 0 and 0, counted.
    Skipped,
}

/// True when git would call `data` binary, or it is a Git LFS pointer.
pub(crate) fn is_binary(data: &[u8]) -> bool {
    data[..data.len().min(BINARY_PROBE)].contains(&0) || data.starts_with(LFS_HEADER)
}

/// Lines in `data` as git counts them: a last line without a newline
/// counts.
pub(crate) fn line_count(data: &[u8]) -> u32 {
    let n = data.iter().filter(|&&b| b == b'\n').count();
    let n = n + usize::from(data.last().is_some_and(|&b| b != b'\n'));
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Read `id` into `buf` unless it is over `max` bytes. `None` when skipped.
fn load(repo: &gix::Repository, id: gix::ObjectId, max: u64, buf: &mut Vec<u8>) -> Option<()> {
    let header = repo.find_header(id).ok()?;
    if header.size() > max {
        return None;
    }
    let obj = repo.find_object(id).ok()?;
    buf.clear();
    buf.extend_from_slice(&obj.data);
    Some(())
}

/// Lines added and removed from `old` to `new` (either may be absent).
fn count(
    repo: &gix::Repository,
    old: Option<gix::ObjectId>,
    new: Option<gix::ObjectId>,
    max: u64,
    b: &mut Buffers,
) -> Count {
    if old.is_some() && old == new {
        return Count::Lines(0, 0);
    }
    b.old.clear();
    b.new.clear();
    if let Some(o) = old
        && load(repo, o, max, &mut b.old).is_none()
    {
        return Count::Skipped;
    }
    if let Some(n) = new
        && load(repo, n, max, &mut b.new).is_none()
    {
        return Count::Skipped;
    }
    if is_binary(&b.old) || is_binary(&b.new) {
        return Count::Binary;
    }
    if old.is_none() {
        return Count::Lines(line_count(&b.new), 0);
    }
    if new.is_none() {
        return Count::Lines(0, line_count(&b.old));
    }
    use gix::diff::blob::{Algorithm, Diff, InternedInput, sources::byte_lines};
    let input = InternedInput::new(byte_lines(&b.old), byte_lines(&b.new));
    let diff = Diff::compute(Algorithm::Myers, &input);
    Count::Lines(diff.count_additions(), diff.count_removals())
}

/// One commit's time, author and file changes with line counts.
#[allow(clippy::too_many_arguments)]
fn commit_stats(
    scope: &GitRepo,
    repo: &gix::Repository,
    id: gix::ObjectId,
    parent: Option<gix::ObjectId>,
    merge: bool,
    mailmap: Option<&gix::mailmap::Snapshot>,
    opts: &HistoryOptions,
    known: Option<Known>,
    buffers: &mut Buffers,
) -> Result<CommitOut> {
    let commit = repo
        .find_commit(id)
        .map_err(|e| git_err("reading a commit", e))?;
    let time = commit
        .committer()
        .map_err(|e| git_err("reading a committer", e))?
        .seconds();
    let author = author_of(&commit, mailmap)?;
    let mut out = CommitOut {
        id,
        time,
        merge,
        author,
        changes: Vec::new(),
        lines_counted: true,
        blobs_skipped: 0,
        readable: true,
        cached: false,
        encoded: None,
    };
    if merge {
        return Ok(out);
    }
    if let Some(k) = known {
        out.changes = k.changes;
        out.lines_counted = k.lines_counted;
        out.cached = true;
        return Ok(out);
    }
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
    let changes = match repo.diff_tree_to_tree(parent_tree.as_ref(), &tree, rename_options()) {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!(error = %e, "diff without renames");
            out.readable = false;
            repo.diff_tree_to_tree(parent_tree.as_ref(), &tree, gix::diff::Options::default())
                .map_err(|e| git_err("diffing a commit", e))?
        }
    };
    // (kind, old blob, new blob)
    let mut pending: Vec<(Kind, Option<gix::ObjectId>, Option<gix::ObjectId>)> = Vec::new();
    for change in changes {
        use gix::object::tree::diff::ChangeDetached as C;
        let file = |m: gix::object::tree::EntryMode| m.is_blob_or_symlink();
        match change {
            C::Addition {
                location,
                entry_mode,
                id,
                ..
            } if file(entry_mode) => pending.push((Kind::Added(location), None, Some(id))),
            C::Deletion {
                location,
                entry_mode,
                id,
                ..
            } if file(entry_mode) => pending.push((Kind::Deleted(location), Some(id), None)),
            C::Modification {
                location,
                previous_entry_mode,
                previous_id,
                entry_mode,
                id,
            } => match (file(previous_entry_mode), file(entry_mode)) {
                (true, true) => {
                    pending.push((Kind::Modified(location), Some(previous_id), Some(id)))
                }
                (true, false) => pending.push((Kind::Deleted(location), Some(previous_id), None)),
                (false, true) => pending.push((Kind::Added(location), None, Some(id))),
                (false, false) => {}
            },
            C::Rewrite {
                source_location,
                source_entry_mode,
                source_id,
                location,
                entry_mode,
                id,
                copy,
                ..
            } => match (copy, file(source_entry_mode), file(entry_mode)) {
                (false, true, true) => pending.push((
                    Kind::Renamed(source_location, location),
                    Some(source_id),
                    Some(id),
                )),
                (true, _, true) | (false, false, true) => {
                    pending.push((Kind::Added(location), None, Some(id)))
                }
                (false, true, false) => {
                    pending.push((Kind::Deleted(source_location), Some(source_id), None))
                }
                _ => {}
            },
            _ => {}
        }
    }
    // Only changes under the opened folder count, for the limit as well.
    pending.retain(|(kind, ..)| match kind {
        Kind::Added(p) | Kind::Modified(p) | Kind::Deleted(p) => scope.scoped(p).is_some(),
        Kind::Renamed(from, to) => scope.scoped(from).is_some() || scope.scoped(to).is_some(),
    });
    out.lines_counted = pending.len() <= opts.max_files_per_commit;
    for (kind, old, new) in pending {
        let (added, removed) = if out.lines_counted {
            match count(repo, old, new, opts.max_blob_bytes, buffers) {
                Count::Lines(a, r) => (a, r),
                Count::Binary => (0, 0),
                Count::Skipped => {
                    out.blobs_skipped += 1;
                    (0, 0)
                }
            }
        } else {
            (0, 0)
        };
        out.changes.push(Raw {
            kind,
            added,
            removed,
        });
    }
    // A commit read in part (a partial clone, or a blob over the limit or
    // unreadable) is diffed again next time rather than kept as it is.
    if out.readable && out.blobs_skipped == 0 {
        out.encoded = Some(encode_diff(&out, scope, opts));
    }
    Ok(out)
}

/// A commit's changes taken from the diff cache.
struct Known {
    changes: Vec<Raw>,
    lines_counted: bool,
}

/// Version of the diff cache encoding.
const DIFF_VERSION: u8 = 1;

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    put_varint(out, b.len() as u64);
    out.extend_from_slice(b);
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (&b, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(b)
    }

    fn varint(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }

    fn u32(&mut self) -> Option<u32> {
        u32::try_from(self.varint()?).ok()
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = usize::try_from(self.varint()?).ok()?;
        if n > self.0.len() {
            return None;
        }
        let (b, rest) = self.0.split_at(n);
        self.0 = rest;
        Some(b)
    }
}

/// The settings a diff depends on: the encoding version, the walk limits
/// and the opened folder (only changes under it are kept and counted).
fn diff_header(out: &mut Vec<u8>, scope: &GitRepo, opts: &HistoryOptions) {
    out.push(DIFF_VERSION);
    put_varint(out, opts.max_files_per_commit as u64);
    put_varint(out, opts.max_blob_bytes);
    put_bytes(out, scope.prefix.as_bytes());
}

fn encode_diff(c: &CommitOut, scope: &GitRepo, opts: &HistoryOptions) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + c.changes.len() * 48);
    diff_header(&mut out, scope, opts);
    out.push(u8::from(c.lines_counted));
    put_varint(&mut out, c.changes.len() as u64);
    for r in &c.changes {
        match &r.kind {
            Kind::Added(p) => {
                out.push(0);
                put_bytes(&mut out, p);
            }
            Kind::Deleted(p) => {
                out.push(1);
                put_bytes(&mut out, p);
            }
            Kind::Modified(p) => {
                out.push(2);
                put_bytes(&mut out, p);
            }
            Kind::Renamed(from, to) => {
                out.push(3);
                put_bytes(&mut out, from);
                put_bytes(&mut out, to);
            }
        }
        put_varint(&mut out, u64::from(r.added));
        put_varint(&mut out, u64::from(r.removed));
    }
    out
}

/// An entry back to changes; `None` (diff again) for one made under other
/// settings or that does not decode.
fn decode_diff(entry: &[u8], scope: &GitRepo, opts: &HistoryOptions) -> Option<Known> {
    let mut header = Vec::new();
    diff_header(&mut header, scope, opts);
    let rest = entry.strip_prefix(header.as_slice())?;
    let mut r = Reader(rest);
    let lines_counted = match r.byte()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let n = usize::try_from(r.varint()?).ok()?;
    let mut changes = Vec::with_capacity(n.min(4096));
    for _ in 0..n {
        let tag = r.byte()?;
        let path = BString::from(r.bytes()?);
        let kind = match tag {
            0 => Kind::Added(path),
            1 => Kind::Deleted(path),
            2 => Kind::Modified(path),
            3 => Kind::Renamed(path, BString::from(r.bytes()?)),
            _ => return None,
        };
        let added = r.u32()?;
        let removed = r.u32()?;
        changes.push(Raw {
            kind,
            added,
            removed,
        });
    }
    if !r.0.is_empty() {
        return None;
    }
    Some(Known {
        changes,
        lines_counted,
    })
}
