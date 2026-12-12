//! History replay and the layout stability metric (story #94).
//!
//! A [`Replay`] starts from a placed tree, applies one change batch per
//! commit through [`LiveLayout::apply`], and measures how much the map moves.
//!
//! Commit `k` names the state after `k` batches; commit 0 is the starting
//! tree. A window of `w` commits (SDD 23.1: `w = 100`) runs from commit `i`
//! to commit `i + w`, so a history of `n` commits has `n - w + 1` windows.
//!
//! The gate number, per window:
//!
//! - `moved(i)`: files present at both ends of the window whose column or
//!   row differ. A file deleted and re-added under a new id is not present
//!   at both ends; a rename keeps its id and is (SDD 5.1). A bucket change
//!   in place is not a move. A file carried along by a relocated container
//!   is a move.
//! - `share(i) = moved(i) / plots at commit i`. A window with no plots at
//!   its start has share 0 and is counted in `empty_start_windows`.
//! - `gate(i)`: as `moved(i)`, leaving out every file that a commit of the
//!   window moves to another directory (SDD 20 and 23.3 since decision
//!   0030): a rename or move whose new container differs from the file's
//!   container (an annex counts as its container), or a file already placed
//!   that a new container takes in. `gate share(i) = gate(i) / plots at
//!   commit i`.
//! - The history passes when every window has `gate share < 2%`, compared
//!   in integers: `gate * 100 < 2 * plots`. The share of every move is
//!   reported beside it (the #94 number) with its own count of windows over
//!   2%, but it is not the gate.
//!
//! Also reported, with no budget: the cumulative count (the sum of each
//! commit's moves in the window, so a file that moves twice counts twice),
//! bucket changes in place, containers relocated and grown by rule 4,
//! wasted area and the city extent.
//!
//! Wasted area is the free cells of every container (cells inside its inner
//! rectangle covered by no plot and no sub-container; each free cell belongs
//! to exactly one container) over the area of the city rectangle. Borders
//! are not free.
//!
//! The window count costs time proportional to the changes, not to the
//! files: the positions at the window start (one entry per plot) are kept as
//! a map advanced by the deltas of the commits that leave the window, and
//! the set of files whose position differs between the window start and now
//! is kept up to date as each delta arrives. Only the last `w` deltas are
//! stored. Wasted area is recounted after every commit by scanning each
//! container's row counts, which grows with the size of the city.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use atlas_core::NodeId;

use crate::growth::Growth;
use crate::live::{BuildError, Change, ChangeError, LiveLayout};
use crate::model::ContainerIn;
use crate::survey::{SurveyRules, survey, survey_with};

/// The window of the M1 gate (SDD 23.1): 100 consecutive commits.
pub const GATE_WINDOW: usize = 100;

/// The gate budget, in percent of the plots at the window start (SDD 23.1).
pub const GATE_PERCENT: u64 = 2;

/// A fraction `num / den`, compared exactly. A zero denominator reads as 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Share {
    pub num: u64,
    pub den: u64,
}

impl Share {
    /// `num / den` in percent, for display only.
    #[must_use]
    pub fn percent(self) -> f64 {
        if self.den == 0 {
            0.0
        } else {
            self.num as f64 * 100.0 / self.den as f64
        }
    }

    /// True when `self` is strictly larger than `other`.
    #[must_use]
    pub fn exceeds(self, other: Share) -> bool {
        // a/b > c/d with zero denominators read as 0.
        let (a, b) = if self.den == 0 {
            (0, 1)
        } else {
            (self.num, self.den)
        };
        let (c, d) = if other.den == 0 {
            (0, 1)
        } else {
            (other.num, other.den)
        };
        u128::from(a) * u128::from(d) > u128::from(c) * u128::from(b)
    }
}

impl fmt::Display for Share {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} / {} ({:.3}%)", self.num, self.den, self.percent())
    }
}

/// What one commit did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StepStats {
    /// The commit number reached (1 for the first batch).
    pub commit: usize,
    /// Plots after the commit.
    pub plots: usize,
    /// Files added (new ids).
    pub added: usize,
    /// Files removed.
    pub removed: usize,
    /// Files present before and after whose column or row changed.
    pub moved: usize,
    /// Files that changed bucket and kept their column and row.
    pub resized_in_place: usize,
    /// Containers relocated by rule 4 (not counting their sub-containers).
    pub relocated: usize,
    /// Containers grown by rule 4.
    pub grown: usize,
    /// The city's extent grew.
    pub city_grew: bool,
}

/// One window and its count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowCount {
    /// The commit the window starts at; it ends `window` commits later.
    pub start: usize,
    /// Files moved, over plots at the window start.
    pub share: Share,
}

/// Wasted area at one commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wasted {
    pub commit: usize,
    /// Free cells over the city rectangle's area.
    pub share: Share,
}

/// Everything a replay measured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayReport {
    /// Window length in commits.
    pub window: usize,
    /// Commits replayed.
    pub commits: usize,
    pub plots_start: usize,
    pub plots_end: usize,
    /// Full windows measured: `commits - window + 1`, or 0.
    pub windows: usize,
    /// Windows with no plots at their start (share 0).
    pub empty_start_windows: usize,
    /// The window with the largest share of files moved (the first if
    /// several tie); `None` with no full window.
    pub worst: Option<WindowCount>,
    /// Windows whose share of every move is at or over [`GATE_PERCENT`].
    pub windows_over_budget: usize,
    /// The window with the largest gate share: files moved, not counting
    /// those a commit of the window moves to another directory (the first
    /// if several tie); `None` with no full window.
    pub worst_gate: Option<WindowCount>,
    /// Windows whose gate share is at or over [`GATE_PERCENT`].
    pub gate_windows_over_budget: usize,
    /// Files moved to another directory by the history, summed over
    /// commits.
    pub directory_moves: u64,
    /// The window with the largest cumulative count of moves (a file that
    /// moves twice counts twice), over plots at its start.
    pub worst_cumulative: Option<WindowCount>,
    /// Totals over the whole replay.
    pub added: u64,
    pub removed: u64,
    pub moved: u64,
    pub resized_in_place: u64,
    pub relocated: u64,
    pub grown: u64,
    pub city_grew: u64,
    pub wasted_start: Wasted,
    pub wasted_end: Wasted,
    /// The largest wasted share (the first commit if several tie).
    pub wasted_max: Wasted,
    pub extent_start: (u32, u32),
    pub extent_end: (u32, u32),
}

impl ReplayReport {
    /// `Some(true)` when every window's gate share (files the history moves
    /// to another directory left out) is under [`GATE_PERCENT`], `None` with
    /// no full window.
    #[must_use]
    pub fn pass(&self) -> Option<bool> {
        self.worst_gate.map(|_| self.gate_windows_over_budget == 0)
    }
}

/// `moved * 100 < GATE_PERCENT * plots`; an empty start passes.
fn within_budget(s: Share) -> bool {
    s.den == 0 || u128::from(s.num) * 100 < u128::from(GATE_PERCENT) * u128::from(s.den)
}

impl fmt::Display for ReplayReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let window = |w: Option<WindowCount>| match w {
            Some(w) => format!(
                "{} (commits {} to {})",
                w.share,
                w.start,
                w.start + self.window
            ),
            None => String::from("no full window"),
        };
        let pass = match self.pass() {
            Some(true) => "pass",
            Some(false) => "FAIL",
            None => "no full window",
        };
        let wasted = |w: Wasted| format!("{} at commit {}", w.share, w.commit);
        let over_label = format!("windows at or over {GATE_PERCENT}%, every move");
        let gate_over_label = format!("windows at or over {GATE_PERCENT}%, gate share");
        let gate_label = format!("gate (< {GATE_PERCENT}% in every window)");
        let rows: Vec<(&str, String)> = vec![
            ("commits", self.commits.to_string()),
            ("window", format!("{} commits", self.window)),
            (
                "plots",
                format!("{} at start, {} at end", self.plots_start, self.plots_end),
            ),
            ("windows", self.windows.to_string()),
            ("max share moved, every move", window(self.worst)),
            (&over_label, self.windows_over_budget.to_string()),
            (
                "max share moved, gate (no directory moves)",
                window(self.worst_gate),
            ),
            (&gate_over_label, self.gate_windows_over_budget.to_string()),
            (
                &gate_label,
                format!("{pass} on the gate share (indicator, not a gate result)"),
            ),
            (
                "files moved to another directory",
                self.directory_moves.to_string(),
            ),
            (
                "windows with empty start",
                self.empty_start_windows.to_string(),
            ),
            ("max cumulative moves", window(self.worst_cumulative)),
            ("files added", self.added.to_string()),
            ("files removed", self.removed.to_string()),
            ("file moves", self.moved.to_string()),
            ("bucket changes in place", self.resized_in_place.to_string()),
            ("containers relocated", self.relocated.to_string()),
            ("containers grown", self.grown.to_string()),
            ("commits where the city grew", self.city_grew.to_string()),
            ("wasted area, start", wasted(self.wasted_start)),
            ("wasted area, end", wasted(self.wasted_end)),
            ("wasted area, max", wasted(self.wasted_max)),
            (
                "city extent",
                format!(
                    "{} x {} at start, {} x {} at end",
                    self.extent_start.0, self.extent_start.1, self.extent_end.0, self.extent_end.1
                ),
            ),
        ];
        let width = rows.iter().map(|r| r.0.len()).max().unwrap_or(0);
        for (k, v) in rows {
            writeln!(f, "{k:<width$}  {v}")?;
        }
        Ok(())
    }
}

/// Why [`replay`] stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayError {
    /// The starting tree did not build a live layout.
    Build(BuildError),
    /// [`LiveLayout::apply`] refused the batch of a commit (1-based).
    Refused { commit: usize, error: ChangeError },
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReplayError::Build(e) => write!(f, "the starting tree: {e}"),
            ReplayError::Refused { commit, error } => {
                write!(f, "commit {commit} refused: {error}")
            }
        }
    }
}

impl std::error::Error for ReplayError {}

/// Column and row.
type Pos = (u32, u32);

/// The new position of every file one commit touched; `None` when removed.
type Delta = Vec<(NodeId, Option<Pos>)>;

/// The replay driver. See the module documentation.
#[derive(Clone, Debug)]
pub struct Replay {
    live: LiveLayout,
    window: usize,
    commit: usize,
    /// Positions at the window start, commit `commit - deltas.len()`.
    start: BTreeMap<NodeId, Pos>,
    /// Deltas of the commits after the window start, oldest first.
    deltas: VecDeque<Delta>,
    /// Files present at the window start and now, at different positions.
    differs: BTreeSet<NodeId>,
    /// Files each commit in `deltas` moved to another directory.
    dir_moves: VecDeque<Vec<NodeId>>,
    /// How many commits in `deltas` moved each file to another directory.
    dir_count: BTreeMap<NodeId, u32>,
    /// Per-commit move counts of the commits in `deltas`, and their sum.
    step_moves: VecDeque<u64>,
    step_moves_sum: u64,
    report: ReplayReport,
}

impl Replay {
    /// Surveys `tree` and starts a replay with a window of `window` commits
    /// ([`GATE_WINDOW`] for the gate).
    ///
    /// # Panics
    ///
    /// When `window` is 0.
    pub fn new(tree: &ContainerIn, window: usize) -> Result<Replay, BuildError> {
        let live = LiveLayout::from_layout(survey(tree), tree)?;
        Ok(Replay::from_live(live, window))
    }

    /// As [`Replay::new`], with the survey rules `rules` (also used to size
    /// containers added later) and the container-growth rule `growth`
    /// (spike #178). Rule 3 stays [`crate::Rule3::Hold`]; set another
    /// variant on a [`LiveLayout`] and use [`Replay::from_live`] (as the
    /// `replay_rules` example does) to reproduce the rules before decision
    /// 0030 in full. `with_rules(tree, window, &SurveyRules::default(),
    /// Growth::Annex)` is [`Replay::new`].
    ///
    /// # Panics
    ///
    /// When `window` is 0.
    pub fn with_rules(
        tree: &ContainerIn,
        window: usize,
        rules: &SurveyRules,
        growth: Growth,
    ) -> Result<Replay, BuildError> {
        let mut live = LiveLayout::from_layout(survey_with(tree, rules), tree)?;
        live.set_growth(growth);
        live.set_new_container_rules(*rules);
        Ok(Replay::from_live(live, window))
    }

    /// Starts a replay from a live layout with a window of `window` commits.
    ///
    /// # Panics
    ///
    /// When `window` is 0.
    #[must_use]
    pub fn from_live(live: LiveLayout, window: usize) -> Replay {
        assert!(window > 0, "a window holds at least one commit");
        let start: BTreeMap<NodeId, Pos> = live
            .plots
            .values()
            .map(|p| (p.node, (p.col, p.row)))
            .collect();
        let wasted = Wasted {
            commit: 0,
            share: wasted(&live),
        };
        let report = ReplayReport {
            window,
            commits: 0,
            plots_start: start.len(),
            plots_end: start.len(),
            windows: 0,
            empty_start_windows: 0,
            worst: None,
            windows_over_budget: 0,
            worst_gate: None,
            gate_windows_over_budget: 0,
            directory_moves: 0,
            worst_cumulative: None,
            added: 0,
            removed: 0,
            moved: 0,
            resized_in_place: 0,
            relocated: 0,
            grown: 0,
            city_grew: 0,
            wasted_start: wasted,
            wasted_end: wasted,
            wasted_max: wasted,
            extent_start: live.extent(),
            extent_end: live.extent(),
        };
        Replay {
            live,
            window,
            commit: 0,
            start,
            deltas: VecDeque::with_capacity(window),
            differs: BTreeSet::new(),
            dir_moves: VecDeque::with_capacity(window),
            dir_count: BTreeMap::new(),
            step_moves: VecDeque::with_capacity(window),
            step_moves_sum: 0,
            report,
        }
    }

    /// The live layout as of the last commit.
    #[must_use]
    pub fn live(&self) -> &LiveLayout {
        &self.live
    }

    /// Commits applied so far.
    #[must_use]
    pub fn commit(&self) -> usize {
        self.commit
    }

    /// The report as of the last commit.
    #[must_use]
    pub fn report(&self) -> &ReplayReport {
        &self.report
    }

    /// Applies one commit's batch. A refused batch changes nothing.
    pub fn step(&mut self, batch: &[Change]) -> Result<StepStats, ChangeError> {
        let dir = directory_moves(&self.live, batch);
        let r = self.live.apply(batch)?;
        for &id in &dir {
            *self.dir_count.entry(id).or_insert(0) += 1;
        }
        self.report.directory_moves += dir.len() as u64;
        self.dir_moves.push_back(dir);
        self.commit += 1;
        let mut s = StepStats {
            commit: self.commit,
            plots: self.live.plot_count(),
            relocated: r.relocated.len(),
            grown: r.grown.len(),
            city_grew: r.city_grew,
            ..StepStats::default()
        };
        let mut delta: Delta = Vec::with_capacity(r.moved.len());
        for m in &r.moved {
            match (m.from, m.to) {
                (None, Some(_)) => s.added += 1,
                (Some(_), None) => s.removed += 1,
                (Some(a), Some(b)) if (a.0, a.1) != (b.0, b.1) => s.moved += 1,
                (Some(a), Some(b)) if a.2 != b.2 => s.resized_in_place += 1,
                _ => {}
            }
            let now = m.to.map(|t| (t.0, t.1));
            delta.push((m.node, now));
            self.mark(m.node, now);
        }
        self.deltas.push_back(delta);
        self.step_moves.push_back(s.moved as u64);
        self.step_moves_sum += s.moved as u64;

        let rep = &mut self.report;
        rep.commits = self.commit;
        rep.plots_end = s.plots;
        rep.added += s.added as u64;
        rep.removed += s.removed as u64;
        rep.moved += s.moved as u64;
        rep.resized_in_place += s.resized_in_place as u64;
        rep.relocated += s.relocated as u64;
        rep.grown += s.grown as u64;
        rep.city_grew += u64::from(s.city_grew);
        rep.extent_end = self.live.extent();
        let w = Wasted {
            commit: self.commit,
            share: wasted(&self.live),
        };
        rep.wasted_end = w;
        if w.share.exceeds(rep.wasted_max.share) {
            rep.wasted_max = w;
        }

        if self.deltas.len() == self.window {
            self.close_window();
        }
        Ok(s)
    }

    /// Records the full window ending now, then moves its start one commit
    /// on.
    fn close_window(&mut self) {
        let start = self.commit - self.window;
        let plots = self.start.len() as u64;
        let share = Share {
            num: self.differs.len() as u64,
            den: plots,
        };
        let gate = Share {
            num: self
                .differs
                .iter()
                .filter(|id| !self.dir_count.contains_key(id))
                .count() as u64,
            den: plots,
        };
        let cumulative = Share {
            num: self.step_moves_sum,
            den: plots,
        };
        let rep = &mut self.report;
        rep.windows += 1;
        if plots == 0 {
            rep.empty_start_windows += 1;
        }
        if !within_budget(share) {
            rep.windows_over_budget += 1;
        }
        if rep.worst.is_none_or(|w| share.exceeds(w.share)) {
            rep.worst = Some(WindowCount { start, share });
        }
        if !within_budget(gate) {
            rep.gate_windows_over_budget += 1;
        }
        if rep.worst_gate.is_none_or(|w| gate.exceeds(w.share)) {
            rep.worst_gate = Some(WindowCount { start, share: gate });
        }
        if rep
            .worst_cumulative
            .is_none_or(|w| cumulative.exceeds(w.share))
        {
            rep.worst_cumulative = Some(WindowCount {
                start,
                share: cumulative,
            });
        }

        for id in self.dir_moves.pop_front().expect("a full window") {
            let n = self.dir_count.get_mut(&id).expect("counted");
            *n -= 1;
            if *n == 0 {
                self.dir_count.remove(&id);
            }
        }
        let oldest = self.deltas.pop_front().expect("a full window");
        self.step_moves_sum -= self.step_moves.pop_front().expect("a full window");
        for (id, pos) in oldest {
            match pos {
                Some(p) => {
                    self.start.insert(id, p);
                }
                None => {
                    self.start.remove(&id);
                }
            }
            let now = self.live.plots.get(&id).map(|p| (p.col, p.row));
            self.mark(id, now);
        }
    }

    /// Updates `differs` for a file now at `now`.
    fn mark(&mut self, id: NodeId, now: Option<Pos>) {
        match (self.start.get(&id), now) {
            (Some(s), Some(n)) if *s != n => {
                self.differs.insert(id);
            }
            _ => {
                self.differs.remove(&id);
            }
        }
    }
}

/// Replays `commits` from the survey of `tree` with a window of `window`
/// commits.
///
/// # Panics
///
/// When `window` is 0.
pub fn replay(
    tree: &ContainerIn,
    commits: &[Vec<Change>],
    window: usize,
) -> Result<ReplayReport, ReplayError> {
    let mut r = Replay::new(tree, window).map_err(ReplayError::Build)?;
    for (k, batch) in commits.iter().enumerate() {
        r.step(batch).map_err(|error| ReplayError::Refused {
            commit: k + 1,
            error,
        })?;
    }
    Ok(r.report)
}

/// Files `batch` moves to another directory: a rename or move into a
/// container other than the file's own (an annex counts as its container),
/// or a placed file that a new container takes in. Read before the batch is
/// applied; a refused batch is never counted.
fn directory_moves(live: &LiveLayout, batch: &[Change]) -> Vec<NodeId> {
    let mut v = Vec::new();
    for c in batch {
        match c {
            Change::Rename { id, new_parent, .. } => {
                if let Some(p) = live.plot(*id)
                    && live.owner(p.parent) != *new_parent
                {
                    v.push(*id);
                }
            }
            Change::AddContainer(c, _) => {
                let mut st = vec![c];
                while let Some(s) = st.pop() {
                    v.extend(
                        s.files
                            .iter()
                            .map(|f| f.id)
                            .filter(|&id| live.plot(id).is_some()),
                    );
                    st.extend(&s.children);
                }
            }
            _ => {}
        }
    }
    v.sort_unstable();
    v.dedup();
    v
}

/// Free cells of every container over the city rectangle's area.
fn wasted(live: &LiveLayout) -> Share {
    let free: u64 = live
        .conts
        .values()
        .map(|c| c.occ.free.iter().map(|&f| u64::from(f)).sum::<u64>())
        .sum();
    let city = live.conts[&live.root].rec.rect.area();
    Share {
        num: free,
        den: city,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_compares_exactly() {
        let s = |num, den| Share { num, den };
        assert!(s(1, 4).exceeds(s(1, 5)));
        assert!(!s(1, 5).exceeds(s(1, 4)));
        assert!(!s(2, 8).exceeds(s(1, 4)));
        assert!(s(1, 100).exceeds(s(5, 0)));
        assert!(!s(5, 0).exceeds(s(0, 3)));
        assert!(within_budget(s(1, 51)));
        assert!(!within_budget(s(1, 50)));
        assert!(within_budget(s(0, 0)));
    }
}
