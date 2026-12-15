//! The Git lenses' values from the store (#558, SDD 9): churn inside the
//! time window from `Store::churn_since`, owners from the blame table, and
//! the names of the authors with a colour under Owners. Read on a worker
//! thread of the repository session when the window changes or new
//! history lands; Age, the author count and Knowledge risk come straight
//! from the graph's history metrics.
//!
//! Author names are personal data (docs/plan/m2-interface.md): they are
//! read here only to name the Owners legend on this screen. They are never
//! logged or written anywhere. E-mail addresses come with the author rows
//! the store reads and are dropped there: never kept, shown or logged.

use std::sync::{Arc, PoisonError, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use atlas_core::Result;
use atlas_graph::Store;
use atlas_scene::lens::GitValues;
use atlas_scene::lens::git::{TimeWindow, owner_classes};

/// One author with a colour under Owners, in class order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerName {
    /// The name git gives, or "Author N" when it gives none. Repository
    /// text: shown as text, never logged.
    pub name: String,
    /// Files whose most lines are theirs.
    pub files: u32,
}

/// The Git values of the open repository at one moment and window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GitData {
    pub values: GitValues,
    /// The authors with a colour under Owners, in class order.
    pub owners: Vec<OwnerName>,
}

/// The Git data shared with the interface's queries (ranked files), set
/// by the repository thread.
pub type GitCell = Arc<RwLock<Option<Arc<GitData>>>>;

/// The data in `cell` now.
#[must_use]
pub fn current(cell: &GitCell) -> Option<Arc<GitData>> {
    cell.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Replaces the data in `cell`.
pub fn set(cell: &GitCell, data: Option<Arc<GitData>>) {
    *cell.write().unwrap_or_else(PoisonError::into_inner) = data;
}

/// Seconds since the epoch on this machine's clock: what the window ends
/// at and ages count to (decision 0028 assumption, #558).
#[must_use]
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Reads the Git values of `window` ending at `now` from `store`.
///
/// # Errors
/// A store read failed.
pub fn read(store: &Store, now: i64, window: TimeWindow) -> Result<GitData> {
    let churn = store.churn_since(window.cutoff(now))?;
    let (classes, ranked) = owner_classes(&store.blame_owners()?);
    let owners = if ranked.is_empty() {
        Vec::new()
    } else {
        let authors = store.authors()?;
        ranked
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let name = authors
                    .binary_search_by_key(&r.author, |a| a.id)
                    .ok()
                    .map(|k| authors[k].name.trim())
                    .filter(|n| !n.is_empty())
                    .map_or_else(|| format!("Author {}", i + 1), str::to_owned);
                OwnerName {
                    name,
                    files: r.files,
                }
            })
            .collect()
    };
    Ok(GitData {
        values: GitValues::new(now, window, churn, classes),
        owners,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::{Lang, NodeFlags, NodeId, NodeKind, RepoPath, Subkind};
    use atlas_graph::{HistoryRow, NodeRow};
    use atlas_scene::lens::{FileMetrics, GitValue};

    const DAY: i64 = 86_400;

    struct NoMetrics;
    impl FileMetrics for NoMetrics {
        fn metric(&self, _: atlas_core::MetricKey) -> Option<f64> {
            None
        }
    }

    /// A store with three files, history over 400 days and blame by
    /// invented authors.
    fn store(now: i64) -> Store {
        let rows: Vec<NodeRow> = (1..=3u64)
            .map(|id| NodeRow {
                id: NodeId(id),
                parent: None,
                kind: NodeKind::File,
                subkind: Subkind(0),
                name: format!("f{id}.rs"),
                path: RepoPath::try_from(format!("f{id}.rs").as_str()).unwrap(),
                file: None,
                start_line: 0,
                end_line: 0,
                lang: Lang::Rust,
                flags: NodeFlags::EMPTY,
                content_hash: None,
            })
            .collect();
        let mut s = Store::in_memory().unwrap();
        let row = |file: u64, days_ago: i64, author: u32, added: u32| HistoryRow {
            file: NodeId(file),
            commit_time: now - days_ago * DAY,
            author,
            added,
            removed: 0,
        };
        s.write(|w| {
            w.upsert_nodes(&rows)?;
            w.replace_authors(&[
                (1, "Author A", "a@example.invalid"),
                (2, "Author B", "b@example.invalid"),
                (3, "", "c@example.invalid"),
            ])?;
            w.append_history(&[
                row(1, 10, 1, 5),
                row(1, 40, 2, 7),
                row(2, 200, 2, 3),
                row(3, 400, 3, 1),
            ])?;
            w.replace_blame(NodeId(1), &[(1, 30), (2, 10)])?;
            w.replace_blame(NodeId(2), &[(2, 8)])?;
            w.replace_blame(NodeId(3), &[(3, 9), (2, 1)])
        })
        .unwrap();
        s
    }

    #[test]
    fn the_window_switches_what_churn_counts() {
        let now = 1_000 * DAY;
        let s = store(now);
        let commits = |w: TimeWindow, f: u64| {
            let d = read(&s, now, w).unwrap();
            d.values
                .value(NodeId(f), &NoMetrics, GitValue::WindowCommits)
                .unwrap()
        };
        assert_eq!(commits(TimeWindow::Days30, 1), 1.0);
        assert_eq!(commits(TimeWindow::Days90, 1), 2.0);
        assert_eq!(commits(TimeWindow::Days90, 2), 0.0);
        assert_eq!(commits(TimeWindow::Days365, 2), 1.0);
        assert_eq!(commits(TimeWindow::Days365, 3), 0.0);
        assert_eq!(commits(TimeWindow::All, 3), 1.0);
        let d = read(&s, now, TimeWindow::Days90).unwrap();
        assert_eq!(
            d.values.value(NodeId(1), &NoMetrics, GitValue::WindowLines),
            Some(12.0)
        );
        assert_eq!(d.values.window, TimeWindow::Days90);
    }

    #[test]
    fn owners_are_named_and_never_by_address() {
        let now = 1_000 * DAY;
        let d = read(&store(now), now, TimeWindow::Days90).unwrap();
        // Each author owns one file; ties go to more lines: A (30), then
        // the nameless author 3 (9), then B (8).
        assert_eq!(
            d.owners,
            vec![
                OwnerName {
                    name: "Author A".into(),
                    files: 1
                },
                OwnerName {
                    name: "Author 2".into(),
                    files: 1
                },
                OwnerName {
                    name: "Author B".into(),
                    files: 1
                },
            ]
        );
        assert!(d.owners.iter().all(|o| !o.name.contains('@')));
        let class = |f| {
            d.values
                .value(NodeId(f), &NoMetrics, GitValue::Owner)
                .unwrap()
        };
        assert_eq!((class(1), class(3), class(2)), (0.0, 1.0, 2.0));
    }

    #[test]
    fn no_history_reads_empty() {
        let s = Store::in_memory().unwrap();
        let d = read(&s, 0, TimeWindow::All).unwrap();
        assert_eq!(d.values.churned_files(), 0);
        assert_eq!(d.values.owned_files(), 0);
        assert!(d.owners.is_empty());
    }
}
