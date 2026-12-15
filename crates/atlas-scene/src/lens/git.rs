//! What the Git lenses read that is not a stored metric (SDD 9, story
//! #558): churn inside a time window, the age of a file counted from "now",
//! and the owner class of a file. The desktop reads them from the store
//! (`atlas_graph::Store::churn_since`, the blame table) and hands them over
//! as [`GitValues`]; the lens table reads them through
//! [`FileMetrics::git`](super::FileMetrics::git). No author name is ever
//! here: owners are ranks, and the interface names them.
//!
//! Assumptions (decision 0028, story #558):
//! - "Now" is the wall clock of the machine, for the window and for Age.
//! - The window applies to Churn (and Hotspots once it exists). Knowledge
//!   risk and Owners use every blamed line: blame has no time dimension.
//! - Owners: the owner of a file is the author with the most blamed lines
//!   (ties to the lower author id). The eight authors who own the most files
//!   get a colour, ranked by files owned, then blamed lines, then id; the
//!   rest are "Others". Files with no blame are "Not blamed".

use atlas_core::NodeId;

use super::{ClassColour, ClassDef};
use crate::data::DISTRICT_COLOURS;

/// The time window of the windowed Git lenses (SDD 9 "Time window").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TimeWindow {
    Days30,
    #[default]
    Days90,
    Days365,
    All,
}

impl TimeWindow {
    pub const ALL: [TimeWindow; 4] = [
        TimeWindow::Days30,
        TimeWindow::Days90,
        TimeWindow::Days365,
        TimeWindow::All,
    ];

    /// Days in the window; `None` for all time.
    #[must_use]
    pub const fn days(self) -> Option<i64> {
        match self {
            TimeWindow::Days30 => Some(30),
            TimeWindow::Days90 => Some(90),
            TimeWindow::Days365 => Some(365),
            TimeWindow::All => None,
        }
    }

    /// The oldest commit time inside the window ending at `now` (seconds
    /// since the epoch); `i64::MIN` for all time.
    #[must_use]
    pub const fn cutoff(self, now: i64) -> i64 {
        match self.days() {
            Some(d) => now.saturating_sub(d * DAY),
            None => i64::MIN,
        }
    }
}

const DAY: i64 = 86_400;

/// A Git value that is not a stored metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitValue {
    /// Commits that touched the file inside the window.
    WindowCommits,
    /// Lines added plus lines removed inside the window.
    WindowLines,
    /// Days from the newest commit that touched the file to now.
    DaysSinceChange,
    /// Days from the commit that added the file to now.
    DaysSinceCreation,
    /// The owner class: an index into [`OWNER_CLASSES`].
    Owner,
}

/// How a lens uses the Git history: what the interface says when there is
/// none, and whether the time window applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LensHistory {
    /// The lens does not read the history.
    None,
    /// Commit times or counts over all time (Age).
    Commits,
    /// Commits inside the time window (Churn).
    Window,
    /// Blamed lines, over all time (Owners, Knowledge risk).
    Blame,
}

/// The most authors with a colour of their own under Owners.
pub const MAX_OWNERS: usize = 8;
/// The owner class of a file whose owner is not one of the
/// [`MAX_OWNERS`].
pub const OWNER_OTHERS: u8 = MAX_OWNERS as u8;
/// The owner class of a file with no blame.
pub const OWNER_NONE: u8 = OWNER_OTHERS + 1;

/// The colour of "Not blamed": neutral grey, readable on both grounds.
pub const NOT_BLAMED: [u8; 3] = [0x5A, 0x62, 0x70];

/// Owners: the eight ranked authors (the interface replaces these names
/// with theirs), "Others" and "Not blamed".
pub static OWNER_CLASSES: [ClassDef; MAX_OWNERS + 2] = [
    ClassDef {
        name: "Author 1",
        colour: ClassColour::Fixed(DISTRICT_COLOURS[0]),
    },
    ClassDef {
        name: "Author 2",
        colour: ClassColour::Fixed(DISTRICT_COLOURS[1]),
    },
    ClassDef {
        name: "Author 3",
        colour: ClassColour::Fixed(DISTRICT_COLOURS[2]),
    },
    ClassDef {
        name: "Author 4",
        colour: ClassColour::Fixed(DISTRICT_COLOURS[3]),
    },
    ClassDef {
        name: "Author 5",
        colour: ClassColour::Fixed(DISTRICT_COLOURS[4]),
    },
    ClassDef {
        name: "Author 6",
        colour: ClassColour::Fixed(DISTRICT_COLOURS[5]),
    },
    ClassDef {
        name: "Author 7",
        colour: ClassColour::Fixed(DISTRICT_COLOURS[6]),
    },
    ClassDef {
        name: "Author 8",
        colour: ClassColour::Fixed(DISTRICT_COLOURS[7]),
    },
    ClassDef {
        name: "Others",
        colour: ClassColour::Quiet,
    },
    ClassDef {
        name: "Not blamed",
        colour: ClassColour::Fixed(NOT_BLAMED),
    },
];

/// The owner of one file by blame: `(file, author id, lines)`.
pub type FileOwner = (NodeId, u32, u32);

/// One ranked author: its id and the files it owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RankedOwner {
    pub author: u32,
    pub files: u32,
    pub lines: u64,
}

/// The owner class of every file of `owners` (one row per blamed file),
/// sorted by file, and the authors with a colour, in class order.
#[must_use]
pub fn owner_classes(owners: &[FileOwner]) -> (Vec<(NodeId, u8)>, Vec<RankedOwner>) {
    let mut by_author: Vec<RankedOwner> = Vec::new();
    let mut sorted: Vec<(u32, u32)> = owners.iter().map(|o| (o.1, o.2)).collect();
    sorted.sort_unstable();
    for (author, lines) in sorted {
        match by_author.last_mut() {
            Some(r) if r.author == author => {
                r.files += 1;
                r.lines += u64::from(lines);
            }
            _ => by_author.push(RankedOwner {
                author,
                files: 1,
                lines: u64::from(lines),
            }),
        }
    }
    by_author.sort_unstable_by(|a, b| {
        b.files
            .cmp(&a.files)
            .then(b.lines.cmp(&a.lines))
            .then(a.author.cmp(&b.author))
    });
    by_author.truncate(MAX_OWNERS);
    let mut classes: Vec<(NodeId, u8)> = owners
        .iter()
        .map(|&(file, author, _)| {
            let class = by_author
                .iter()
                .position(|r| r.author == author)
                .map_or(OWNER_OTHERS, |i| i as u8);
            (file, class)
        })
        .collect();
    classes.sort_unstable();
    classes.dedup_by_key(|c| c.0);
    (classes, by_author)
}

/// The Git values of every file at one moment and window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GitValues {
    /// Seconds since the epoch that ages count to and the window ends at.
    pub now: i64,
    pub window: TimeWindow,
    /// `(file, commits, lines)` inside the window, sorted by file.
    churn: Vec<(NodeId, u32, u64)>,
    /// The owner class of every blamed file, sorted by file.
    owners: Vec<(NodeId, u8)>,
}

impl GitValues {
    /// Values from rows in any order (`churn` as `churn_since` gives it,
    /// `owners` as [`owner_classes`] gives it).
    #[must_use]
    pub fn new(
        now: i64,
        window: TimeWindow,
        mut churn: Vec<(NodeId, u32, u64)>,
        mut owners: Vec<(NodeId, u8)>,
    ) -> Self {
        churn.sort_unstable_by_key(|c| c.0);
        owners.sort_unstable_by_key(|c| c.0);
        GitValues {
            now,
            window,
            churn,
            owners,
        }
    }

    /// Files with commits inside the window.
    #[must_use]
    pub fn churned_files(&self) -> usize {
        self.churn.len()
    }

    /// Files with an owner by blame.
    #[must_use]
    pub fn owned_files(&self) -> usize {
        self.owners.len()
    }

    /// The same values under another window's churn.
    #[must_use]
    pub fn with_churn(&self, window: TimeWindow, churn: Vec<(NodeId, u32, u64)>) -> Self {
        let mut v = GitValues::new(self.now, window, churn, Vec::new());
        v.owners.clone_from(&self.owners);
        v
    }

    /// `v` for `file`, whose stored metrics are `metrics`.
    #[must_use]
    pub fn value(
        &self,
        file: NodeId,
        metrics: &dyn super::FileMetrics,
        v: GitValue,
    ) -> Option<f64> {
        let churn = || {
            self.churn
                .binary_search_by_key(&file, |c| c.0)
                .ok()
                .map(|i| self.churn[i])
        };
        let days = |key| {
            metrics
                .metric(key)
                .map(|t| ((self.now as f64 - t) / DAY as f64).max(0.0))
        };
        match v {
            GitValue::WindowCommits => Some(churn().map_or(0.0, |c| f64::from(c.1))),
            GitValue::WindowLines => Some(churn().map_or(0.0, |c| c.2 as f64)),
            GitValue::DaysSinceChange => days(atlas_core::MetricKey::LastCommitTime),
            GitValue::DaysSinceCreation => days(atlas_core::MetricKey::FirstCommitTime),
            GitValue::Owner => Some(f64::from(
                self.owners
                    .binary_search_by_key(&file, |c| c.0)
                    .map_or(OWNER_NONE, |i| self.owners[i].1),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lens::FileMetrics;
    use atlas_core::MetricKey;

    struct M(Vec<(MetricKey, f64)>);
    impl FileMetrics for M {
        fn metric(&self, key: MetricKey) -> Option<f64> {
            self.0.iter().find(|(k, _)| *k == key).map(|x| x.1)
        }
    }

    fn n(i: u64) -> NodeId {
        NodeId::from_i64(i as i64)
    }

    #[test]
    fn windows_cut_off_by_days() {
        let now = 1_000 * DAY;
        assert_eq!(TimeWindow::Days30.cutoff(now), 970 * DAY);
        assert_eq!(TimeWindow::Days90.cutoff(now), 910 * DAY);
        assert_eq!(TimeWindow::Days365.cutoff(now), 635 * DAY);
        assert_eq!(TimeWindow::All.cutoff(now), i64::MIN);
        assert_eq!(TimeWindow::default(), TimeWindow::Days90);
    }

    #[test]
    fn values_come_from_the_rows_and_the_clock() {
        let now = 100 * DAY;
        let g = GitValues::new(
            now,
            TimeWindow::Days30,
            vec![(n(9), 4, 40), (n(3), 1, 7)],
            vec![(n(3), 2)],
        );
        let m = M(vec![
            (MetricKey::LastCommitTime, (now - 3 * DAY) as f64),
            (MetricKey::FirstCommitTime, (now - 50 * DAY) as f64),
        ]);
        assert_eq!(g.value(n(9), &m, GitValue::WindowCommits), Some(4.0));
        assert_eq!(g.value(n(9), &m, GitValue::WindowLines), Some(40.0));
        assert_eq!(g.value(n(4), &m, GitValue::WindowCommits), Some(0.0));
        assert_eq!(g.value(n(4), &m, GitValue::DaysSinceChange), Some(3.0));
        assert_eq!(g.value(n(4), &m, GitValue::DaysSinceCreation), Some(50.0));
        assert_eq!(g.value(n(3), &m, GitValue::Owner), Some(2.0));
        assert_eq!(
            g.value(n(4), &m, GitValue::Owner),
            Some(f64::from(OWNER_NONE))
        );
        assert_eq!(g.value(n(4), &M(vec![]), GitValue::DaysSinceChange), None);
        // A commit time after now (a clock behind the repository) is 0 days.
        let ahead = M(vec![(MetricKey::LastCommitTime, (now + DAY) as f64)]);
        assert_eq!(g.value(n(4), &ahead, GitValue::DaysSinceChange), Some(0.0));
        let other = g.with_churn(TimeWindow::All, vec![(n(4), 2, 2)]);
        assert_eq!(other.value(n(4), &m, GitValue::WindowCommits), Some(2.0));
        assert_eq!(other.value(n(9), &m, GitValue::WindowCommits), Some(0.0));
        assert_eq!(other.value(n(3), &m, GitValue::Owner), Some(2.0));
    }

    #[test]
    fn eight_owners_get_a_colour_and_the_rest_are_others() {
        // Author a owns a + 1 files: author 9 owns the most.
        let mut owners = Vec::new();
        let mut f = 0;
        for a in 0..10u32 {
            for _ in 0..=a {
                f += 1;
                owners.push((n(f), a, 10));
            }
        }
        let (classes, ranked) = owner_classes(&owners);
        assert_eq!(ranked.len(), MAX_OWNERS);
        assert_eq!(
            ranked.iter().map(|r| r.author).collect::<Vec<_>>(),
            [9, 8, 7, 6, 5, 4, 3, 2]
        );
        assert_eq!(ranked[0].files, 10);
        assert_eq!(classes.len(), owners.len());
        let class_of = |a: u32| {
            let file = owners.iter().find(|o| o.1 == a).unwrap().0;
            classes.iter().find(|c| c.0 == file).unwrap().1
        };
        assert_eq!(class_of(9), 0);
        assert_eq!(class_of(2), 7);
        assert_eq!(class_of(1), OWNER_OTHERS);
        assert_eq!(class_of(0), OWNER_OTHERS);
        assert_eq!(OWNER_CLASSES.len(), usize::from(OWNER_NONE) + 1);
        assert!(OWNER_CLASSES.len() <= crate::lens::MAX_CLASSES);
    }

    #[test]
    fn owner_ties_break_on_lines_then_id() {
        let owners = [(n(1), 5, 10), (n(2), 3, 10), (n(3), 4, 50)];
        let (_, ranked) = owner_classes(&owners);
        assert_eq!(
            ranked.iter().map(|r| r.author).collect::<Vec<_>>(),
            [4, 3, 5]
        );
    }
}
