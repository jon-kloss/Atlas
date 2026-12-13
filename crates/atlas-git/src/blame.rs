//! Lines per author for files at `HEAD` (SDD 9, Owners and Knowledge risk).
//!
//! Uses gix's blame on the stored blobs: no filters, no `textconv`, with
//! git's default rename settings so lines are followed across renames.
//! Each line is credited to the author, after the `.mailmap` stored in the
//! `HEAD` tree, of the commit that last changed it. In a shallow clone the
//! boundary commit takes the lines older than it.
//!
//! A blame cannot be stopped from outside once it runs, so the object
//! store it reads through checks the cancel flag and a deadline: when
//! either trips, the next object read fails and the blame ends.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use atlas_core::{AtlasError, RepoPath, Result};

use crate::GitRepo;
use crate::changes::{git_err, rename_settings};
use crate::first_commit::{CANCELLED, clamp_threads};
use crate::history::{Author, author_of, is_binary, mailmap_of};

/// The author index of lines whose author is not in the given table.
pub const UNKNOWN_AUTHOR: u32 = u32::MAX;

/// Settings for [`blame_files`].
#[derive(Clone, Debug)]
pub struct BlameOptions {
    /// Workers; clamped to `1..=`[`crate::MAX_THREADS`].
    pub threads: usize,
    /// Files larger than this at `HEAD` are skipped.
    pub max_blob_bytes: u64,
    /// A file whose blame takes longer is given up. Checked at every object
    /// read, so one long diff of two large blobs can run past it.
    pub time_limit: Duration,
}

impl Default for BlameOptions {
    fn default() -> Self {
        BlameOptions {
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            max_blob_bytes: crate::DEFAULT_MAX_BLOB_BYTES,
            time_limit: Duration::from_secs(10),
        }
    }
}

/// Lines per author of one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileBlame {
    pub path: RepoPath,
    /// Lines in the file at `HEAD`; the sum of `by_author`.
    pub lines: u32,
    /// `(author index, lines)`, sorted by author index.
    /// [`UNKNOWN_AUTHOR`] sorts last.
    pub by_author: Vec<(u32, u32)>,
}

/// What [`blame_files`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlameResult {
    /// Blamed files, sorted by path.
    pub files: Vec<FileBlame>,
    /// Over the size limit, binary, or Git LFS pointers.
    pub skipped: Vec<RepoPath>,
    /// Given up after [`BlameOptions::time_limit`].
    pub timed_out: Vec<RepoPath>,
    /// Not a file at `HEAD`, or the blame failed (logged).
    pub failed: Vec<RepoPath>,
}

/// Why one blame produced nothing.
enum Miss {
    Skipped,
    TimedOut,
    Failed(AtlasError),
    Cancelled,
}

/// Shared, read-only state for blames of one `HEAD`.
struct Setup<'a> {
    head: gix::ObjectId,
    mailmap: Option<gix::mailmap::Snapshot>,
    authors: HashMap<&'a Author, u32>,
    /// Shallow boundary commits.
    boundary: HashSet<gix::ObjectId>,
}

impl<'a> Setup<'a> {
    fn new(repo: &gix::Repository, authors: &'a [Author]) -> Result<Self> {
        let head = repo.head_id().map_err(|e| git_err("reading HEAD", e))?;
        let tree = head
            .object()
            .map_err(|e| git_err("reading HEAD commit", e))?
            .peel_to_tree()
            .map_err(|e| git_err("reading HEAD tree", e))?;
        let mailmap = mailmap_of(repo, &tree);
        let boundary = repo
            .shallow_commits()
            .map_err(|e| git_err("reading shallow commits", e))?
            .map(|c| c.iter().copied().collect())
            .unwrap_or_default();
        Ok(Setup {
            boundary,
            head: head.detach(),
            mailmap,
            authors: authors
                .iter()
                .enumerate()
                .map(|(i, a)| (a, i as u32))
                .collect(),
        })
    }
}

/// Lines per author of the file `path` (relative to the opened folder) at
/// `HEAD`, as `(author index into authors, lines)` sorted by index. A
/// binary file, an LFS pointer and an empty file give no lines.
pub fn blame_file(repo: &GitRepo, path: &RepoPath, authors: &[Author]) -> Result<Vec<(u32, u32)>> {
    let local = repo.inner.to_thread_local();
    let setup = Setup::new(&local, authors)?;
    let never = AtomicBool::new(false);
    match blame_one(repo, &local, &setup, path, u64::MAX, None, &never) {
        Ok(b) => Ok(b.by_author),
        Err(Miss::Skipped) => Ok(Vec::new()),
        Err(Miss::Failed(e)) => Err(e),
        Err(Miss::TimedOut | Miss::Cancelled) => Err(AtlasError::Git(CANCELLED.into())),
    }
}

/// Blame `paths` on `opts.threads` workers. `progress` gets the number of
/// files done. Setting `cancel` stops with an error whose message is
/// [`CANCELLED`]; the blames running end at their next object read.
pub fn blame_files(
    repo: &GitRepo,
    paths: &[RepoPath],
    authors: &[Author],
    opts: &BlameOptions,
    progress: &dyn Fn(u64),
    cancel: &AtomicBool,
) -> Result<BlameResult> {
    let mut sorted: Vec<&RepoPath> = paths.iter().collect();
    sorted.sort();
    sorted.dedup();
    let local = repo.inner.to_thread_local();
    let setup = Setup::new(&local, authors)?;
    let next = AtomicU64::new(0);
    let threads = clamp_threads(opts.threads).min(sorted.len().max(1));
    let (tx, rx) = mpsc::channel::<(usize, std::result::Result<FileBlame, Miss>)>();
    let mut slots: Vec<Option<std::result::Result<FileBlame, Miss>>> = Vec::new();
    slots.resize_with(sorted.len(), || None);
    let failed_start = Mutex::new(None::<String>);
    std::thread::scope(|scope| {
        let mut started = 0;
        for _ in 0..threads {
            let tx = tx.clone();
            let (sorted, setup, next) = (&sorted, &setup, &next);
            let spawned = std::thread::Builder::new().spawn_scoped(scope, move || {
                let mut r = repo.inner.to_thread_local();
                r.object_cache_size_if_unset(8 * 1024 * 1024);
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                    if i >= sorted.len() {
                        break;
                    }
                    let result = if cancel.load(Ordering::Relaxed) {
                        Err(Miss::Cancelled)
                    } else {
                        let deadline = Instant::now() + opts.time_limit;
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            blame_one(
                                repo,
                                &r,
                                setup,
                                sorted[i],
                                opts.max_blob_bytes,
                                Some(deadline),
                                cancel,
                            )
                        }))
                        .unwrap_or_else(|_| {
                            Err(Miss::Failed(AtlasError::Git("the blame panicked".into())))
                        })
                    };
                    if tx.send((i, result)).is_err() {
                        break;
                    }
                }
            });
            match spawned {
                Ok(_) => started += 1,
                Err(e) if started == 0 => {
                    *failed_start.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
                    break;
                }
                Err(_) => break,
            }
        }
        drop(tx);
        let mut done = 0u64;
        for (i, result) in rx {
            slots[i] = Some(result);
            done += 1;
            progress(done);
        }
    });
    if let Some(e) = failed_start.into_inner().unwrap_or_else(|p| p.into_inner()) {
        return Err(AtlasError::Git(format!(
            "could not start a blame worker: {e}"
        )));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(AtlasError::Git(CANCELLED.into()));
    }
    let mut out = BlameResult::default();
    for (path, slot) in sorted.into_iter().zip(slots) {
        match slot {
            Some(Ok(b)) => out.files.push(b),
            Some(Err(Miss::Skipped)) => out.skipped.push(path.clone()),
            Some(Err(Miss::TimedOut)) => out.timed_out.push(path.clone()),
            Some(Err(Miss::Failed(e))) => {
                tracing::warn!(path = %path.display(), error = %e, "blame failed");
                out.failed.push(path.clone());
            }
            Some(Err(Miss::Cancelled)) | None => return Err(AtlasError::Git(CANCELLED.into())),
        }
    }
    Ok(out)
}

/// An object store that fails every read once `cancel` is set or the
/// deadline has passed, so a running blame ends. It also shows the
/// boundary commits of a shallow clone without parents, so blame stops
/// there and credits them, as git does.
struct Guarded<'a, T> {
    inner: T,
    boundary: &'a HashSet<gix::ObjectId>,
    deadline: Option<Instant>,
    cancel: &'a AtomicBool,
    tripped: Cell<Option<bool>>,
}

impl<T> Guarded<'_, T> {
    /// `Some(true)` when cancelled, `Some(false)` when out of time.
    fn check(&self) -> gix::Result<()> {
        if self.tripped.get().is_none() {
            if self.cancel.load(Ordering::Relaxed) {
                self.tripped.set(Some(true));
            } else if let Some(d) = self.deadline
                && Instant::now() >= d
            {
                self.tripped.set(Some(false));
            }
        }
        if self.tripped.get().is_some() {
            use gix::error::ErrorExt;
            return Err(gix::error::message("blame stopped").raise());
        }
        Ok(())
    }
}

impl<T: gix::objs::Find> gix::objs::Find for Guarded<'_, T> {
    fn try_find<'b>(
        &self,
        id: &gix::oid,
        buffer: &'b mut Vec<u8>,
    ) -> gix::Result<Option<gix::objs::Data<'b>>> {
        self.check()?;
        if !self.boundary.contains(id) {
            return self.inner.try_find(id, buffer);
        }
        let (kind, hash, data) = match self.inner.try_find(id, buffer)? {
            None => return Ok(None),
            Some(d) => (d.kind, d.object_hash, d.data.to_vec()),
        };
        buffer.clear();
        if kind == gix::object::Kind::Commit {
            buffer.extend_from_slice(&without_parents(&data));
        } else {
            buffer.extend_from_slice(&data);
        }
        Ok(Some(gix::objs::Data::new(buffer, kind, hash)))
    }
}

/// A raw commit with its `parent` header lines removed.
fn without_parents(commit: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(commit.len());
    let mut in_header = true;
    for line in commit.split_inclusive(|&b| b == b'\n') {
        if in_header && line == b"\n" {
            in_header = false;
        }
        if in_header && line.starts_with(b"parent ") {
            continue;
        }
        out.extend_from_slice(line);
    }
    out
}

impl<T: gix::objs::FindHeader> gix::objs::FindHeader for Guarded<'_, T> {
    fn try_header(&self, id: &gix::oid) -> gix::Result<Option<gix::objs::Header>> {
        self.check()?;
        self.inner.try_header(id)
    }
}

fn blame_one(
    repo: &GitRepo,
    local: &gix::Repository,
    setup: &Setup<'_>,
    path: &RepoPath,
    max_bytes: u64,
    deadline: Option<Instant>,
    cancel: &AtomicBool,
) -> std::result::Result<FileBlame, Miss> {
    let fail = |what: &str, e: &dyn std::fmt::Display| Miss::Failed(git_err(what, e));
    // The work-tree path.
    let mut wt = repo.prefix.as_bytes().to_vec();
    if !wt.is_empty() {
        wt.push(b'/');
    }
    wt.extend_from_slice(path.as_bytes());
    let tree = local
        .find_commit(setup.head)
        .and_then(|c| c.tree())
        .map_err(|e| fail("reading HEAD tree", &e))?;
    let entry = tree
        .lookup_entry(wt.split(|&b| b == b'/'))
        .map_err(|e| fail("finding the file at HEAD", &e))?
        .ok_or_else(|| {
            Miss::Failed(AtlasError::Git(format!(
                "not a file at HEAD: {}",
                path.display()
            )))
        })?;
    if !entry.mode().is_blob_or_symlink() {
        return Err(Miss::Failed(AtlasError::Git(format!(
            "not a file at HEAD: {}",
            path.display()
        ))));
    }
    let header = local
        .find_header(entry.object_id())
        .map_err(|e| fail("reading a blob header", &e))?;
    if header.size() > max_bytes {
        return Err(Miss::Skipped);
    }
    let blob = local
        .find_object(entry.object_id())
        .map_err(|e| fail("reading a blob", &e))?;
    if is_binary(&blob.data) {
        return Err(Miss::Skipped);
    }
    if blob.data.is_empty() {
        return Ok(FileBlame {
            path: path.clone(),
            lines: 0,
            by_author: Vec::new(),
        });
    }
    drop(blob);

    let mut cache = local
        .diff_resource_cache_for_tree_diff()
        .map_err(|e| fail("preparing the blame", &e))?;
    // Parents come from the commit objects, so boundaries are seen.
    let graph = if setup.boundary.is_empty() {
        local.commit_graph_if_enabled().ok().flatten()
    } else {
        None
    };
    let odb = Guarded {
        inner: &local.objects,
        boundary: &setup.boundary,
        deadline,
        cancel,
        tripped: Cell::new(None),
    };
    let options = gix::blame::Options {
        diff_algorithm: gix::diff::blob::Algorithm::Myers,
        ranges: Default::default(),
        since: None,
        rewrites: Some(rename_settings()),
        debug_track_path: false,
    };
    let outcome = gix::blame::file(
        &odb,
        gix::blame::Start::Commit(setup.head),
        graph,
        &mut cache,
        gix::bstr::BStr::new(&wt),
        options,
    );
    let outcome = match (outcome, odb.tripped.get()) {
        (_, Some(true)) => return Err(Miss::Cancelled),
        (_, Some(false)) => return Err(Miss::TimedOut),
        (Ok(o), None) => o,
        (Err(e), None) => return Err(fail("blaming a file", &e)),
    };

    let mut by_commit: HashMap<gix::ObjectId, u32> = HashMap::new();
    let mut counts: HashMap<u32, u32> = HashMap::new();
    let mut lines = 0u32;
    for e in &outcome.entries {
        let author = match by_commit.get(&e.commit_id) {
            Some(&a) => a,
            None => {
                let commit = local
                    .find_commit(e.commit_id)
                    .map_err(|e| fail("reading a commit", &e))?;
                let who = author_of(&commit, setup.mailmap.as_ref()).map_err(Miss::Failed)?;
                let a = setup.authors.get(&who).copied().unwrap_or(UNKNOWN_AUTHOR);
                by_commit.insert(e.commit_id, a);
                a
            }
        };
        let n = e.len.get();
        *counts.entry(author).or_insert(0) += n;
        lines += n;
    }
    let mut by_author: Vec<(u32, u32)> = counts.into_iter().collect();
    by_author.sort_unstable();
    Ok(FileBlame {
        path: path.clone(),
        lines,
        by_author,
    })
}
