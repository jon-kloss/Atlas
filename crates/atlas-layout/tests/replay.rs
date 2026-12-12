//! History replay and the plots-moved metric (story #94): a hand-worked
//! five-commit history, determinism, the two zero-move properties, and a
//! cross-check of the incremental window count against full snapshots.

use std::collections::BTreeMap;

use atlas_core::NodeId;
use atlas_layout::{
    Bucket, Change, ContainerIn, ContainerKind, ContainerRec, FileIn, HistoryParams, Layout,
    LiveLayout, Measure, PlotRec, Rect, Replay, ReplayReport, Role, Share, WindowCount, replay,
    synthetic_history,
};

fn container(id: u64, kind: ContainerKind, path: &str) -> ContainerIn {
    ContainerIn {
        id: NodeId(id),
        kind,
        role: Role::Library,
        pinned_order: None,
        first_commit: 0,
        path: path.as_bytes().to_vec(),
        children: Vec::new(),
        files: Vec::new(),
    }
}

fn file(id: u64, first_commit: i64, path: &str) -> FileIn {
    FileIn {
        id: NodeId(id),
        measure: Measure::Lines(10),
        first_commit,
        path: path.as_bytes().to_vec(),
    }
}

const CITY: u64 = 1;
const DIST: u64 = 2;
const M1: u64 = 3;
const M2: u64 = 4;
const A: u64 = 10;
const B: u64 = 11;
const C: u64 = 12;
const E: u64 = 13;
const F: u64 = 14;

/// A hand-placed city, 30 x 20: one district filling it, two modules with
/// 10 x 10 inner rectangles. M1 holds A, B, C in a row at (2, 2), (4, 2),
/// (6, 2); M2 holds E at (15, 2). Every plot is 1 x 1.
fn hand_city() -> LiveLayout {
    let mut m1 = container(M1, ContainerKind::Module, "d/m1");
    m1.files = vec![
        file(A, 1, "d/m1/a"),
        file(B, 2, "d/m1/b"),
        file(C, 3, "d/m1/c"),
    ];
    let mut m2 = container(M2, ContainerKind::Module, "d/m2");
    m2.files = vec![file(E, 1, "d/m2/e")];
    let mut d = container(DIST, ContainerKind::District, "d");
    d.children = vec![m1, m2];
    let mut city = container(CITY, ContainerKind::City, "");
    city.children = vec![d];

    let rect = |col, row, w, h| Rect { col, row, w, h };
    let rec = |node, kind, parent: Option<u64>, rect| ContainerRec {
        node: NodeId(node),
        kind,
        parent: parent.map(NodeId),
        rect,
    };
    let plot = |node, parent, col, row| PlotRec {
        node: NodeId(node),
        parent: NodeId(parent),
        col,
        row,
        bucket: Bucket(0),
    };
    let layout = Layout::new(
        (30, 20),
        vec![
            rec(CITY, ContainerKind::City, None, rect(0, 0, 30, 20)),
            rec(
                DIST,
                ContainerKind::District,
                Some(CITY),
                rect(0, 0, 30, 20),
            ),
            rec(M1, ContainerKind::Module, Some(DIST), rect(1, 1, 12, 12)),
            rec(M2, ContainerKind::Module, Some(DIST), rect(14, 1, 12, 12)),
        ],
        vec![
            plot(A, M1, 2, 2),
            plot(B, M1, 4, 2),
            plot(C, M1, 6, 2),
            plot(E, M2, 15, 2),
        ],
    );
    LiveLayout::from_layout(layout, &city).expect("a valid hand layout")
}

/// Five commits, worked out by hand (rule numbers from SDD 4.3):
///
/// 1. A grows to 30 lines, bucket 1 (past 25 by more than 15%); the cells
///    east and south are free, so it grows in place (rule 3): no move.
/// 2. C moves to M2 (rule 5: a new file there). Its previous sibling is E
///    (first commit 1 < 3), centre (15.5, 2.5); the nearest free 1 x 1
///    positions are (16, 2) and (15, 3), both at distance 1; north first
///    gives (16, 2). C moves.
/// 3. F is added to M1 (first commit 10). Its previous sibling is B at
///    (4, 2), centre (4.5, 2.5): (5, 2) and (4, 3) tie at distance 1, north
///    first gives (5, 2). New, not a move.
/// 4. B is deleted.
/// 5. C moves back to M1. Its previous sibling is A, now 2 x 2 at (2, 2),
///    centre (3, 3). The free cells (4, 2), (4, 3), (2, 4), (3, 4) all lie
///    at squared distance 2.5; north then west gives (4, 2). C moves.
fn hand_commits() -> Vec<Vec<Change>> {
    let rename = |id, path: &str, parent| Change::Rename {
        id: NodeId(id),
        new_path: path.as_bytes().to_vec(),
        new_parent: NodeId(parent),
    };
    vec![
        vec![Change::Measure(NodeId(A), Measure::Lines(30))],
        vec![rename(C, "d/m2/c", M2)],
        vec![Change::Add(file(F, 10, "d/m1/f"), NodeId(M1))],
        vec![Change::Remove(NodeId(B))],
        vec![rename(C, "d/m1/c", M1)],
    ]
}

fn pos(live: &LiveLayout, id: u64) -> Option<(u32, u32)> {
    live.plot(NodeId(id)).map(|p| (p.col, p.row))
}

fn share(num: u64, den: u64) -> Share {
    Share { num, den }
}

fn hand_run(window: usize) -> (Replay, Vec<atlas_layout::StepStats>) {
    let mut r = Replay::from_live(hand_city(), window);
    let stats = hand_commits()
        .iter()
        .map(|b| r.step(b).expect("a valid commit"))
        .collect();
    (r, stats)
}

#[test]
fn hand_worked_history_positions() {
    let (r, stats) = hand_run(2);
    let live = r.live();
    assert_eq!(pos(live, A), Some((2, 2)));
    assert_eq!(live.plot(NodeId(A)).unwrap().bucket, Bucket(1));
    assert_eq!(pos(live, B), None);
    assert_eq!(pos(live, C), Some((4, 2)));
    assert_eq!(pos(live, E), Some((15, 2)));
    assert_eq!(pos(live, F), Some((5, 2)));

    let per_commit: Vec<_> = stats
        .iter()
        .map(|s| (s.plots, s.added, s.removed, s.moved, s.resized_in_place))
        .collect();
    assert_eq!(
        per_commit,
        vec![
            (4, 0, 0, 0, 1),
            (4, 0, 0, 1, 0),
            (5, 1, 0, 0, 0),
            (4, 0, 1, 0, 0),
            (4, 0, 0, 1, 0),
        ]
    );
}

#[test]
fn hand_worked_window_of_two() {
    // Windows [0,2] 1/4 (C), [1,3] 1/4 (C), [2,4] 0/4 (C back nowhere yet,
    // B gone), [3,5] 1/5 (C). Cumulative: 1, 1, 0, 1.
    let rep = hand_run(2).0.report().clone();
    assert_eq!(rep.commits, 5);
    assert_eq!(rep.windows, 4);
    assert_eq!(
        rep.worst,
        Some(WindowCount {
            start: 0,
            share: share(1, 4)
        })
    );
    assert_eq!(rep.windows_over_budget, 3);
    // Rewritten for decision 0030 (pass was Some(false)): C's two moves are
    // moves to another directory, which the gate share leaves out.
    assert_eq!(
        rep.worst_gate,
        Some(WindowCount {
            start: 0,
            share: share(0, 4)
        })
    );
    assert_eq!(rep.gate_windows_over_budget, 0);
    assert_eq!(rep.directory_moves, 2);
    assert_eq!(rep.pass(), Some(true));
    assert_eq!(
        rep.worst_cumulative,
        Some(WindowCount {
            start: 0,
            share: share(1, 4)
        })
    );
    assert_eq!(rep.empty_start_windows, 0);
    assert_eq!(
        (rep.added, rep.removed, rep.moved, rep.resized_in_place),
        (1, 1, 2, 1)
    );
    assert_eq!((rep.plots_start, rep.plots_end), (4, 4));
    // Free cells: district 28 x 18 - 2 x 144 = 216; M1 100 - 3, M2 100 - 1.
    // At the end M1 holds A (4 cells), C and F: 94; M2 holds E: 99.
    assert_eq!(rep.wasted_start.share, share(412, 600));
    assert_eq!(rep.wasted_end.share, share(409, 600));
    assert_eq!(rep.wasted_max.share, share(412, 600));
    assert_eq!(rep.wasted_max.commit, 0);
    assert_eq!((rep.extent_start, rep.extent_end), ((30, 20), (30, 20)));
    assert_eq!((rep.relocated, rep.grown, rep.city_grew), (0, 0, 0));
}

#[test]
fn hand_worked_window_of_four() {
    // [0,4]: A, C, E at both ends, C differs: 1/4; cumulative 1.
    // [1,5]: C from (6,2) to (4,2): 1/4; cumulative 2 (it moved twice).
    let rep = hand_run(4).0.report().clone();
    assert_eq!(rep.windows, 2);
    assert_eq!(
        rep.worst,
        Some(WindowCount {
            start: 0,
            share: share(1, 4)
        })
    );
    assert_eq!(
        rep.worst_cumulative,
        Some(WindowCount {
            start: 1,
            share: share(2, 4)
        })
    );
}

#[test]
fn a_file_that_returns_to_its_plot_is_not_moved() {
    // A goes to M2 and straight back. With no earlier sibling in M1 its
    // anchor is the inner north-west corner (2, 2), and the cell there is
    // free again: it lands on its old plot. Net 0 over the window,
    // cumulative 2.
    let rename = |path: &str, parent| Change::Rename {
        id: NodeId(A),
        new_path: path.as_bytes().to_vec(),
        new_parent: NodeId(parent),
    };
    let mut r = Replay::from_live(hand_city(), 2);
    r.step(&[rename("d/m2/a", M2)]).unwrap();
    assert_ne!(pos(r.live(), A), Some((2, 2)));
    r.step(&[rename("d/m1/a", M1)]).unwrap();
    assert_eq!(pos(r.live(), A), Some((2, 2)));
    let rep = r.report();
    assert_eq!(rep.worst.unwrap().share, share(0, 4));
    assert_eq!(rep.worst_cumulative.unwrap().share, share(2, 4));
    assert_eq!(rep.pass(), Some(true));
}

#[test]
fn fewer_commits_than_a_window_has_no_window() {
    let (r, _) = hand_run(6);
    assert_eq!(r.report().windows, 0);
    assert_eq!(r.report().worst, None);
    assert_eq!(r.report().pass(), None);
    assert!(r.report().to_string().contains("no full window"));
}

fn small_params(seed: u64) -> HistoryParams {
    HistoryParams {
        seed,
        files: 2_000,
        commits: 150,
        ..HistoryParams::default()
    }
}

#[test]
fn same_history_twice_gives_the_same_report() {
    let p = small_params(7);
    let a = synthetic_history(&p);
    let b = synthetic_history(&p);
    assert_eq!(a.tree, b.tree);
    assert_eq!(a.commits, b.commits);
    let ra = replay(&a.tree, &a.commits, 20).unwrap();
    let rb = replay(&b.tree, &b.commits, 20).unwrap();
    assert_eq!(ra, rb);
    assert_eq!(ra.to_string(), rb.to_string());
    let other = synthetic_history(&small_params(8));
    assert_ne!(a.commits, other.commits);
}

#[test]
fn synthetic_histories_replay_without_refusal() {
    for seed in 1..=5 {
        let h = synthetic_history(&small_params(seed));
        let rep = replay(&h.tree, &h.commits, 50).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        assert_eq!(rep.commits, 150);
        assert_eq!(rep.windows, 101);
        assert_eq!(
            rep.plots_end as u64,
            rep.plots_start as u64 + rep.added - rep.removed
        );
    }
}

#[test]
fn long_small_histories_replay_without_refusal() {
    // Small trees and long histories: bulk adds and directory moves meet
    // edits, removes and moves in the same commit often.
    for seed in 1..=40 {
        let p = HistoryParams {
            seed,
            files: 300,
            commits: 2_000,
            ..HistoryParams::default()
        };
        let h = synthetic_history(&p);
        replay(&h.tree, &h.commits, 50).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
    }
}

/// Positions of every plot.
fn snapshot(live: &LiveLayout) -> BTreeMap<NodeId, (u32, u32)> {
    live.layout()
        .plots
        .iter()
        .map(|p| (p.node, (p.col, p.row)))
        .collect()
}

/// Files a batch moves to another directory, read before it is applied.
fn moved_away(live: &LiveLayout, batch: &[Change]) -> Vec<NodeId> {
    let mut v = Vec::new();
    for c in batch {
        match c {
            Change::Rename { id, new_parent, .. } => {
                if live.owner(live.plot(*id).unwrap().parent) != *new_parent {
                    v.push(*id);
                }
            }
            Change::AddContainer(c, _) => {
                let mut st = vec![c];
                while let Some(s) = st.pop() {
                    for f in &s.files {
                        if live.plot(f.id).is_some() {
                            v.push(f.id);
                        }
                    }
                    st.extend(&s.children);
                }
            }
            _ => {}
        }
    }
    v
}

/// The window metric from full snapshots, the slow obvious way.
fn naive(snaps: &[BTreeMap<NodeId, (u32, u32)>], window: usize) -> Vec<Share> {
    (0..snaps.len().saturating_sub(window))
        .map(|i| {
            let (a, b) = (&snaps[i], &snaps[i + window]);
            let moved = a
                .iter()
                .filter(|(id, p)| b.get(id).is_some_and(|q| q != *p))
                .count();
            share(moved as u64, a.len() as u64)
        })
        .collect()
}

#[test]
fn incremental_count_matches_full_snapshots() {
    for seed in [1, 2, 3] {
        let h = synthetic_history(&small_params(seed));
        for window in [1, 7, 30] {
            let mut r = Replay::new(&h.tree, window).unwrap();
            let mut snaps = vec![snapshot(r.live())];
            let mut dirs: Vec<Vec<NodeId>> = Vec::new();
            for b in &h.commits {
                dirs.push(moved_away(r.live(), b));
                r.step(b).unwrap();
                snaps.push(snapshot(r.live()));
            }
            let shares = naive(&snaps, window);
            // The gate share leaves out files moved to another directory
            // by any commit of the window.
            let gates: Vec<Share> = (0..shares.len())
                .map(|i| {
                    let (a, b) = (&snaps[i], &snaps[i + window]);
                    let away: Vec<NodeId> = dirs[i..i + window].concat();
                    let moved = a
                        .iter()
                        .filter(|(id, p)| b.get(id).is_some_and(|q| q != *p) && !away.contains(id))
                        .count();
                    share(moved as u64, a.len() as u64)
                })
                .collect();
            let rep: &ReplayReport = r.report();
            let mut worst = 0;
            for (i, s) in gates.iter().enumerate() {
                if s.exceeds(gates[worst]) {
                    worst = i;
                }
            }
            assert_eq!(
                rep.worst_gate,
                Some(WindowCount {
                    start: worst,
                    share: gates[worst]
                }),
                "gate, seed {seed} window {window}"
            );
            let over = gates
                .iter()
                .filter(|s| s.num * 100 >= 2 * s.den && s.den > 0)
                .count();
            assert_eq!(rep.gate_windows_over_budget, over);
            let rep: &ReplayReport = r.report();
            assert_eq!(rep.windows, shares.len());
            let mut worst = 0;
            for (i, s) in shares.iter().enumerate() {
                if s.exceeds(shares[worst]) {
                    worst = i;
                }
            }
            assert_eq!(
                rep.worst,
                Some(WindowCount {
                    start: worst,
                    share: shares[worst]
                }),
                "seed {seed} window {window}"
            );
            let over = shares
                .iter()
                .filter(|s| s.num * 100 >= 2 * s.den && s.den > 0)
                .count();
            assert_eq!(rep.windows_over_budget, over, "seed {seed} window {window}");
        }
    }
}

#[test]
fn edits_inside_hysteresis_move_nothing() {
    let h = synthetic_history(&small_params(3));
    let mut r = Replay::new(&h.tree, 10).unwrap();
    let ids: Vec<(NodeId, Bucket)> = r
        .live()
        .layout()
        .plots
        .iter()
        .map(|p| (p.node, p.bucket))
        .collect();
    let mut state = 12345u64;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        state >> 33
    };
    for _ in 0..60 {
        let mut batch = Vec::new();
        for _ in 0..40 {
            let (id, b) = ids[next() as usize % ids.len()];
            if batch
                .iter()
                .any(|c| matches!(c, Change::Measure(x, _) if *x == id))
            {
                continue;
            }
            // A line count that stays in the bucket under the 15% rule.
            let n = loop {
                let n = 1 + (next() % 4000) as u32;
                if Bucket::next(Some(b), Measure::Lines(n)) == b {
                    break n;
                }
            };
            batch.push(Change::Measure(id, Measure::Lines(n)));
        }
        let s = r.step(&batch).unwrap();
        assert_eq!((s.moved, s.resized_in_place, s.relocated), (0, 0, 0));
    }
    let rep = r.report();
    assert_eq!(rep.moved, 0);
    assert_eq!(rep.worst.unwrap().share.num, 0);
    assert_eq!(rep.worst_cumulative.unwrap().share.num, 0);
    // No bucket changed, so no free cell changed.
    assert_eq!(rep.wasted_start.share, rep.wasted_end.share);
}

#[test]
fn additions_into_containers_with_room_move_nothing() {
    let h = synthetic_history(&small_params(4));
    let mut r = Replay::new(&h.tree, 10).unwrap();
    let modules: Vec<NodeId> = r
        .live()
        .layout()
        .containers
        .iter()
        .filter(|c| c.kind == ContainerKind::Module)
        .map(|c| c.node)
        .collect();
    let mut next_id = 1u64 << 40;
    for k in 0..40usize {
        let mut batch = Vec::new();
        for (j, &m) in modules.iter().enumerate().skip(k % 7).step_by(7) {
            // Bucket-0 files only, and never more than the free cells.
            let free = r.live().free_cells(m).unwrap();
            if free <= 1 {
                continue;
            }
            batch.push(Change::Add(
                FileIn {
                    id: NodeId(next_id),
                    measure: Measure::Lines(5),
                    first_commit: 1_000 + k as i64,
                    path: format!("new/{k}/{j}").into_bytes(),
                },
                m,
            ));
            next_id += 1;
        }
        assert!(!batch.is_empty());
        let s = r.step(&batch).unwrap();
        assert_eq!(s.added, batch.len());
        assert_eq!(
            (s.moved, s.relocated, s.grown, s.city_grew),
            (0, 0, 0, false)
        );
    }
    assert_eq!(r.report().moved, 0);
    assert_eq!(r.report().worst.unwrap().share.num, 0);
}
