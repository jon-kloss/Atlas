//! Re-survey advice and the explicit re-survey (story #92): thresholds,
//! baseline round trip, preview equals a fresh survey, nothing changes until
//! the caller commits, and nothing re-surveys on its own.

mod common;

use atlas_core::NodeId;
use atlas_layout::lock_io::{load_baseline, save_baseline};
use atlas_layout::resurvey::resurvey_count;
use atlas_layout::{
    Change, ContainerIn, FileIn, Layout, LiveLayout, Lock, MOVED_PER_MILLE, Measure, advice,
    commit, emptiness, moved_since, resurvey, survey,
};
use common::tree::{FIRST_FILE_ID, Rng, lines, tree};

fn live_of(t: &ContainerIn) -> (Layout, LiveLayout) {
    let l = survey(t);
    (l.clone(), LiveLayout::from_layout(l, t).unwrap())
}

fn files_of(c: &ContainerIn, out: &mut Vec<NodeId>) {
    out.extend(c.files.iter().map(|f| f.id));
    for s in &c.children {
        files_of(s, out);
    }
}

fn modules_of<'a>(c: &'a ContainerIn, out: &mut Vec<&'a ContainerIn>) {
    if !c.files.is_empty() {
        out.push(c);
    }
    for s in &c.children {
        modules_of(s, out);
    }
}

#[test]
fn fresh_survey_offers_nothing() {
    for seed in 1..6 {
        let t = tree(4, 8, 12, seed);
        let (l, live) = live_of(&t);
        let base = Lock::from(&l);
        let a = advice(&live, &t, Some(&base));
        assert!(!a.offer, "seed {seed}: {a:?}");
        assert_eq!(a.moved_per_mille, Some(0));
        assert_eq!(a.emptiest.map(|e| e.1), Some(0));
        assert!(emptiness(&live, &l).iter().all(|e| e.1 == 0));
    }
}

#[test]
fn moved_threshold_is_exact_at_ten_percent() {
    let t = tree(10, 10, 30, 3);
    let (l, live) = live_of(&t);
    let mut base = Lock::from(&l);
    assert!(base.plots.len() >= 1000);
    base.plots.truncate(1000);
    for k in [99usize, 100, 101] {
        let mut b = base.clone();
        for p in b.plots.iter_mut().take(k) {
            p.col += 1;
        }
        assert_eq!(moved_since(&b, &l), (k as u64, 1000));
        let a = advice(&live, &t, Some(&b));
        assert_eq!(a.moved_per_mille, Some(k as u32), "k={k}");
        assert_eq!(a.offer, k > 100, "k={k}");
    }
    assert_eq!(MOVED_PER_MILLE, 100);
}

#[test]
fn no_baseline_means_unknown_moved_and_only_emptiness_offers() {
    let t = tree(3, 5, 10, 9);
    let (_, live) = live_of(&t);
    let a = advice(&live, &t, None);
    assert_eq!(a.moved_per_mille, None);
    assert!(!a.offer);
}

/// Removes every file of the tree but one in `keep` of each module.
fn thin(t: &ContainerIn, keep: usize) -> ContainerIn {
    let mut c = t.clone();
    fn go(c: &mut ContainerIn, keep: usize) {
        c.files.truncate(keep);
        for s in &mut c.children {
            go(s, keep);
        }
    }
    go(&mut c, keep);
    c
}

#[test]
fn deleting_most_files_offers_and_declining_changes_nothing() {
    let t = tree(2, 4, 40, 5);
    let (l, mut live) = live_of(&t);
    let thinned = thin(&t, 2);
    let mut gone = Vec::new();
    files_of(&t, &mut gone);
    let mut kept = Vec::new();
    files_of(&thinned, &mut kept);
    let batch: Vec<Change> = gone
        .into_iter()
        .filter(|f| !kept.contains(f))
        .map(Change::Remove)
        .collect();
    live.apply(&batch).unwrap();
    let base = Lock::from(&l);
    let a = advice(&live, &thinned, Some(&base));
    assert!(a.offer);
    assert!(a.emptiest.unwrap().1 > 400, "{a:?}");
    // Asking for advice, or declining the preview, changes nothing.
    let before = live.layout();
    let _ = resurvey(&thinned, &live.layout());
    assert_eq!(live.layout(), before);
    assert_eq!(advice(&live, &thinned, Some(&base)), a);
}

#[test]
fn preview_equals_a_fresh_survey_and_changes_nothing() {
    let t = tree(3, 6, 20, 11);
    let (l, mut live) = live_of(&t);
    // Drift the layout first.
    let mut mods = Vec::new();
    modules_of(&t, &mut mods);
    let m = mods[0].id;
    live.apply(&[Change::Add(
        FileIn {
            id: NodeId(FIRST_FILE_ID + 10_000),
            measure: Measure::Lines(300),
            first_commit: 99,
            path: b"x/new".to_vec(),
        },
        m,
    )])
    .unwrap();
    let mut t2 = t.clone();
    fn add(c: &mut ContainerIn, m: NodeId) {
        if c.id == m {
            c.files.push(FileIn {
                id: NodeId(FIRST_FILE_ID + 10_000),
                measure: Measure::Lines(300),
                first_commit: 99,
                path: b"x/new".to_vec(),
            });
        }
        for s in &mut c.children {
            add(s, m);
        }
    }
    add(&mut t2, m);
    let current = live.layout();
    let snapshot = live.layout();
    let p = resurvey(&t2, &current);
    assert_eq!(p.after, survey(&t2));
    assert_eq!(p.before, current);
    assert_eq!(live.layout(), snapshot);
    assert_eq!(current, snapshot);
    // Every moved entry differs, and every difference is listed.
    assert!(p.moved.iter().all(|m| m.from != m.to));
    assert!(p.moved.windows(2).all(|w| w[0].node < w[1].node));
    let _ = l;
}

#[test]
fn commit_clears_the_offer_and_the_baseline_equals_the_new_layout() {
    let t = tree(2, 4, 40, 5);
    let (l, mut live) = live_of(&t);
    let thinned = thin(&t, 2);
    let mut all = Vec::new();
    files_of(&t, &mut all);
    let mut kept = Vec::new();
    files_of(&thinned, &mut kept);
    let batch: Vec<Change> = all
        .into_iter()
        .filter(|f| !kept.contains(f))
        .map(Change::Remove)
        .collect();
    live.apply(&batch).unwrap();
    let base = Lock::from(&l);
    assert!(advice(&live, &thinned, Some(&base)).offer);

    let preview = resurvey(&thinned, &live.layout());
    let after = preview.after.clone();
    let (live2, baseline) = commit(preview, &thinned).unwrap();
    assert_eq!(baseline, Lock::from(&after));
    assert_eq!(live2.layout(), after);
    let a = advice(&live2, &thinned, Some(&baseline));
    assert!(!a.offer, "{a:?}");
    assert_eq!(a.moved_per_mille, Some(0));
}

#[test]
fn baseline_round_trips_on_disk_and_missing_is_none() {
    let t = tree(2, 3, 9, 2);
    let (l, _) = live_of(&t);
    let dir = std::env::temp_dir().join(format!("atlas-resurvey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(load_baseline(&dir).unwrap().is_none());
    let lock = Lock::from(&l);
    let path = save_baseline(&dir, &lock).unwrap();
    assert!(path.ends_with("layout.survey"));
    assert_eq!(load_baseline(&dir).unwrap(), Some(lock));
    // The personal lock file is not touched.
    assert!(!dir.join("layout.lock").exists());
    std::fs::write(dir.join("layout.survey"), "garbage").unwrap();
    assert!(load_baseline(&dir).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_resurveys_on_its_own() {
    let t = tree(3, 6, 12, 21);
    let mut live = LiveLayout::from_layout(survey(&t), &t).unwrap();
    let mut mods = Vec::new();
    modules_of(&t, &mut mods);
    let mut files = Vec::new();
    files_of(&t, &mut files);
    let mut rng = Rng(7);
    let mut next = FIRST_FILE_ID + 1_000_000;
    let base = Lock::from(&live.layout());
    for _ in 0..500 {
        let mut batch = Vec::new();
        let mut added = Vec::new();
        for _ in 0..1 + rng.below(5) {
            match rng.below(3) {
                0 if files.len() > 20 => {
                    let i = rng.below(files.len() as u64) as usize;
                    let f = files.swap_remove(i);
                    if !batch.contains(&Change::Remove(f))
                        && !batch
                            .iter()
                            .any(|c| matches!(c, Change::Measure(n, _) if *n == f))
                    {
                        batch.push(Change::Remove(f));
                    } else {
                        files.push(f);
                    }
                }
                1 => {
                    let m = mods[rng.below(mods.len() as u64) as usize].id;
                    next += 1;
                    added.push(NodeId(next));
                    batch.push(Change::Add(
                        FileIn {
                            id: NodeId(next),
                            measure: Measure::Lines(lines(&mut rng)),
                            first_commit: 1000,
                            path: format!("n/{next}").into_bytes(),
                        },
                        m,
                    ));
                }
                _ => {
                    let f = files[rng.below(files.len() as u64) as usize];
                    if !batch.iter().any(|c| match c {
                        Change::Remove(n) | Change::Measure(n, _) => *n == f,
                        _ => false,
                    }) {
                        batch.push(Change::Measure(f, Measure::Lines(lines(&mut rng))));
                    }
                }
            }
        }
        live.apply(&batch).unwrap();
        files.extend(added);
        // Reading advice never re-surveys either.
        let _ = emptiness(&live, &live.layout());
    }
    assert_eq!(resurvey_count(), 0);
    let _ = base;
}
