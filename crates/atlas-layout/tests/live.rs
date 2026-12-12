//! Rules for change for files (SDD 4.3 rules 1, 2, 3 and 5) on surveyed
//! layouts: a seeded random walk checking the invariants and the "moves as
//! little as possible" properties after every change, an independent oracle
//! for rule 1, and determinism across runs and across a reload.

mod common;

use std::collections::BTreeMap;

use atlas_core::NodeId;
use atlas_layout::{
    Bucket, Change, ChangeError, ContainerIn, FileIn, Layout, LiveLayout, Measure, Moved, PlotRec,
    Rect, survey,
};
use common::tree::{Rng, lines, tree};

/// The inner rectangle of a container: the root has no border.
fn inner(l: &Layout, id: NodeId) -> Rect {
    let c = l.container(id).expect("container exists");
    if c.parent.is_none() {
        c.rect
    } else {
        c.rect.inner()
    }
}

fn plot_rect(p: &PlotRec) -> Rect {
    Rect {
        col: p.col,
        row: p.row,
        w: p.bucket.side(),
        h: p.bucket.side(),
    }
}

/// Rectangles of every direct child of `id` (sub-containers and plots).
fn child_rects(l: &Layout, id: NodeId) -> Vec<(NodeId, Rect)> {
    l.containers
        .iter()
        .filter(|c| c.parent == Some(id))
        .map(|c| (c.node, c.rect))
        .chain(
            l.plots
                .iter()
                .filter(|p| p.parent == id)
                .map(|p| (p.node, plot_rect(p))),
        )
        .collect()
}

/// The invariants of #88 for one container: every child inside the inner
/// rectangle, no two children overlapping.
fn check_container(l: &Layout, id: NodeId) {
    let r = inner(l, id);
    let kids = child_rects(l, id);
    let mut map = vec![false; (r.w * r.h) as usize];
    for (node, k) in kids {
        assert!(r.contains(k), "{node:?} outside {id:?}");
        for y in k.row - r.row..k.row - r.row + k.h {
            for x in k.col - r.col..k.col - r.col + k.w {
                let cell = &mut map[(y * r.w + x) as usize];
                assert!(!*cell, "{node:?} overlaps a sibling in {id:?}");
                *cell = true;
            }
        }
    }
}

fn check_all(l: &Layout) {
    for c in &l.containers {
        check_container(l, c.node);
    }
}

/// The step 1 key of a file in these trees (no pins, no roles).
fn key(f: &FileIn) -> (i64, &[u8], NodeId) {
    (f.first_commit, &f.path, f.id)
}

/// The tree kept in step with the changes, so a reload can be built.
struct Mirror {
    tree: ContainerIn,
    /// Module id -> (district index, module index).
    modules: BTreeMap<NodeId, (usize, usize)>,
    /// File id -> module id.
    files: BTreeMap<NodeId, NodeId>,
    next_file: u64,
}

impl Mirror {
    fn new(tree: ContainerIn) -> Mirror {
        let mut modules = BTreeMap::new();
        let mut files = BTreeMap::new();
        let mut next_file = 0;
        for (di, d) in tree.children.iter().enumerate() {
            for (mi, m) in d.children.iter().enumerate() {
                modules.insert(m.id, (di, mi));
                for f in &m.files {
                    files.insert(f.id, m.id);
                    next_file = next_file.max(f.id.0 + 1);
                }
            }
        }
        Mirror {
            tree,
            modules,
            files,
            next_file,
        }
    }

    fn module(&self, id: NodeId) -> &ContainerIn {
        let (d, m) = self.modules[&id];
        &self.tree.children[d].children[m]
    }

    fn module_mut(&mut self, id: NodeId) -> &mut ContainerIn {
        let (d, m) = self.modules[&id];
        &mut self.tree.children[d].children[m]
    }

    fn file(&self, id: NodeId) -> &FileIn {
        self.module(self.files[&id])
            .files
            .iter()
            .find(|f| f.id == id)
            .expect("file in its module")
    }

    fn take(&mut self, id: NodeId) -> FileIn {
        let m = self.files.remove(&id).expect("known file");
        let files = &mut self.module_mut(m).files;
        let i = files.iter().position(|f| f.id == id).expect("file");
        files.remove(i)
    }

    fn put(&mut self, f: FileIn, module: NodeId) {
        self.files.insert(f.id, module);
        self.module_mut(module).files.push(f);
    }

    /// Records a change that was applied.
    fn apply(&mut self, c: &Change) {
        match c.clone() {
            Change::Add(f, parent) => self.put(f, parent),
            Change::Remove(id) => {
                self.take(id);
            }
            Change::Measure(id, m) => {
                let module = self.files[&id];
                let f = self
                    .module_mut(module)
                    .files
                    .iter_mut()
                    .find(|f| f.id == id)
                    .expect("file");
                f.measure = m;
            }
            Change::Rename {
                id,
                new_path,
                new_parent,
            } => {
                let mut f = self.take(id);
                f.path = new_path;
                self.put(f, new_parent);
            }
            Change::AddContainer(..) => unreachable!("the file walk adds no containers"),
        }
    }

    /// A random change. Ids and paths are fresh for every new file.
    fn random_change(&mut self, rng: &mut Rng) -> Change {
        let module_ids: Vec<NodeId> = self.modules.keys().copied().collect();
        let file_ids: Vec<NodeId> = self.files.keys().copied().collect();
        let pick_module = |rng: &mut Rng| module_ids[rng.below(module_ids.len() as u64) as usize];
        let roll = rng.below(100);
        if roll < 30 || file_ids.is_empty() {
            let id = NodeId(self.next_file);
            self.next_file += 1;
            let parent = pick_module(rng);
            let path = format!("{}/n{}", path_str(&self.module(parent).path), id.0);
            return Change::Add(
                FileIn {
                    id,
                    measure: Measure::Lines(lines(rng)),
                    first_commit: rng.below(60) as i64,
                    path: path.into_bytes(),
                },
                parent,
            );
        }
        let id = file_ids[rng.below(file_ids.len() as u64) as usize];
        match roll {
            30..=54 => Change::Remove(id),
            55..=84 => Change::Measure(id, Measure::Lines(lines(rng))),
            _ => {
                let new_parent = if rng.below(2) == 0 {
                    self.files[&id]
                } else {
                    pick_module(rng)
                };
                let n = rng.below(1_000_000);
                let path = format!("{}/r{n}", path_str(&self.module(new_parent).path));
                Change::Rename {
                    id,
                    new_path: path.into_bytes(),
                    new_parent,
                }
            }
        }
    }
}

fn path_str(p: &[u8]) -> &str {
    std::str::from_utf8(p).expect("utf-8 test paths")
}

/// Independent rule 1: the free position for a `side` square in `module`
/// closest to the previous sibling of `f` (by step 1 key), ties north then
/// west. `skip` is ignored as an obstacle and as an anchor.
fn oracle(
    l: &Layout,
    mirror: &Mirror,
    module: NodeId,
    f: &FileIn,
    side: u32,
    skip: Option<NodeId>,
) -> Option<(u32, u32)> {
    let r = inner(l, module);
    let kids: Vec<Rect> = child_rects(l, module)
        .into_iter()
        .filter(|(n, _)| Some(*n) != skip)
        .map(|(_, r)| r)
        .collect();
    let prev = mirror
        .module(module)
        .files
        .iter()
        .filter(|s| Some(s.id) != skip && s.id != f.id && key(s) < key(f))
        .max_by(|a, b| key(a).cmp(&key(b)));
    let anchor = match prev {
        Some(s) => {
            let p = l.plot(s.id).expect("sibling placed");
            let s = i64::from(p.bucket.side());
            (2 * i64::from(p.col) + s, 2 * i64::from(p.row) + s)
        }
        None => (2 * i64::from(r.col), 2 * i64::from(r.row)),
    };
    let mut best: Option<(i64, u32, u32)> = None;
    for row in r.row..(r.row + r.h).saturating_sub(side - 1) {
        for col in r.col..(r.col + r.w).saturating_sub(side - 1) {
            let cand = Rect {
                col,
                row,
                w: side,
                h: side,
            };
            if kids.iter().any(|k| k.overlaps(cand)) {
                continue;
            }
            let dx = 2 * i64::from(col) + i64::from(side) - anchor.0;
            let dy = 2 * i64::from(row) + i64::from(side) - anchor.1;
            let c = (dx * dx + dy * dy, row, col);
            if best.is_none_or(|b| c < b) {
                best = Some(c);
            }
        }
    }
    best.map(|(_, row, col)| (col, row))
}

/// Applies `c` and checks every property of the rules for change against
/// the state before. Returns the result for the determinism tests.
fn step(live: &mut LiveLayout, mirror: &mut Mirror, c: &Change) -> Result<Vec<Moved>, ChangeError> {
    let before = live.layout();
    let held_before: Vec<NodeId> = before
        .plots
        .iter()
        .map(|p| p.node)
        .filter(|&n| live.is_held(n))
        .collect();
    let res = live.apply_file(c.clone());
    let after = live.layout();
    let Ok(report) = &res else {
        assert_eq!(after, before, "an error must change nothing: {c:?}");
        if let Err(ChangeError::NoRoom { container }) = res {
            // There really was no room: the oracle agrees.
            let (f, side, skip) = match c {
                Change::Add(f, _) => (f.clone(), Bucket::next(None, f.measure).side(), None),
                Change::Measure(id, m) => {
                    let p = before.plot(*id).unwrap();
                    (
                        mirror.file(*id).clone(),
                        Bucket::next(Some(p.bucket), *m).side(),
                        Some(*id),
                    )
                }
                Change::Rename { id, new_path, .. } => {
                    let mut f = mirror.file(*id).clone();
                    f.path = new_path.clone();
                    (f, before.plot(*id).unwrap().bucket.side(), None)
                }
                Change::Remove(_) => unreachable!("remove always has room"),
                Change::AddContainer(..) => unreachable!("not generated"),
            };
            assert_eq!(oracle(&before, mirror, container, &f, side, skip), None);
        }
        return res;
    };
    assert_eq!(after.containers, before.containers);
    // Nothing outside the report moved.
    let named: Vec<NodeId> = report.iter().map(|m| m.node).collect();
    for p in &before.plots {
        if !named.contains(&p.node) {
            assert_eq!(after.plot(p.node), Some(p), "{:?} moved: {c:?}", p.node);
        }
    }
    for m in report {
        let now = after.plot(m.node).map(|p| (p.col, p.row, p.bucket));
        let was = before.plot(m.node).map(|p| (p.col, p.row, p.bucket));
        assert_eq!((m.from, m.to), (was, now));
    }
    // Rule 3 hold: other files in the report are held files that grew in
    // place once the change freed the cells east and south of them.
    let changed = match c {
        Change::Add(f, _) => f.id,
        Change::Remove(id) | Change::Measure(id, _) | Change::Rename { id, .. } => *id,
        Change::AddContainer(..) => unreachable!("not generated"),
    };
    let (own, grew): (Vec<Moved>, Vec<Moved>) = report.iter().partition(|m| m.node == changed);
    for m in &grew {
        let (Some(a), Some(z)) = (m.from, m.to) else {
            panic!("a held file only grows: {m:?}");
        };
        assert_eq!((a.0, a.1), (z.0, z.1), "a held file grows in place");
        assert!(z.2 > a.2);
        assert!(held_before.contains(&m.node), "{:?} was not held", m.node);
        check_container(&after, after.plot(m.node).unwrap().parent);
    }
    let report = &own;
    match c {
        Change::Add(f, parent) => {
            assert_eq!(report.len(), 1);
            let side = Bucket::next(None, f.measure).side();
            let want = oracle(&before, mirror, *parent, f, side, None).unwrap();
            let p = after.plot(f.id).unwrap();
            assert_eq!((p.col, p.row), want, "rule 1 position: {c:?}");
            check_container(&after, *parent);
        }
        Change::Remove(id) => {
            assert_eq!(report.len(), 1);
            assert!(after.plot(*id).is_none());
        }
        Change::Measure(id, m) => {
            let old = *before.plot(*id).unwrap();
            let nb = Bucket::next(Some(old.bucket), *m);
            let new = *after.plot(*id).unwrap();
            let in_place = Rect {
                col: old.col,
                row: old.row,
                w: nb.side(),
                h: nb.side(),
            };
            let fits_now = inner(&before, old.parent).contains(in_place)
                && child_rects(&before, old.parent)
                    .iter()
                    .all(|(n, r)| *n == *id || !r.overlaps(in_place));
            if nb > old.bucket && !fits_now {
                // Rule 3 (decision 0030): it keeps its plot and footprint.
                assert!(report.is_empty());
                assert_eq!(new, old);
                assert!(live.is_held(*id));
            } else if nb == old.bucket {
                assert!(report.is_empty());
                assert_eq!(new, old);
                assert!(!live.is_held(*id));
            } else {
                assert_eq!(new.bucket, nb);
                assert!(!live.is_held(*id));
                assert_eq!(report.len(), 1);
                // In place when it fits there (always when shrinking).
                let in_place = Rect {
                    col: old.col,
                    row: old.row,
                    w: nb.side(),
                    h: nb.side(),
                };
                let fits = inner(&before, old.parent).contains(in_place)
                    && child_rects(&before, old.parent)
                        .iter()
                        .all(|(n, r)| *n == *id || !r.overlaps(in_place));
                assert!(nb > old.bucket || fits, "shrinking always fits");
                if fits {
                    assert_eq!((new.col, new.row), (old.col, old.row));
                } else {
                    let f = mirror.file(*id).clone();
                    let want =
                        oracle(&before, mirror, old.parent, &f, nb.side(), Some(*id)).unwrap();
                    assert_eq!((new.col, new.row), want, "rule 3 move: {c:?}");
                }
            }
            check_container(&after, old.parent);
        }
        Change::Rename {
            id,
            new_path,
            new_parent,
        } => {
            let old = *before.plot(*id).unwrap();
            let new = *after.plot(*id).unwrap();
            assert_eq!(new.parent, *new_parent);
            // A held file placed at its old bucket grows in place there when
            // it can (rule 3); otherwise the bucket stays.
            let want_bucket = Bucket::next(Some(old.bucket), mirror.file(*id).measure);
            assert!(
                new.bucket == old.bucket || (held_before.contains(id) && new.bucket == want_bucket),
                "{c:?}"
            );
            if old.parent == *new_parent {
                assert!(report.is_empty());
                assert_eq!(new, old, "a rename inside a container keeps the plot");
            } else {
                assert_eq!(report.len(), 1);
                let mut f = mirror.file(*id).clone();
                f.path = new_path.clone();
                let want =
                    oracle(&before, mirror, *new_parent, &f, old.bucket.side(), None).unwrap();
                assert_eq!((new.col, new.row), want, "rule 5 move: {c:?}");
                check_container(&after, old.parent);
            }
            check_container(&after, *new_parent);
        }
        Change::AddContainer(..) => unreachable!("not generated"),
    }
    mirror.apply(c);
    res
}

fn start(seed: u64) -> (LiveLayout, Mirror) {
    let t = tree(3, 6, 12, seed);
    let layout = survey(&t);
    check_all(&layout);
    let live = LiveLayout::from_layout(layout, &t).expect("survey layout is valid");
    (live, Mirror::new(t))
}

#[test]
fn random_walk_keeps_invariants_and_moves_little() {
    let (mut live, mut mirror) = start(7);
    let mut rng = Rng(0xA71A5);
    let mut counts = [0usize; 2];
    for i in 0..100_000 {
        let c = mirror.random_change(&mut rng);
        counts[usize::from(step(&mut live, &mut mirror, &c).is_err())] += 1;
        if i % 5_000 == 0 {
            check_all(&live.layout());
        }
    }
    check_all(&live.layout());
    // The walk must exercise both outcomes.
    eprintln!("walk outcomes (ok, err): {counts:?}");
    assert!(counts[0] > 50_000 && counts[1] > 1_000, "{counts:?}");
}

/// The changes, their results and the final layout of a run.
type Run = (Vec<Change>, Vec<Result<Vec<Moved>, ChangeError>>, Layout);

fn run(seed: u64, n: usize) -> Run {
    let (mut live, mut mirror) = start(seed);
    let mut rng = Rng(seed ^ 0x5EED);
    let mut changes = Vec::new();
    let mut results = Vec::new();
    for _ in 0..n {
        let c = mirror.random_change(&mut rng);
        results.push(step(&mut live, &mut mirror, &c));
        changes.push(c);
    }
    (changes, results, live.layout())
}

#[test]
fn same_changes_give_the_same_layout() {
    let a = run(11, 5_000);
    let b = run(11, 5_000);
    assert_eq!(a.0, b.0);
    assert_eq!(a.1, b.1);
    assert_eq!(a.2, b.2);
}

#[test]
fn result_is_independent_of_how_the_layout_was_reached() {
    // One run straight through; another rebuilt from its layout and tree
    // half way (as a reloaded lock would be), then given the same changes.
    let (changes, _, straight) = run(23, 6_000);
    let (mut live, mut mirror) = start(23);
    for (i, c) in changes.iter().enumerate() {
        if i == 3_000 {
            let layout = live.layout();
            live = LiveLayout::from_layout(layout, &mirror.tree).expect("reload");
        }
        let _ = step(&mut live, &mut mirror, c);
    }
    assert_eq!(live.layout(), straight);
    // And a rebuild from the final state gives back the same layout.
    let again = LiveLayout::from_layout(live.layout(), &mirror.tree).unwrap();
    assert_eq!(again.layout(), straight);
}

#[test]
fn move_to_another_container_is_one_trip() {
    let (mut live, mut mirror) = start(5);
    let l = live.layout();
    let file = l.plots[0];
    let other = mirror
        .modules
        .keys()
        .copied()
        .find(|&m| m != file.parent)
        .unwrap();
    let c = Change::Rename {
        id: file.node,
        new_path: b"moved/file".to_vec(),
        new_parent: other,
    };
    match step(&mut live, &mut mirror, &c) {
        Ok(r) => {
            assert_eq!(r.len(), 1);
            assert_eq!(r[0].node, file.node);
            assert_eq!(r[0].from, Some((file.col, file.row, file.bucket)));
            assert!(r[0].to.is_some());
            assert_eq!(live.plot(file.node).unwrap().parent, other);
        }
        Err(e) => assert_eq!(e, ChangeError::NoRoom { container: other }),
    }
}

#[test]
fn bad_changes_are_refused() {
    let (mut live, mirror) = start(3);
    let before = live.layout();
    let module = *mirror.modules.keys().next().unwrap();
    let existing = before.plots[0];
    let f = FileIn {
        id: existing.node,
        measure: Measure::Lines(1),
        first_commit: 0,
        path: b"dup".to_vec(),
    };
    assert_eq!(
        live.apply_file(Change::Add(f.clone(), module)),
        Err(ChangeError::DuplicateFile(existing.node))
    );
    assert_eq!(
        live.apply_file(Change::Add(f, NodeId(999_999))),
        Err(ChangeError::UnknownContainer(NodeId(999_999)))
    );
    for c in [
        Change::Remove(NodeId(7)),
        Change::Measure(NodeId(7), Measure::Lines(3)),
        Change::Rename {
            id: NodeId(7),
            new_path: Vec::new(),
            new_parent: module,
        },
    ] {
        assert_eq!(live.apply_file(c), Err(ChangeError::UnknownFile(NodeId(7))));
    }
    assert_eq!(
        live.apply_file(Change::Rename {
            id: existing.node,
            new_path: Vec::new(),
            new_parent: NodeId(999_999),
        }),
        Err(ChangeError::UnknownContainer(NodeId(999_999)))
    );
    assert_eq!(live.layout(), before);
}

#[test]
fn mismatched_tree_and_layout_are_refused() {
    use atlas_layout::BuildError;
    let t = tree(1, 2, 4, 9);
    let layout = survey(&t);
    // A file missing from the layout.
    let mut l = layout.clone();
    let gone = l.plots.remove(0);
    assert_eq!(
        LiveLayout::from_layout(l, &t).unwrap_err(),
        BuildError::MissingPlot(gone.node)
    );
    // A plot not in the tree.
    let mut t2 = t.clone();
    let f = t2.children[0].children[0].files.remove(0);
    assert_eq!(
        LiveLayout::from_layout(layout.clone(), &t2).unwrap_err(),
        BuildError::NotInTree(f.id)
    );
    // Two plots on one cell.
    let mut l = layout.clone();
    let (a, b) = {
        let first = l.plots[0];
        let i = l
            .plots
            .iter()
            .position(|p| p.parent == first.parent && p.node != first.node)
            .unwrap();
        (first, i)
    };
    l.plots[b].col = a.col;
    l.plots[b].row = a.row;
    l.plots[b].bucket = a.bucket;
    let e = LiveLayout::from_layout(l, &t).unwrap_err();
    assert!(matches!(e, BuildError::Overlap(_)), "{e:?}");
    // A root larger than the extent.
    let mut l = layout.clone();
    l.extent.0 -= 1;
    assert_eq!(
        LiveLayout::from_layout(l, &t).unwrap_err(),
        BuildError::OutOfBounds(t.id)
    );
    // A plot outside its module.
    let mut l = layout;
    l.plots[0].col = 0;
    assert_eq!(
        LiveLayout::from_layout(l.clone(), &t).unwrap_err(),
        BuildError::OutOfBounds(l.plots[0].node)
    );
}
