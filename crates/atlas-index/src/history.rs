//! Git history in the store (SDD 18.2 stage 6; story #314): one `history`
//! row per file and commit, the `author` table, blame lines per author, three
//! per-file metrics and the changes-with edges.
//!
//! This is separate from the first-commit pass of the cold index, which the
//! layout depends on and which stays as it is. [`index_history`] reads the
//! files from the store the cold index wrote, so run it after
//! [`crate::index_cold`] (or on a store an [`crate::IndexSession`] keeps).
//!
//! What is stored:
//!
//! - `history`: one row per file at `HEAD` (renames followed) and
//!   non-merge commit; times as git has them, no windows applied.
//! - `author`: keyed by (mailmapped name, email). Ids are 1, 2, ... in
//!   (name, email) order on a first run and **kept** on later runs, so the
//!   ids in `history` and `blame` stay valid; new authors take the next ids.
//! - Metrics `LastCommitTime`, `CommitCount`, `AuthorCount` per file with
//!   history (all time).
//! - `ChangesWith` edges: one per qualifying pair, `src` the path that
//!   sorts first, `count` the shared commits, confidence `Exact` (a measured
//!   fact; open question Q20), no sites.
//! - Blame (`BlameMode::All`): `blame` rows and `BlameLines` and
//!   `TopAuthorLines` for source, test, config, data and doc files that are
//!   in git and are not generated, vendored, minified, links or LFS
//!   pointers. Lines of an unknown author are not stored.
//! - `meta`: `history_state` (`none` or `walked`), `history_head`,
//!   `history_complete`, `history_oldest_time`, `blame_complete`.
//!
//! - `history_diff`: the walk's diff of each non-merge commit, by commit id
//!   (story #613), so the next run diffs only commits it has not seen.
//!
//! A run on a moved `HEAD` walks the commit graph again but diffs only the
//! commits missing from `history_diff` (the diffs are the cost); renames,
//! authors after the current `.mailmap`, rows, metrics and changes-with are
//! then worked out from every commit as a full walk does, so the stored
//! result is the same as one full run. Diffs of commits no longer reachable
//! are dropped. Blame is saved too: when the stored head is an ancestor of
//! the new one, only files whose commit count or newest commit changed, or
//! that have no blame yet, are blamed again. Any other move (a rebase, an
//! unrelated branch) clears authors and blame and starts over; rewritten
//! commits have new ids, so they are diffed again.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use atlas_core::{
    AtlasError, EdgeKind, FileKind, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Result,
};
use atlas_git::{BlameOptions, UNKNOWN_AUTHOR};
use atlas_graph::schema::meta_key;
use atlas_graph::{EdgeRow, HistoryRow, Store};

use crate::cold::{hex, unhex20};

/// History rows written per batch.
const ROW_BATCH: usize = 50_000;

/// Files blamed per batch: one transaction, one `BlameProgress`.
pub const BLAME_BATCH: usize = 256;

/// Whether to blame files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlameMode {
    Off,
    All,
}

/// Settings for [`index_history`].
#[derive(Clone, Debug)]
pub struct HistoryOptions {
    /// Walk and blame workers; 0 is taken as 1.
    pub threads: usize,
    pub blame: BlameMode,
}

impl Default for HistoryOptions {
    fn default() -> Self {
        HistoryOptions {
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            blame: BlameMode::Off,
        }
    }
}

/// What [`index_history`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HistoryRun {
    /// No git, or no commit: `history_state = none`.
    #[default]
    NoGit,
    /// `HEAD` had not moved and nothing was asked that was not stored.
    UpToDate,
    /// Everything was stored again.
    Full,
    /// `HEAD` moved forward: stored again, blame only for changed files.
    Incremental,
}

/// Events of [`index_history`], in order; the last is `Finished` or `Failed`.
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryEvent {
    Started,
    /// Commits read so far.
    Progress {
        commits: u64,
    },
    BlameProgress {
        done: u64,
        total: u64,
    },
    Finished(HistorySummary),
    Failed(AtlasError),
}

/// Counts and times of one run. Timings are for reports, never stored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistorySummary {
    pub run: HistoryRun,
    /// Non-merge commits read; 0 when nothing was walked.
    pub commits: u64,
    /// Of `commits`, those whose diff came from `history_diff` rather than
    /// being diffed again.
    pub reused: u64,
    /// `history` rows stored.
    pub rows: u64,
    /// `author` rows stored.
    pub authors: u64,
    /// `ChangesWith` edges stored.
    pub pairs: u64,
    /// Files with blame rows stored.
    pub blamed_files: u64,
    /// False for a shallow or partial history, or no git.
    pub complete: bool,
    /// Oldest committer time seen; 0 when there is none.
    pub oldest_time: i64,
    pub walk_ms: f64,
    pub write_ms: f64,
    pub blame_ms: f64,
}

fn cancelled() -> AtlasError {
    AtlasError::Invalid(crate::CANCELLED.into())
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

/// Store the git history of `root` in `store`. See the module docs.
///
/// Sends `Started`, then `Progress` and `BlameProgress`, then `Finished`, or
/// `Failed` and the same error. Setting `cancel` ends the run with an error
/// for which [`crate::is_cancelled`] is true: before the walk is done nothing
/// is written; during blame the history and the blame of earlier batches
/// stay, and `blame_complete` is 0.
pub fn index_history(
    root: &Path,
    opts: &HistoryOptions,
    store: &mut Store,
    events: &dyn Fn(HistoryEvent),
    cancel: &AtomicBool,
) -> Result<HistorySummary> {
    events(HistoryEvent::Started);
    match run(root, opts, store, events, cancel) {
        Ok(s) => {
            events(HistoryEvent::Finished(s.clone()));
            Ok(s)
        }
        Err(e) => {
            events(HistoryEvent::Failed(e.clone()));
            Err(e)
        }
    }
}

/// One stored file the run cares about.
struct FileInfo {
    id: NodeId,
    blameable: bool,
}

fn blameable(flags: NodeFlags, subkind: atlas_core::Subkind) -> bool {
    let bad = NodeFlags::GENERATED
        | NodeFlags::VENDORED
        | NodeFlags::LFS_POINTER
        | NodeFlags::MINIFIED
        | NodeFlags::SYMLINK
        | NodeFlags::VIA_LINK;
    if flags.bits() & bad.bits() != 0 {
        return false;
    }
    matches!(
        subkind.file_kind(NodeKind::File),
        Some(FileKind::Source | FileKind::Test | FileKind::Config | FileKind::Data | FileKind::Doc)
    )
}

fn run(
    root: &Path,
    opts: &HistoryOptions,
    store: &mut Store,
    events: &dyn Fn(HistoryEvent),
    cancel: &AtomicBool,
) -> Result<HistorySummary> {
    let started = Instant::now();
    let mut sum = HistorySummary::default();
    let head = match atlas_git::open(root)? {
        Some(repo) => repo.info()?.head.map(|h| (repo, h)),
        None => None,
    };
    let Some((repo, head)) = head else {
        let mut stale: Vec<NodeId> = Vec::new();
        for key in [
            MetricKey::CommitCount,
            MetricKey::LastCommitTime,
            MetricKey::AuthorCount,
            MetricKey::BlameLines,
            MetricKey::TopAuthorLines,
        ] {
            stale.extend(store.metrics(key)?.into_iter().map(|(n, _)| n));
        }
        stale.sort();
        stale.dedup();
        store.write(|w| {
            w.clear_history()?;
            w.clear_authors()?;
            w.clear_blame()?;
            w.delete_edges_of_kind(EdgeKind::ChangesWith)?;
            w.clear_history_diffs()?;
            delete_all_history_metrics(w, &stale)?;
            clear_blame_metrics(w, &stale)?;
            w.set_meta(meta_key::HISTORY_STATE, "none")?;
            w.set_meta(meta_key::HISTORY_COMPLETE, "0")?;
            w.set_meta(meta_key::BLAME_COMPLETE, "0")
        })?;
        return Ok(sum);
    };
    let head_hex = hex(&head);
    let blame_on = opts.blame == BlameMode::All;

    let stored_head = store
        .meta(meta_key::HISTORY_HEAD)?
        .filter(|_| {
            store
                .meta(meta_key::HISTORY_STATE)
                .ok()
                .flatten()
                .as_deref()
                == Some("walked")
        })
        .and_then(|h| unhex20(&h));
    let blame_done = store.meta(meta_key::BLAME_COMPLETE)?.as_deref() == Some("1");
    let file_count: i64 = store
        .raw_connection()
        .query_row(
            "SELECT count(*) FROM node WHERE kind = ?1",
            [NodeKind::File.value()],
            |r| r.get(0),
        )
        .map_err(|e| AtlasError::Store(e.to_string()))?;
    let same_files =
        store.meta(meta_key::HISTORY_FILES)?.as_deref() == Some(file_count.to_string().as_str());
    if stored_head == Some(head) && same_files && (!blame_on || blame_done) {
        sum.run = HistoryRun::UpToDate;
        sum.rows = store.history_count()?;
        sum.authors = store.authors()?.len() as u64;
        sum.blamed_files = store.blamed_files()?.len() as u64;
        sum.complete = store.meta(meta_key::HISTORY_COMPLETE)?.as_deref() == Some("1");
        sum.oldest_time = store
            .meta(meta_key::HISTORY_OLDEST_TIME)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        sum.pairs = store
            .raw_connection()
            .query_row(
                "SELECT count(*) FROM edge WHERE kind = ?1",
                [EdgeKind::ChangesWith.value()],
                |r| r.get::<_, i64>(0),
            )
            .map_err(|e| AtlasError::Store(e.to_string()))? as u64;
        return Ok(sum);
    }
    let ancestor = match stored_head {
        Some(old) => is_ancestor(&repo, old, head)?,
        None => false,
    };

    // The files the store knows, by path.
    let mut files: HashMap<RepoPath, FileInfo> = HashMap::new();
    store.for_each_node(&[NodeKind::File], |n| {
        files.insert(
            n.path,
            FileInfo {
                id: n.id,
                blameable: blameable(n.flags, n.subkind),
            },
        );
    })?;

    // Walk.
    let walk_opts = atlas_git::HistoryOptions {
        threads: opts.threads.max(1),
        ..Default::default()
    };
    let known = store.history_diffs()?;
    let atlas_git::CachedWalk {
        history: walked,
        new_diffs,
        reused,
    } = atlas_git::walk_history_cached(
        &repo,
        &walk_opts,
        &known,
        &|n| events(HistoryEvent::Progress { commits: n }),
        cancel,
    )
    .map_err(|e| match e {
        AtlasError::Git(m) if m == atlas_git::CANCELLED => cancelled(),
        e => e,
    })?;
    let reachable: HashSet<[u8; 20]> = walked.commits.iter().map(|c| c.id).collect();
    drop(known);
    sum.walk_ms = ms(started);
    sum.commits = walked.commits.len() as u64;
    sum.reused = reused;
    sum.complete = walked.complete;
    sum.oldest_time = if walked.oldest_time == i64::MAX {
        0
    } else {
        walked.oldest_time
    };
    sum.run = if ancestor {
        HistoryRun::Incremental
    } else {
        HistoryRun::Full
    };

    // Stored state before the writes.
    let old_count: HashMap<NodeId, f64> =
        store.metrics(MetricKey::CommitCount)?.into_iter().collect();
    let old_last: HashMap<NodeId, f64> = store
        .metrics(MetricKey::LastCommitTime)?
        .into_iter()
        .collect();
    let old_authors = if ancestor {
        store.authors()?
    } else {
        Vec::new()
    };

    // Authors: keep stored ids on an ancestor move, take the next after them.
    let mut author_ids: HashMap<(String, String), u32> = old_authors
        .iter()
        .map(|a| ((a.name.clone(), a.email.clone()), a.id))
        .collect();
    let mut next_id = old_authors.iter().map(|a| a.id).max().unwrap_or(0) + 1;
    let mut author_map: Vec<u32> = Vec::with_capacity(walked.authors.len());
    let mut new_authors: Vec<(u32, &str, &str)> = Vec::new();
    for a in &walked.authors {
        let key = (a.name.clone(), a.email.clone());
        let id = *author_ids.entry(key).or_insert_with(|| {
            let id = next_id;
            next_id += 1;
            new_authors.push((id, a.name.as_str(), a.email.as_str()));
            id
        });
        author_map.push(id);
    }

    // History rows and per-file stats, in walk order.
    let write_start = Instant::now();
    #[derive(Default)]
    struct Stat {
        last: i64,
        count: u32,
        authors: HashSet<u32>,
    }
    let mut stats: HashMap<NodeId, Stat> = HashMap::new();
    let mut batch: Vec<HistoryRow> = Vec::with_capacity(ROW_BATCH);
    let mut rows_total = 0u64;
    store.write(|w| {
        w.clear_history()?;
        if !ancestor {
            w.clear_authors()?;
        }
        w.replace_authors(&new_authors)?;
        for c in &walked.commits {
            let author = author_map[c.author as usize];
            for f in c.files.iter().filter(|f| f.at_head) {
                let Some(info) = files.get(&f.path) else {
                    continue;
                };
                batch.push(HistoryRow {
                    file: info.id,
                    commit_time: c.time,
                    author,
                    added: f.added,
                    removed: f.removed,
                });
                let s = stats.entry(info.id).or_insert_with(|| Stat {
                    last: i64::MIN,
                    ..Default::default()
                });
                s.last = s.last.max(c.time);
                s.count += 1;
                s.authors.insert(author);
                if batch.len() >= ROW_BATCH {
                    rows_total += batch.len() as u64;
                    w.append_history(&batch)?;
                    batch.clear();
                }
            }
        }
        rows_total += batch.len() as u64;
        w.append_history(&batch)?;

        // Metrics; a file that lost its history loses them.
        let gone: Vec<NodeId> = old_count
            .keys()
            .chain(old_last.keys())
            .filter(|id| !stats.contains_key(id))
            .copied()
            .collect();
        delete_all_history_metrics(w, &gone)?;
        let mut metrics = Vec::with_capacity(stats.len() * 3);
        let mut ids: Vec<&NodeId> = stats.keys().collect();
        ids.sort();
        for id in ids {
            let s = &stats[id];
            metrics.push((*id, MetricKey::LastCommitTime, s.last as f64));
            metrics.push((*id, MetricKey::CommitCount, f64::from(s.count)));
            metrics.push((*id, MetricKey::AuthorCount, s.authors.len() as f64));
        }
        w.set_metrics(&metrics)?;

        // Changes with.
        let live: Vec<RepoPath> = files.keys().cloned().collect();
        let pairs = atlas_git::cochange(&walked, &live);
        w.delete_edges_of_kind(EdgeKind::ChangesWith)?;
        let edges: Vec<EdgeRow> = pairs
            .iter()
            .filter_map(|p| {
                Some(EdgeRow {
                    src: files.get(&p.a)?.id,
                    dst: files.get(&p.b)?.id,
                    kind: EdgeKind::ChangesWith,
                    confidence: atlas_core::Confidence::Exact,
                    count: p.shared,
                })
            })
            .collect();
        sum.pairs = edges.len() as u64;
        w.upsert_edges(&edges)?;
        w.update_history_diffs(&reachable, &new_diffs)?;

        if !ancestor || !blame_on {
            // Blame of another history, or of files this run changed with
            // blame off (a run with nothing to do returned early), is stale.
            w.clear_blame()?;
            clear_blame_metrics(
                w,
                &stats
                    .keys()
                    .chain(old_count.keys())
                    .copied()
                    .collect::<Vec<_>>(),
            )?;
            w.set_meta(meta_key::BLAME_COMPLETE, "0")?;
        }
        w.set_meta(meta_key::HISTORY_STATE, "walked")?;
        // Blame is stale until this run's blame finishes.
        w.set_meta(meta_key::BLAME_COMPLETE, "0")?;
        w.set_meta(meta_key::HISTORY_FILES, &files.len().to_string())?;
        w.set_meta(meta_key::HISTORY_HEAD, &head_hex)?;
        w.set_meta(
            meta_key::HISTORY_COMPLETE,
            if walked.complete { "1" } else { "0" },
        )?;
        w.set_meta(meta_key::HISTORY_OLDEST_TIME, &sum.oldest_time.to_string())
    })?;
    sum.rows = rows_total;
    sum.authors = store.authors()?.len() as u64;
    sum.write_ms = ms(write_start);

    if blame_on {
        let blame_start = Instant::now();
        let with_history: HashSet<NodeId> = stats.keys().copied().collect();
        let r = blame(
            &BlameInput {
                repo: &repo,
                walked: &walked,
                author_map: &author_map,
                files: &files,
                with_history: &with_history,
                old_count: &old_count,
                old_last: &old_last,
                ancestor,
            },
            opts,
            store,
            events,
            cancel,
        );
        sum.blame_ms = ms(blame_start);
        sum.blamed_files = store.blamed_files()?.len() as u64;
        r?;
    } else {
        sum.blamed_files = store.blamed_files()?.len() as u64;
    }
    Ok(sum)
}

fn delete_all_history_metrics(w: &mut atlas_graph::WriteTx<'_>, ids: &[NodeId]) -> Result<()> {
    w.delete_metrics(
        ids,
        &[
            MetricKey::LastCommitTime,
            MetricKey::CommitCount,
            MetricKey::AuthorCount,
        ],
    )
}

fn clear_blame_metrics(w: &mut atlas_graph::WriteTx<'_>, ids: &[NodeId]) -> Result<()> {
    w.delete_metrics(ids, &[MetricKey::BlameLines, MetricKey::TopAuthorLines])
}

/// Whether `old` is `new` or one of its ancestors.
fn is_ancestor(repo: &atlas_git::GitRepo, old: [u8; 20], new: [u8; 20]) -> Result<bool> {
    if old == new {
        return Ok(true);
    }
    // First-parent chain only: a stored head reachable through a merge's
    // second parent counts as rewritten and starts over, which is safe.
    Ok(atlas_git::first_parent_chain(repo, new, usize::MAX)?.contains(&old))
}

struct BlameInput<'a> {
    repo: &'a atlas_git::GitRepo,
    walked: &'a atlas_git::History,
    author_map: &'a [u32],
    files: &'a HashMap<RepoPath, FileInfo>,
    /// Files that have history rows.
    with_history: &'a HashSet<NodeId>,
    /// Metric values before this run, to find the files it changed.
    old_count: &'a HashMap<NodeId, f64>,
    old_last: &'a HashMap<NodeId, f64>,
    ancestor: bool,
}

fn blame(
    inp: &BlameInput<'_>,
    opts: &HistoryOptions,
    store: &mut Store,
    events: &dyn Fn(HistoryEvent),
    cancel: &AtomicBool,
) -> Result<()> {
    let BlameInput {
        repo,
        walked,
        author_map,
        files,
        with_history,
        old_count,
        old_last,
        ancestor,
    } = *inp;
    let blamed: HashSet<NodeId> = store.blamed_files()?.into_iter().collect();
    let new_count: HashMap<NodeId, f64> =
        store.metrics(MetricKey::CommitCount)?.into_iter().collect();
    let new_last: HashMap<NodeId, f64> = store
        .metrics(MetricKey::LastCommitTime)?
        .into_iter()
        .collect();
    let mut todo: Vec<(RepoPath, NodeId)> = Vec::new();
    let mut stale: Vec<NodeId> = Vec::new();
    for (path, info) in files {
        let wanted = info.blameable && with_history.contains(&info.id);
        if !wanted {
            if blamed.contains(&info.id) {
                stale.push(info.id);
            }
            continue;
        }
        let touched = !ancestor
            || !blamed.contains(&info.id)
            || old_count.get(&info.id) != new_count.get(&info.id)
            || old_last.get(&info.id) != new_last.get(&info.id);
        if touched {
            todo.push((path.clone(), info.id));
        }
    }
    // Rows of nodes the store no longer has.
    let live_ids: HashSet<NodeId> = files.values().map(|i| i.id).collect();
    stale.extend(blamed.iter().filter(|id| !live_ids.contains(id)));
    stale.sort();
    todo.sort();
    store.write(|w| {
        // Rows of deleted files cannot be named by id (story #385).
        w.delete_orphans()?;
        for id in &stale {
            w.replace_blame(*id, &[])?;
        }
        clear_blame_metrics(w, &stale)
    })?;

    let total = todo.len() as u64;
    let bopts = BlameOptions {
        threads: opts.threads.max(1),
        ..Default::default()
    };
    let mut done = 0u64;
    events(HistoryEvent::BlameProgress { done, total });
    for chunk in todo.chunks(BLAME_BATCH) {
        if cancel.load(Ordering::Relaxed) {
            store.write(|w| w.set_meta(meta_key::BLAME_COMPLETE, "0"))?;
            return Err(cancelled());
        }
        let paths: Vec<RepoPath> = chunk.iter().map(|(p, _)| p.clone()).collect();
        let result = atlas_git::blame_files(repo, &paths, &walked.authors, &bopts, &|_| {}, cancel)
            .map_err(|e| match e {
                AtlasError::Git(m) if m == atlas_git::CANCELLED => cancelled(),
                e => e,
            });
        let result = match result {
            Ok(r) => r,
            Err(e) => {
                store.write(|w| w.set_meta(meta_key::BLAME_COMPLETE, "0"))?;
                return Err(e);
            }
        };
        let by_path: HashMap<&RepoPath, NodeId> = chunk.iter().map(|(p, i)| (p, *i)).collect();
        let blamed_now: HashSet<&RepoPath> = result.files.iter().map(|f| &f.path).collect();
        store.write(|w| {
            let mut metrics = Vec::new();
            let mut gone = Vec::new();
            for f in &result.files {
                let Some(&id) = by_path.get(&f.path) else {
                    continue;
                };
                let by: Vec<(u32, u32)> = f
                    .by_author
                    .iter()
                    .filter(|(a, _)| *a != UNKNOWN_AUTHOR)
                    .map(|(a, n)| (author_map[*a as usize], *n))
                    .collect();
                w.replace_blame(id, &by)?;
                let sum: u64 = by.iter().map(|(_, n)| u64::from(*n)).sum();
                let top = by.iter().map(|(_, n)| *n).max().unwrap_or(0);
                metrics.push((id, MetricKey::BlameLines, sum as f64));
                metrics.push((id, MetricKey::TopAuthorLines, f64::from(top)));
            }
            // A file skipped or failed this time has no blame now.
            for (p, id) in chunk {
                if !blamed_now.contains(p) {
                    w.replace_blame(*id, &[])?;
                    gone.push(*id);
                }
            }
            clear_blame_metrics(w, &gone)?;
            w.set_metrics(&metrics)
        })?;
        done += chunk.len() as u64;
        events(HistoryEvent::BlameProgress { done, total });
    }
    store.write(|w| w.set_meta(meta_key::BLAME_COMPLETE, "1"))
}
