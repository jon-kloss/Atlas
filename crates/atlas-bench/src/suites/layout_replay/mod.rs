//! `layout-replay`: the M1 layout stability gate (SDD 20, 23.1, 23.3,
//! decision 0030). Replays the last N first-parent commits of a repository
//! (500 by default) through the real pipeline pieces and reports the
//! largest share of plots moved in any window of 100 commits against the
//! 2% budget.
//!
//! Per commit, read from git objects with nothing checked out
//! ([`source`]): the indexed files, their kind and measure; ids by the
//! identity rules (`atlas_core::identity::assign_files`, with git's renames
//! and BLAKE3 content hashes); units (`atlas_walk::discover_units`) and the
//! district plan (`atlas_layout::plan_tree`); the change batch between the
//! two plans ([`plan`]); one `Replay::step`.
//!
//! The starting tree is the commit N commits before `HEAD`, surveyed once.
//! First-commit times for its files come from a first-parent walk back
//! through the fetched history (the time of the commit that added the path,
//! following renames; files older than the fetched history get the oldest
//! fetched commit's time). Files added later get their commit's author time.
//!
//! The district plan stays as surveyed (the issue's assumption for SDD 4.1
//! regrouping): units found later join the plan only over new folders; a
//! unit that appears over files already placed, or whose arrival would
//! regroup the plan (SDD 4.1: one unit, or more than 24), is deferred to a
//! re-survey and counted.
//!
//! Reports hold counts, commit ids and the repository's folder name only:
//! never file contents or paths.

pub mod plan;
pub mod source;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::Instant;

use anyhow::{Context as _, Result, anyhow, bail};
use atlas_core::identity::{Known, Rename, Seen, assign_files};
use atlas_core::{NodeId, NodeKind, RepoPath};
use atlas_git::FileChange;
use atlas_layout::{
    ContainerIn, FileIn, GATE_PERCENT, GATE_WINDOW, Grouping, LiveLayout, Measure, Replay,
    ReplayReport, Share, UnitRef, WindowCount, plan_tree,
};
use atlas_parse::Queries;

use crate::{Budget, Comparison, Context, Measurement, Report, Suite};
use source::{Indexed, Oid, Reader, Skipped};

pub struct LayoutReplay;

/// Commits replayed when `--commits` is not given (SDD 23.1).
pub const DEFAULT_COMMITS: usize = 500;

/// Most commits a run accepts.
pub const MAX_COMMITS: usize = 100_000;

/// Commits listed per window as the largest contributors.
const TOP_COMMITS: usize = 5;

/// A file as the replay knows it.
#[derive(Clone, Debug)]
struct FileState {
    path: RepoPath,
    measure: Measure,
    first_commit: i64,
    hash: Option<[u8; 32]>,
}

/// One commit whose unit set changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitChange {
    pub commit: usize,
    pub sha: String,
    pub added: usize,
    pub removed: usize,
    /// Units found over files already placed, left out of the plan until a
    /// re-survey (first commit each was found).
    pub deferred: usize,
    /// Files whose container changed while their folder did not.
    pub plan_moves: usize,
}

/// One window, with the commits that moved the most files in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowDetail {
    pub start: usize,
    pub end: usize,
    pub start_sha: String,
    pub end_sha: String,
    pub moved: u64,
    pub plots: u64,
    /// (commit number, sha, files moved by that commit), most first.
    pub top_commits: Vec<(usize, String, usize)>,
}

/// What one replay measured.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplayRun {
    pub repo_name: String,
    pub head: String,
    pub start: String,
    /// Commits on the first-parent chain at `HEAD` in the checkout.
    pub history: usize,
    pub report: ReplayReport,
    pub worst_gate: Option<WindowDetail>,
    pub worst_every: Option<WindowDetail>,
    pub unit_changes: Vec<UnitChange>,
    /// Units left out of the plan because they appeared over files already
    /// placed.
    pub deferred_units: usize,
    pub plan_moves: u64,
    /// Files of the starting tree whose first commit is older than the
    /// fetched history.
    pub boundary_files: usize,
    pub files_start: usize,
    pub files_end: usize,
    pub containers_added: u64,
    /// `LiveLayout::from_layout` accepted the final layout against the final
    /// plan (the #88 invariants).
    pub invariants_ok: bool,
    pub skipped_start: Skipped,
    pub wall_s: f64,
}

fn hex(id: &Oid) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn units_of(
    files: &[Indexed],
    reader: &RefCell<&mut Reader<'_>>,
    repo_name: &str,
) -> Result<Vec<UnitRef>> {
    let entries: Vec<_> = files.iter().map(source::entry).collect();
    let blob_at: HashMap<&RepoPath, Oid> = files
        .iter()
        .filter(|f| !f.symlink)
        .map(|f| (&f.path, f.blob))
        .collect();
    let failed: RefCell<Option<anyhow::Error>> = RefCell::new(None);
    let read = |p: &RepoPath| -> Option<Vec<u8>> {
        let blob = *blob_at.get(p)?;
        match reader.borrow_mut().bytes(blob) {
            Ok(b) => Some(b),
            Err(e) => {
                failed.borrow_mut().get_or_insert(e);
                None
            }
        }
    };
    let units = atlas_walk::discover_units(&entries, repo_name, &read);
    if let Some(e) = failed.into_inner() {
        return Err(e.context("reading a unit manifest"));
    }
    Ok(units
        .into_iter()
        .map(|u| UnitRef {
            id: NodeId::derive(&u.root, "", NodeKind::Unit),
            root: u.root.as_bytes().to_vec(),
            role: None,
            name: u.name,
        })
        .collect())
}

fn plan(state: &BTreeMap<NodeId, FileState>, units: &[UnitRef], repo_name: &str) -> ContainerIn {
    let files: Vec<FileIn> = state
        .iter()
        .map(|(&id, f)| FileIn {
            id,
            measure: f.measure,
            first_commit: f.first_commit,
            path: f.path.as_bytes().to_vec(),
        })
        .collect();
    plan_tree(&files, units, &Grouping::default(), repo_name)
}

fn paths_of(state: &BTreeMap<NodeId, FileState>) -> BTreeSet<Vec<u8>> {
    state.values().map(|f| f.path.as_bytes().to_vec()).collect()
}

/// Whether any path lies under the folder `root` (the empty root holds all).
fn any_under(paths: &BTreeSet<Vec<u8>>, root: &[u8]) -> bool {
    if root.is_empty() {
        return !paths.is_empty();
    }
    let mut prefix = root.to_vec();
    prefix.push(b'/');
    paths
        .range(prefix.clone()..)
        .next()
        .is_some_and(|p| p.starts_with(&prefix))
}

fn containers(t: &ContainerIn, out: &mut BTreeSet<NodeId>) {
    out.insert(t.id);
    for c in &t.children {
        containers(c, out);
    }
}

/// First-commit times of `paths` at `chain[from]`, walking the first-parent
/// chain back to its oldest commit. The earliest addition of the path (or
/// of an earlier name, following renames) wins; a path present in the
/// oldest commit's tree counts as added there when that commit is a real
/// root. When the history was cut there (a shallow fetch), such a path is
/// older than the history: `None`, and the caller gives it the oldest
/// commit's time.
fn first_commits(
    reader: &mut Reader<'_>,
    chain: &[Oid],
    from: usize,
    paths: &[RepoPath],
) -> Result<Vec<Option<i64>>> {
    let mut times: Vec<Option<i64>> = vec![None; paths.len()];
    let mut tracked: BTreeMap<RepoPath, Vec<usize>> = BTreeMap::new();
    for (i, p) in paths.iter().enumerate() {
        tracked.entry(p.clone()).or_default().push(i);
    }
    let set_min = |times: &mut Vec<Option<i64>>, idx: &[usize], t: i64| {
        for &i in idx {
            times[i] = Some(times[i].map_or(t, |old: i64| old.min(t)));
        }
    };
    for k in from..chain.len().saturating_sub(1) {
        let changes = atlas_git::changes_between(&reader.repo, Some(chain[k + 1]), chain[k])
            .map_err(|e| anyhow!("{e}"))?;
        let mut added: Vec<&RepoPath> = Vec::new();
        let mut renamed: Vec<(&RepoPath, &RepoPath)> = Vec::new();
        for c in &changes {
            match c {
                FileChange::Added { path, .. } => added.push(path),
                FileChange::Renamed { from, to, .. } => renamed.push((from, to)),
                _ => {}
            }
        }
        if added.is_empty() && renamed.is_empty() {
            continue;
        }
        let t = reader.author_time(chain[k])?;
        for p in added {
            if let Some(idx) = tracked.get(p) {
                set_min(&mut times, idx, t);
            }
        }
        // Before this commit the file had its old name.
        let moving: Vec<(RepoPath, Vec<usize>)> = renamed
            .iter()
            .filter_map(|(from, to)| tracked.remove(*to).map(|v| ((*from).clone(), v)))
            .collect();
        for (from, v) in moving {
            tracked.entry(from).or_default().extend(v);
        }
    }
    let oldest = *chain.last().context("an empty history")?;
    let t = reader.author_time(oldest)?;
    let root: BTreeSet<RepoPath> = atlas_git::list_tree(&reader.repo, oldest)
        .map_err(|e| anyhow!("{e}"))?
        .into_iter()
        .map(|f| f.path)
        .collect();
    let cut = reader.has_parents(oldest)?;
    for (p, idx) in &tracked {
        if root.contains(p) {
            if cut {
                for &i in idx {
                    times[i] = None;
                }
            } else {
                set_min(&mut times, idx, t);
            }
        }
    }
    Ok(times)
}

/// Replays the last `commits` first-parent commits of the checkout at
/// `root` with a window of `window` commits.
pub fn replay_repo(root: &Path, commits: usize, window: usize) -> Result<ReplayRun> {
    if !(1..=MAX_COMMITS).contains(&commits) {
        bail!("--commits must be 1 to {MAX_COMMITS}, got {commits}");
    }
    if window == 0 || window > commits {
        bail!("--window must be 1 to --commits ({commits}), got {window}");
    }
    let started = Instant::now();
    let repo_name = root
        .file_name()
        .map_or_else(|| "repo".to_string(), |n| n.to_string_lossy().into_owned());
    let queries = Queries::new().map_err(anyhow::Error::msg)?;
    let mut reader = Reader::open(root, &queries)?;
    let info = reader.repo.info().map_err(|e| anyhow!("{e}"))?;
    let head = info.head.context("the checkout has no HEAD commit")?;
    let chain = atlas_git::first_parent_chain(&reader.repo, head, usize::MAX)
        .map_err(|e| anyhow!("{e}"))?;
    if chain.len() < commits + 1 {
        bail!(
            "the checkout has {} commits on the first-parent chain at HEAD; --commits {commits} \
             needs {}. Fetch more history (atlas-testrepos fetch <name> --history {}).",
            chain.len(),
            commits + 1,
            commits + 1
        );
    }
    // Commit k of the replay (0 = the starting tree) is chain[commits - k].
    let at = |k: usize| chain[commits - k];

    // The starting tree.
    let (files0, skipped_start) = reader.index(at(0))?;
    let paths0: Vec<RepoPath> = files0.iter().map(|f| f.path.clone()).collect();
    let fc = first_commits(&mut reader, &chain, commits, &paths0)?;
    let boundary_time = reader.author_time(*chain.last().expect("not empty"))?;
    let boundary_files = fc.iter().filter(|t| t.is_none()).count();
    let seen0: Vec<Seen> = files0
        .iter()
        .map(|f| Seen {
            path: f.path.clone(),
            content_hash: f.hash,
        })
        .collect();
    let asg = assign_files(&[], &seen0, &[], &|_| false);
    let mut state: BTreeMap<NodeId, FileState> = BTreeMap::new();
    for (i, f) in files0.iter().enumerate() {
        state.insert(
            asg.ids[i],
            FileState {
                path: f.path.clone(),
                measure: f.measure,
                first_commit: fc[i].unwrap_or(boundary_time),
                hash: f.hash,
            },
        );
    }
    let files_start = state.len();
    let mut units = {
        let cell = RefCell::new(&mut reader);
        units_of(&files0, &cell, &repo_name)?
    };
    let mut tree = plan(&state, &units, &repo_name);
    let mut replay = Replay::new(&tree, window)
        .map_err(|e| anyhow!("the starting tree of {}: {e}", hex(&at(0))))?;

    let mut per_commit_moved: Vec<usize> = vec![0];
    let mut unit_changes = Vec::new();
    let mut deferred: BTreeSet<Vec<u8>> = BTreeSet::new();
    let mut plan_moves = 0u64;
    let mut containers_added = 0u64;
    for k in 1..=commits {
        let (prev, cur) = (at(k - 1), at(k));
        let (files, _) = reader.index(cur)?;
        let renames: Vec<Rename> = atlas_git::changes_between(&reader.repo, Some(prev), cur)
            .map_err(|e| anyhow!("{e}"))?
            .into_iter()
            .filter_map(|c| match c {
                FileChange::Renamed { from, to, .. } => Some(Rename { from, to }),
                _ => None,
            })
            .collect();
        let known: Vec<Known> = state
            .iter()
            .map(|(&id, f)| Known {
                id,
                path: f.path.clone(),
                content_hash: f.hash,
            })
            .collect();
        let seen: Vec<Seen> = files
            .iter()
            .map(|f| Seen {
                path: f.path.clone(),
                content_hash: f.hash,
            })
            .collect();
        let mut taken = BTreeSet::new();
        containers(&tree, &mut taken);
        let asg = assign_files(&known, &seen, &renames, &|id| taken.contains(&id));
        let time = reader.author_time(cur)?;
        let mut next: BTreeMap<NodeId, FileState> = BTreeMap::new();
        for (i, f) in files.iter().enumerate() {
            let id = asg.ids[i];
            let first_commit = state.get(&id).map_or(time, |s| s.first_commit);
            next.insert(
                id,
                FileState {
                    path: f.path.clone(),
                    measure: f.measure,
                    first_commit,
                    hash: f.hash,
                },
            );
        }
        let old_paths = paths_of(&state);
        state = next;
        let new_paths = paths_of(&state);
        let discovered = {
            let cell = RefCell::new(&mut reader);
            units_of(&files, &cell, &repo_name)?
        };
        // The district plan stays as surveyed (issue #96, open point 3): a
        // unit stays while files remain under its folder, even when its
        // manifest goes; a new unit joins only when no file under its
        // folder was there before. A unit over files already placed waits
        // for a re-survey.
        let mut new_units: Vec<UnitRef> = units
            .iter()
            .filter(|u| any_under(&new_paths, &u.root))
            .cloned()
            .collect();
        let mut newly_deferred = 0;
        for u in discovered {
            if new_units.iter().any(|e| e.root == u.root) {
                continue;
            }
            if any_under(&old_paths, &u.root) {
                if deferred.insert(u.root.clone()) {
                    newly_deferred += 1;
                }
            } else {
                new_units.push(u);
            }
        }
        let mut new_tree = plan(&state, &new_units, &repo_name);
        let mut d = plan::diff(&tree, &new_tree);
        if d.is_err() {
            // New units that regroup the plan (SDD 4.1: a second unit ends
            // the one-unit layout, a 25th starts regions) would move
            // containers already placed: they wait for a re-survey too.
            let had: BTreeSet<&[u8]> = units.iter().map(|u| u.root.as_slice()).collect();
            new_units.retain(|u| {
                let keep = had.contains(u.root.as_slice());
                if !keep && deferred.insert(u.root.clone()) {
                    newly_deferred += 1;
                }
                keep
            });
            new_tree = plan(&state, &new_units, &repo_name);
            d = plan::diff(&tree, &new_tree);
        }
        let d = d.map_err(|e| anyhow!("commit {k} ({}): {e}", hex(&cur)))?;
        let before: BTreeSet<&[u8]> = units.iter().map(|u| u.root.as_slice()).collect();
        let after: BTreeSet<&[u8]> = new_units.iter().map(|u| u.root.as_slice()).collect();
        if before != after || newly_deferred > 0 || !d.plan_moves.is_empty() {
            unit_changes.push(UnitChange {
                commit: k,
                sha: hex(&cur),
                added: after.difference(&before).count(),
                removed: before.difference(&after).count(),
                deferred: newly_deferred,
                plan_moves: d.plan_moves.len(),
            });
        }
        plan_moves += d.plan_moves.len() as u64;
        containers_added += d.containers_added as u64;
        let s = replay
            .step(&d.batch)
            .map_err(|e| anyhow!("commit {k} ({}) refused: {e}", hex(&cur)))?;
        per_commit_moved.push(s.moved);
        tree = new_tree;
        units = new_units;
    }

    let invariants_ok = LiveLayout::from_layout(replay.live().layout(), &tree).is_ok();
    let report = replay.report().clone();
    let detail = |w: Option<WindowCount>| {
        w.map(|w| {
            let end = w.start + window;
            let mut top: Vec<(usize, String, usize)> = (w.start + 1..=end)
                .filter(|&k| per_commit_moved[k] > 0)
                .map(|k| (k, hex(&at(k)), per_commit_moved[k]))
                .collect();
            top.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
            top.truncate(TOP_COMMITS);
            WindowDetail {
                start: w.start,
                end,
                start_sha: hex(&at(w.start)),
                end_sha: hex(&at(end)),
                moved: w.share.num,
                plots: w.share.den,
                top_commits: top,
            }
        })
    };
    Ok(ReplayRun {
        repo_name,
        head: hex(&head),
        start: hex(&at(0)),
        history: chain.len(),
        worst_gate: detail(report.worst_gate),
        worst_every: detail(report.worst),
        report,
        unit_changes,
        deferred_units: deferred.len(),
        plan_moves,
        boundary_files,
        files_start,
        files_end: state.len(),
        containers_added,
        invariants_ok,
        skipped_start,
        wall_s: started.elapsed().as_secs_f64(),
    })
}

fn pct(s: Share) -> f64 {
    s.percent()
}

fn window_json(w: &Option<WindowDetail>) -> serde_json::Value {
    match w {
        None => serde_json::Value::Null,
        Some(w) => serde_json::json!({
            "start_commit": w.start,
            "end_commit": w.end,
            "start_sha": w.start_sha,
            "end_sha": w.end_sha,
            "moved": w.moved,
            "plots_at_start": w.plots,
            "top_commits": w.top_commits.iter().map(|(k, sha, n)| serde_json::json!({
                "commit": k, "sha": sha, "moved": n,
            })).collect::<Vec<_>>(),
        }),
    }
}

/// The report for a finished run. Pure, so the verdict logic is testable.
pub fn build_report(ctx: &Context, run: &ReplayRun) -> Report {
    let mut r = ctx.new_report("layout-replay");
    let rep = &run.report;
    r.params = serde_json::json!({
        "repo": run.repo_name,
        "head": run.head,
        "start": run.start,
        "history_commits": run.history,
        "commits": rep.commits,
        "window": rep.window,
        "worst_gate_window": window_json(&run.worst_gate),
        "worst_every_move_window": window_json(&run.worst_every),
        "unit_change_commits": run.unit_changes.iter().map(|u| serde_json::json!({
            "commit": u.commit, "sha": u.sha, "units_added": u.added,
            "units_removed": u.removed, "units_deferred": u.deferred,
            "plan_moves": u.plan_moves,
        })).collect::<Vec<_>>(),
        "extent_start": [rep.extent_start.0, rep.extent_start.1],
        "extent_end": [rep.extent_end.0, rep.extent_end.1],
        "files_start": run.files_start,
        "files_end": run.files_end,
        "files_older_than_history": run.boundary_files,
        "skipped_at_start": {
            "walk_rules": run.skipped_start.walk_rules,
            "ignore_files": run.skipped_start.ignore_files,
            "submodules": run.skipped_start.submodules,
        },
    });
    let gate = rep.worst_gate.is_some() && rep.window == GATE_WINDOW;
    let budget = |limit: f64, comparison, source: &str| {
        Some(Budget {
            limit,
            comparison,
            source: source.into(),
        })
    };
    let m =
        |id: &str, unit: &str, v: f64, b: Option<Budget>| Measurement::new(id, unit, v, b, None);
    let share = |w: Option<WindowCount>| w.map_or(0.0, |w| pct(w.share));
    r.measurements = vec![
        m(
            "gate_windows_over_budget",
            "count",
            rep.gate_windows_over_budget as f64,
            if gate {
                budget(
                    0.0,
                    Comparison::Le,
                    "SDD 20 and 23.3, decision 0030: under 2% of plots moved in every window \
                     of 100 commits, files the commits move to another directory left out",
                )
            } else {
                None
            },
        ),
        m("gate_max_moved_pct", "%", share(rep.worst_gate), None),
        m("every_move_max_moved_pct", "%", share(rep.worst), None),
        m(
            "every_move_windows_over_budget",
            "count",
            rep.windows_over_budget as f64,
            None,
        ),
        m(
            "cumulative_max_moved_pct",
            "%",
            share(rep.worst_cumulative),
            None,
        ),
        m("windows", "count", rep.windows as f64, None),
        m("commits", "count", rep.commits as f64, None),
        m("plots_start", "count", rep.plots_start as f64, None),
        m("plots_end", "count", rep.plots_end as f64, None),
        m("directory_moves", "count", rep.directory_moves as f64, None),
        m("plan_moves", "count", run.plan_moves as f64, None),
        m("units_deferred", "count", run.deferred_units as f64, None),
        m(
            "unit_change_commits",
            "count",
            run.unit_changes.len() as f64,
            None,
        ),
        m("files_added", "count", rep.added as f64, None),
        m("files_removed", "count", rep.removed as f64, None),
        m("file_moves", "count", rep.moved as f64, None),
        m(
            "bucket_changes_in_place",
            "count",
            rep.resized_in_place as f64,
            None,
        ),
        m(
            "containers_added",
            "count",
            run.containers_added as f64,
            None,
        ),
        m("containers_relocated", "count", rep.relocated as f64, None),
        m("containers_grown", "count", rep.grown as f64, None),
        m("city_growth_commits", "count", rep.city_grew as f64, None),
        m("wasted_start_pct", "%", pct(rep.wasted_start.share), None),
        m("wasted_end_pct", "%", pct(rep.wasted_end.share), None),
        m("wasted_max_pct", "%", pct(rep.wasted_max.share), None),
        m(
            "invariants_ok",
            "bool",
            if run.invariants_ok { 1.0 } else { 0.0 },
            budget(
                1.0,
                Comparison::Ge,
                "#88: the final layout passes the invariants",
            ),
        ),
        m("wall_s", "s", run.wall_s, None),
    ];
    r.notes.push(format!(
        "Gate share: files present at both ends of a {}-commit window whose plot moved, \
         leaving out files a commit of the window moved to another directory (decision 0030), \
         over plots at the window start. Budget: under {GATE_PERCENT}% in every window; \
         `gate_windows_over_budget` must be 0. The every-move share counts every move.",
        rep.window
    ));
    if !gate {
        r.notes.push(format!(
            "No budget applied: the gate needs a window of {GATE_WINDOW} commits and at least \
             one full window."
        ));
    }
    r.notes.push(
        "Deterministic: the same checkout, history depth and Atlas commit give the same numbers \
         on every machine; only wall_s depends on the machine. First-commit times depend on \
         how much history was fetched (history_commits)."
            .into(),
    );
    r.notes.push(
        "District plan as surveyed (issue #96 assumption): a unit stays while files remain \
         under its folder; a new unit joins the plan only over a new folder. A unit that \
         appears over files already placed, or would regroup the plan, is deferred to a \
         re-survey and counted in units_deferred."
            .into(),
    );
    r.notes.push(
        "Plan moves: files whose container changed because a unit appeared or went while \
         their folder did not. The engine counts them as moves to another directory, so they \
         are left out of the gate share; they are counted and listed here."
            .into(),
    );
    r
}

impl Suite for LayoutReplay {
    fn name(&self) -> &'static str {
        "layout-replay"
    }

    fn file_variant(&self, ctx: &Context) -> Option<String> {
        let repo = ctx.options.repo.as_deref()?;
        let name: String = repo
            .canonicalize()
            .ok()?
            .file_name()?
            .to_string_lossy()
            .chars()
            .map(|c| {
                let c = c.to_ascii_lowercase();
                if c.is_ascii_lowercase() || c.is_ascii_digit() {
                    c
                } else {
                    '-'
                }
            })
            .take(24)
            .collect();
        let commits = ctx.options.commits.unwrap_or(DEFAULT_COMMITS);
        Some(format!("{name}-{commits}"))
    }

    fn run(&self, ctx: &Context) -> Result<Report> {
        let Some(repo) = ctx.options.repo.as_deref() else {
            bail!("the layout-replay suite needs --repo <folder>");
        };
        let repo = repo
            .canonicalize()
            .with_context(|| format!("repository folder {} not found", repo.display()))?;
        let commits = ctx.options.commits.unwrap_or(DEFAULT_COMMITS);
        let window = ctx.options.window.unwrap_or(GATE_WINDOW);
        let run = replay_repo(&repo, commits, window)?;
        Ok(build_report(ctx, &run))
    }
}
