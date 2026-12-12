//! Rules for change for containers and batches (SDD 4.3 rule 4, story #91)
//! on surveyed layouts: seeded random histories of batches checked against
//! an independent mirror of the tree after every batch, order independence,
//! reload equivalence, and brute-force oracles for rule 1 after growth.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use atlas_core::NodeId;
use atlas_layout::{
    BatchReport, Bucket, Change, ContainerIn, ContainerKind, FileIn, Layout, LiveLayout, Measure,
    Moved, PlotRec, Rect, survey,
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

/// The invariants of #88 at every level: every child inside its parent's
/// inner rectangle, no two siblings overlapping, the city inside the extent.
fn check_all(l: &Layout) {
    let root = l.containers.iter().find(|c| c.parent.is_none()).unwrap();
    let whole = Rect {
        col: 0,
        row: 0,
        w: l.extent.0,
        h: l.extent.1,
    };
    assert!(whole.contains(root.rect));
    for c in &l.containers {
        let r = inner(l, c.node);
        let kids = child_rects(l, c.node);
        let mut map = vec![false; (r.w * r.h) as usize];
        for (node, k) in kids {
            assert!(r.contains(k), "{node:?} outside {:?}", c.node);
            for y in k.row - r.row..k.row - r.row + k.h {
                for x in k.col - r.col..k.col - r.col + k.w {
                    let cell = &mut map[(y * r.w + x) as usize];
                    assert!(!*cell, "{node:?} overlaps a sibling in {:?}", c.node);
                    *cell = true;
                }
            }
        }
    }
}

type Key = ((u8, u32), u8, i64, Vec<u8>, NodeId);

fn container_key(c: &ContainerIn) -> Key {
    let role = if c.kind == ContainerKind::District {
        c.role as u8
    } else {
        0
    };
    ((1, 0), role, c.first_commit, c.path.clone(), c.id)
}

fn file_key(f: &FileIn) -> Key {
    ((1, 0), 0, f.first_commit, f.path.clone(), f.id)
}

/// The tree kept in step with the batches, flat so containers can come and
/// go: each container without its children, with its parent.
#[derive(Clone)]
struct Mirror {
    root: NodeId,
    conts: BTreeMap<NodeId, (ContainerIn, Option<NodeId>)>,
    files: BTreeMap<NodeId, (FileIn, NodeId)>,
    next_id: u64,
}

impl Mirror {
    fn new(t: &ContainerIn) -> Mirror {
        let mut m = Mirror {
            root: t.id,
            conts: BTreeMap::new(),
            files: BTreeMap::new(),
            next_id: 0,
        };
        m.insert(t, None);
        m.next_id = m
            .files
            .keys()
            .chain(m.conts.keys())
            .map(|i| i.0)
            .max()
            .unwrap()
            + 1;
        m
    }

    fn insert(&mut self, c: &ContainerIn, parent: Option<NodeId>) {
        let mut bare = c.clone();
        bare.children.clear();
        bare.files.clear();
        self.conts.insert(c.id, (bare, parent));
        for f in &c.files {
            self.files.insert(f.id, (f.clone(), c.id));
        }
        for s in &c.children {
            self.insert(s, Some(c.id));
        }
    }

    fn tree(&self) -> ContainerIn {
        self.build(self.root)
    }

    fn build(&self, id: NodeId) -> ContainerIn {
        let mut c = self.conts[&id].0.clone();
        c.children = self
            .conts
            .iter()
            .filter(|(_, (_, p))| *p == Some(id))
            .map(|(&k, _)| self.build(k))
            .collect();
        c.files = self
            .files
            .values()
            .filter(|(_, p)| *p == id)
            .map(|(f, _)| f.clone())
            .collect();
        c
    }

    fn of_kind(&self, kind: ContainerKind) -> Vec<NodeId> {
        self.conts
            .iter()
            .filter(|(_, (c, _))| c.kind == kind)
            .map(|(&k, _)| k)
            .collect()
    }

    fn fresh(&mut self) -> NodeId {
        self.next_id += 1;
        NodeId(self.next_id)
    }

    /// Step 1 keys of the children of `id`, sorted, with their ids.
    fn kids(&self, id: NodeId) -> Vec<Key> {
        let mut v: Vec<Key> = self
            .conts
            .values()
            .filter(|(_, p)| *p == Some(id))
            .map(|(c, _)| container_key(c))
            .chain(
                self.files
                    .values()
                    .filter(|(_, p)| *p == id)
                    .map(|(f, _)| file_key(f)),
            )
            .collect();
        v.sort();
        v
    }

    /// Records a batch that was applied, independently of the layout code:
    /// the end state does not depend on the order, and emptied containers
    /// go at the end.
    fn apply(&mut self, batch: &[Change]) {
        for c in batch {
            match c {
                Change::Add(f, parent) => {
                    self.files.insert(f.id, (f.clone(), *parent));
                }
                Change::Remove(id) => {
                    self.files.remove(id);
                }
                Change::Measure(id, m) => {
                    self.files.get_mut(id).unwrap().0.measure = *m;
                }
                Change::Rename {
                    id,
                    new_path,
                    new_parent,
                } => {
                    let e = self.files.get_mut(id).unwrap();
                    e.0.path = new_path.clone();
                    e.1 = *new_parent;
                }
                Change::AddContainer(c, parent) => self.insert(c, Some(*parent)),
            }
        }
        loop {
            let empty: Vec<NodeId> = self
                .conts
                .keys()
                .copied()
                .filter(|&id| id != self.root && self.kids(id).is_empty())
                .collect();
            if empty.is_empty() {
                break;
            }
            for id in empty {
                self.conts.remove(&id);
            }
        }
    }

    fn new_file(&mut self, rng: &mut Rng, dir: &[u8]) -> FileIn {
        let id = self.fresh();
        FileIn {
            id,
            measure: Measure::Lines(lines(rng)),
            first_commit: rng.below(60) as i64,
            path: format!("{}/n{}", std::str::from_utf8(dir).unwrap(), id.0).into_bytes(),
        }
    }

    fn new_container(&mut self, rng: &mut Rng, kind: ContainerKind, dir: &[u8]) -> ContainerIn {
        let id = self.fresh();
        ContainerIn {
            id,
            kind,
            role: atlas_layout::Role::Library,
            pinned_order: None,
            first_commit: rng.below(60) as i64,
            path: format!("{}/c{}", std::str::from_utf8(dir).unwrap(), id.0).into_bytes(),
            children: Vec::new(),
            files: Vec::new(),
        }
    }

    /// A random batch of `n` changes, each file named once (or by a measure
    /// and a rename together). Ids of new files and containers are fresh.
    fn random_batch(&mut self, rng: &mut Rng, n: usize) -> Vec<Change> {
        let modules = self.of_kind(ContainerKind::Module);
        let districts = self.of_kind(ContainerKind::District);
        let files: Vec<NodeId> = self.files.keys().copied().collect();
        let mut used: BTreeSet<NodeId> = BTreeSet::new();
        let mut out = Vec::new();
        let pick = |rng: &mut Rng, v: &[NodeId]| v[rng.below(v.len() as u64) as usize];
        for _ in 0..n {
            let roll = rng.below(100);
            let free_file = |rng: &mut Rng, used: &mut BTreeSet<NodeId>| {
                if files.is_empty() {
                    return None;
                }
                let id = pick(rng, &files);
                used.insert(id).then_some(id)
            };
            match roll {
                0..=29 => {
                    let m = pick(rng, &modules);
                    let dir = self.conts[&m].0.path.clone();
                    let f = self.new_file(rng, &dir);
                    out.push(Change::Add(f, m));
                }
                30..=49 => {
                    if let Some(id) = free_file(rng, &mut used) {
                        out.push(Change::Remove(id));
                    }
                }
                50..=74 => {
                    if let Some(id) = free_file(rng, &mut used) {
                        out.push(Change::Measure(id, Measure::Lines(lines(rng))));
                    }
                }
                75..=87 => {
                    if let Some(id) = free_file(rng, &mut used) {
                        let parent = if rng.below(2) == 0 {
                            self.files[&id].1
                        } else {
                            pick(rng, &modules)
                        };
                        let dir = String::from_utf8(self.conts[&parent].0.path.clone()).unwrap();
                        out.push(Change::Rename {
                            id,
                            new_path: format!("{dir}/r{}", rng.below(1_000_000)).into_bytes(),
                            new_parent: parent,
                        });
                        if rng.below(3) == 0 {
                            out.push(Change::Measure(id, Measure::Lines(lines(rng))));
                        }
                    }
                }
                88..=96 => {
                    // A new module, sometimes taking an existing file along.
                    let d = pick(rng, &districts);
                    let dir = self.conts[&d].0.path.clone();
                    let mut m = self.new_container(rng, ContainerKind::Module, &dir);
                    for _ in 0..1 + rng.below(4) {
                        let f = self.new_file(rng, &m.path.clone());
                        m.files.push(f);
                    }
                    if rng.below(2) == 0
                        && let Some(id) = free_file(rng, &mut used)
                    {
                        let mut f = self.files[&id].0.clone();
                        f.path = format!("{}/moved{}", path(&m.path), id.0).into_bytes();
                        m.files.push(f);
                    }
                    out.push(Change::AddContainer(m, d));
                }
                _ => {
                    // A new district with one or two modules.
                    let mut d = self.new_container(rng, ContainerKind::District, b"");
                    for _ in 0..1 + rng.below(2) {
                        let mut m = self.new_container(rng, ContainerKind::Module, &d.path.clone());
                        for _ in 0..1 + rng.below(3) {
                            let f = self.new_file(rng, &m.path.clone());
                            m.files.push(f);
                        }
                        d.children.push(m);
                    }
                    out.push(Change::AddContainer(d, self.root));
                }
            }
        }
        out
    }
}

fn path(p: &[u8]) -> &str {
    std::str::from_utf8(p).unwrap()
}

fn place(p: &PlotRec) -> (u32, u32, Bucket) {
    (p.col, p.row, p.bucket)
}

/// Every file whose place differs between two layouts.
fn diff(before: &Layout, after: &Layout) -> Vec<Moved> {
    let ids: BTreeSet<NodeId> = before
        .plots
        .iter()
        .chain(&after.plots)
        .map(|p| p.node)
        .collect();
    ids.into_iter()
        .filter_map(|node| {
            let from = before.plot(node).map(place);
            let to = after.plot(node).map(place);
            (from != to).then_some(Moved { node, from, to })
        })
        .collect()
}

/// The ancestors of a container in `l`, nearest first.
fn ancestors(l: &Layout, id: NodeId) -> Vec<NodeId> {
    let mut v = Vec::new();
    let mut cur = l.container(id).and_then(|c| c.parent);
    while let Some(p) = cur {
        v.push(p);
        cur = l.container(p).and_then(|c| c.parent);
    }
    v
}

/// Checks one applied batch against the layouts before and after it and
/// the mirror after it.
fn check_batch(
    before: &Layout,
    after: &Layout,
    held: (&BTreeSet<NodeId>, &BTreeSet<NodeId>),
    mirror: &Mirror,
    batch: &[Change],
    r: &BatchReport,
) {
    let (held_before, held_after) = held;
    check_all(after);
    // The layout holds exactly the mirror's tree, annexes read as their
    // containers.
    let conts: Vec<(NodeId, Option<NodeId>)> = after
        .tree_containers()
        .iter()
        .map(|c| (c.node, c.parent.map(|p| after.owner(p))))
        .collect();
    let want: Vec<(NodeId, Option<NodeId>)> =
        mirror.conts.iter().map(|(&k, (_, p))| (k, *p)).collect();
    assert_eq!(conts, want, "containers and parents");
    let plots: Vec<(NodeId, NodeId)> = after
        .plots
        .iter()
        .map(|p| (p.node, after.owner(p.parent)))
        .collect();
    let want: Vec<(NodeId, NodeId)> = mirror.files.iter().map(|(&k, (_, p))| (k, *p)).collect();
    assert_eq!(plots, want, "files and parents");
    check_annexes(after);

    // The report is exact; annexes are not containers of the tree.
    assert_eq!(r.moved, diff(before, after), "move report");
    let b: BTreeSet<NodeId> = before.tree_containers().iter().map(|c| c.node).collect();
    let a: BTreeSet<NodeId> = after.tree_containers().iter().map(|c| c.node).collect();
    assert_eq!(r.added, a.difference(&b).copied().collect::<Vec<_>>());
    assert_eq!(r.removed, b.difference(&a).copied().collect::<Vec<_>>());
    assert_eq!(r.city_grew, after.extent != before.extent);
    assert!(after.extent.0 >= before.extent.0 && after.extent.1 >= before.extent.1);
    // Rule 4 (decision 0030): nothing already placed is carried anywhere.
    assert!(r.relocated.is_empty(), "nothing relocates");

    // Containers never shrink; one that changed grew or moved by rule 4,
    // or was carried by an ancestor that moved.
    let relocated: BTreeSet<NodeId> = r.relocated.iter().copied().collect();
    for c in &after.containers {
        let Some(old) = before.container(c.node) else {
            continue;
        };
        if c.parent.is_none() {
            continue;
        }
        assert!(
            c.rect.w >= old.rect.w && c.rect.h >= old.rect.h,
            "{:?} shrank",
            c.node
        );
        let grew = (c.rect.w, c.rect.h) != (old.rect.w, old.rect.h);
        assert_eq!(grew, r.grown.contains(&c.node), "grown list: {:?}", c.node);
        if (c.rect.col, c.rect.row) != (old.rect.col, old.rect.row) {
            assert!(
                relocated.contains(&c.node)
                    || ancestors(after, c.node)
                        .iter()
                        .any(|a| relocated.contains(a)),
                "{:?} moved without rule 4",
                c.node
            );
        }
    }

    // A plot moved only if a change named it or a container carried it.
    let named: BTreeSet<NodeId> = batch
        .iter()
        .flat_map(|c| -> Vec<NodeId> {
            match c {
                Change::Add(f, _) => vec![f.id],
                Change::Remove(id) | Change::Measure(id, _) => vec![*id],
                Change::Rename { id, .. } => vec![*id],
                Change::AddContainer(c, _) => {
                    let mut v = Vec::new();
                    let mut st = vec![c];
                    while let Some(s) = st.pop() {
                        v.extend(s.files.iter().map(|f| f.id));
                        st.extend(&s.children);
                    }
                    v
                }
            }
        })
        .collect();
    for m in &r.moved {
        if named.contains(&m.node) {
            continue;
        }
        // Only a held file that grows in place (rule 3).
        let (a, z) = (m.from.unwrap(), m.to.unwrap());
        assert_eq!(
            (a.0, a.1),
            (z.0, z.1),
            "{:?} moved without a reason",
            m.node
        );
        assert!(z.2 > a.2, "{:?} changed without a reason", m.node);
        assert!(held_before.contains(&m.node), "{:?} was not held", m.node);
    }
    // Buckets follow hysteresis, or the file is held at its old bucket.
    for c in batch {
        if let Change::Measure(id, m) = c {
            let old = before.plot(*id).unwrap().bucket;
            let now = after.plot(*id).unwrap().bucket;
            let want = Bucket::next(Some(old), *m);
            assert!(
                now == want || (now == old && want > old && held_after.contains(id)),
                "{id:?}: {old:?} -> {now:?}, want {want:?}"
            );
        }
    }
    // Held means drawn below the bucket its size gives.
    for p in &after.plots {
        let want = Bucket::next(Some(p.bucket), mirror.files[&p.node].0.measure);
        assert_eq!(
            want > p.bucket,
            held_after.contains(&p.node),
            "{:?}",
            p.node
        );
    }
}

/// Annex records: one container record each, of the container's kind, in
/// the container's parent or one of its annexes, holding something.
fn check_annexes(l: &Layout) {
    for a in &l.annexes {
        let rec = l
            .container(a.annex)
            .expect("an annex has a container record");
        let owner = l.container(a.container).expect("its container exists");
        assert!(l.annex(a.container).is_none(), "an annex of an annex");
        assert_eq!(rec.rect, a.rect());
        assert_eq!(rec.kind, owner.kind);
        assert_eq!(
            rec.parent.map(|p| l.owner(p)),
            owner.parent.map(|p| l.owner(p))
        );
        assert!(
            !child_rects(l, a.annex).is_empty(),
            "an empty annex is gone: {:?}",
            a.annex
        );
    }
    let recs = l
        .containers
        .iter()
        .filter(|c| l.annex(c.node).is_some())
        .count();
    assert_eq!(recs, l.annexes.len());
}

fn start(seed: u64) -> (LiveLayout, Mirror) {
    let t = tree(3, 6, 12, seed);
    let layout = survey(&t);
    check_all(&layout);
    let live = LiveLayout::from_layout(layout, &t).expect("survey layout is valid");
    (live, Mirror::new(&t))
}

/// A history of `n` batches; `reload` rebuilds the live layout from its
/// layout and the mirror's tree (as a reloaded lock) before every batch.
fn history(seed: u64, n: usize, reload: bool) -> (Vec<BatchReport>, Layout, Stats) {
    let (mut live, mut mirror) = start(seed);
    let mut rng = Rng(seed ^ 0xBA7C4);
    let mut reports = Vec::new();
    let mut rule4 = 0;
    let mut max_held = 0;
    for _ in 0..n {
        if reload {
            live = LiveLayout::from_layout(live.layout(), &mirror.tree()).expect("reload");
        }
        let size = 1 + rng.below(12) as usize;
        let batch = mirror.random_batch(&mut rng, size);
        let before = live.layout();
        let hb = held(&live);
        let r = live.apply(&batch).expect("valid batch");
        mirror.apply(&batch);
        check_batch(
            &before,
            &live.layout(),
            (&hb, &held(&live)),
            &mirror,
            &batch,
            &r,
        );
        rule4 += usize::from(!r.grown.is_empty() || r.city_grew);
        max_held = max_held.max(live.held_count());
        reports.push(r);
    }
    let stats = Stats {
        rule4,
        annexes: live.annexes().0,
        max_held,
    };
    (reports, live.layout(), stats)
}

/// Held files of a live layout.
fn held(l: &LiveLayout) -> BTreeSet<NodeId> {
    l.layout()
        .plots
        .iter()
        .map(|p| p.node)
        .filter(|&n| l.is_held(n))
        .collect()
}

/// What a history exercised.
#[derive(Debug)]
struct Stats {
    /// Batches where a container grew or the city grew.
    rule4: usize,
    /// Annexes made.
    annexes: u64,
    /// Most held files at once.
    max_held: usize,
}

#[test]
fn random_histories_keep_every_invariant() {
    // Rewritten for decision 0030: the history must make annexes and hold
    // footprints instead of relocating containers (it relocates none).
    for seed in [1, 2, 3] {
        let (reports, layout, st) = history(seed, 500, false);
        let city = reports.iter().filter(|r| r.city_grew).count();
        let removed: usize = reports.iter().map(|r| r.removed.len()).sum();
        let added: usize = reports.iter().map(|r| r.added.len()).sum();
        eprintln!(
            "seed {seed}: {} plots, {st:?}, city grew {city} times, containers +{added} -{removed}, \
             {} annexes at the end",
            layout.plots.len(),
            layout.annexes.len()
        );
        // The history must exercise every path.
        assert!(
            st.rule4 > 50 && st.annexes > 10 && st.max_held > 0 && city > 0,
            "seed {seed}"
        );
        assert!(added > 20 && removed > 5, "seed {seed}");
    }
}

#[test]
fn same_history_gives_the_same_layout() {
    let a = history(7, 300, false);
    let b = history(7, 300, false);
    assert_eq!(a.0, b.0);
    assert_eq!(a.1, b.1);
}

#[test]
fn reloading_between_batches_gives_the_same_result() {
    let straight = history(11, 300, false);
    let reloaded = history(11, 300, true);
    assert_eq!(straight.0, reloaded.0);
    assert_eq!(straight.1, reloaded.1);
    // The reloads went through layouts with annexes and held files.
    assert!(!straight.1.annexes.is_empty(), "{:?}", straight.2);
    assert!(straight.2.max_held > 0);
}

#[test]
fn annex_records_alone_rebuild_the_layout() {
    // What the lock file stores (#89): the containers of the tree and one
    // record per annex. `Layout::with_annexes` restores the annexes'
    // container records, and the live layout built from it continues
    // exactly as the one that was never reloaded.
    let (mut live, mut mirror) = start(19);
    let mut rng = Rng(0xA22E);
    let mut checked = 0;
    for i in 0..400 {
        let size = 1 + rng.below(12) as usize;
        let batch = mirror.random_batch(&mut rng, size);
        live.apply(&batch).expect("valid batch");
        mirror.apply(&batch);
        if i % 20 != 19 {
            continue;
        }
        let full = live.layout();
        let stored = Layout::new(full.extent, full.tree_containers(), full.plots.clone())
            .with_annexes(full.annexes.clone());
        assert_eq!(stored, full, "batch {i}");
        let mut reloaded = LiveLayout::from_layout(stored, &mirror.tree()).expect("reload");
        let mut other = mirror.clone();
        let mut r2 = Rng(i);
        for _ in 0..20 {
            let n = 1 + r2.below(8) as usize;
            let b = other.random_batch(&mut r2, n);
            let mut cont = live.clone();
            assert_eq!(cont.apply(&b), reloaded.apply(&b));
            assert_eq!(cont.layout(), reloaded.layout());
            other.apply(&b);
            live = cont;
            // Keep the main mirror in step with the main history.
            mirror = other.clone();
        }
        checked += usize::from(!full.annexes.is_empty());
    }
    assert!(checked > 5, "{checked} reloads with annexes");
}

#[test]
fn bad_annex_records_are_refused() {
    use atlas_layout::BuildError;
    let (mut live, mut mirror) = start(23);
    let mut rng = Rng(0xBAD);
    while live.layout().annexes.is_empty() {
        let batch = mirror.random_batch(&mut rng, 8);
        live.apply(&batch).unwrap();
        mirror.apply(&batch);
    }
    let good = live.layout();
    let tree = mirror.tree();
    let a = good.annexes[0];
    // Of an unknown container (its files then have the wrong parent).
    let mut l = good.clone();
    l.annexes[0].container = NodeId(u64::MAX / 2);
    assert!(LiveLayout::from_layout(l, &tree).is_err());
    // A rectangle that differs from its container record.
    let mut l = good.clone();
    l.annexes[0].w += 1;
    assert_eq!(
        LiveLayout::from_layout(l, &tree).unwrap_err(),
        BuildError::Annex(a.annex)
    );
    // An annex container record with no annex record is not in the tree.
    let mut l = good.clone();
    l.annexes.remove(0);
    assert!(LiveLayout::from_layout(l, &tree).is_err());
    // An annex holding nothing.
    let mut l = good;
    l.plots.retain(|p| p.parent != a.annex);
    l.containers.retain(|c| c.parent != Some(a.annex));
    let mut t = tree;
    let gone: BTreeSet<NodeId> = live
        .layout()
        .plots
        .iter()
        .filter(|p| p.parent == a.annex)
        .map(|p| p.node)
        .collect();
    fn strip(c: &mut ContainerIn, gone: &BTreeSet<NodeId>) {
        c.files.retain(|f| !gone.contains(&f.id));
        for s in &mut c.children {
            strip(s, gone);
        }
    }
    strip(&mut t, &gone);
    if l.containers.iter().all(|c| c.parent != Some(a.annex)) && !gone.is_empty() {
        assert_eq!(
            LiveLayout::from_layout(l, &t).unwrap_err(),
            BuildError::Annex(a.annex)
        );
    }
}

#[test]
fn a_batch_in_any_order_gives_the_same_layout() {
    let (mut live, mut mirror) = start(13);
    let mut rng = Rng(0x0DE5);
    for i in 0..300 {
        let size = 2 + rng.below(20) as usize;
        let batch = mirror.random_batch(&mut rng, size);
        let mut shuffled = batch.clone();
        for k in (1..shuffled.len()).rev() {
            shuffled.swap(k, rng.below(k as u64 + 1) as usize);
        }
        let mut other = live.clone();
        let a = live.apply(&batch).expect("valid batch");
        let b = other.apply(&shuffled).expect("valid batch");
        assert_eq!(a, b, "report, batch {i}");
        assert_eq!(live.layout(), other.layout(), "layout, batch {i}");
        mirror.apply(&batch);
    }
}

/// Independent rule 1 by brute force: the free position for a `size`
/// rectangle in container `parent` of `l` or any of its annexes, closest to
/// `anchor` (by default the previous sibling of `key` in `mirror`, by step
/// 1 key; annexes are never anchors), ties north then west. `skip` is
/// neither obstacle nor anchor. Returns the rectangle and the position.
fn oracle(
    l: &Layout,
    mirror: &Mirror,
    parent: NodeId,
    key: &Key,
    size: (u32, u32),
    skip: Option<NodeId>,
) -> Option<(NodeId, (u32, u32))> {
    let r = inner(l, parent);
    let prev = mirror
        .kids(parent)
        .into_iter()
        .rfind(|k| Some(k.4) != skip && k < key);
    let anchor = match prev {
        Some(k) => {
            let pr = match l.plot(k.4) {
                Some(p) => plot_rect(p),
                None => l.container(k.4).unwrap().rect,
            };
            centre(pr)
        }
        None => (2 * i64::from(r.col), 2 * i64::from(r.row)),
    };
    oracle_at(l, parent, anchor, size, skip)
}

fn centre(r: Rect) -> (i64, i64) {
    (
        2 * i64::from(r.col) + i64::from(r.w),
        2 * i64::from(r.row) + i64::from(r.h),
    )
}

/// Rule 1 by brute force from a doubled `anchor` over `parent` and its
/// annexes.
fn oracle_at(
    l: &Layout,
    parent: NodeId,
    anchor: (i64, i64),
    size: (u32, u32),
    skip: Option<NodeId>,
) -> Option<(NodeId, (u32, u32))> {
    let group = std::iter::once(parent).chain(
        l.annexes
            .iter()
            .filter(|a| a.container == parent)
            .map(|a| a.annex),
    );
    let mut best: Option<(i64, u32, u32, NodeId)> = None;
    for g in group {
        let r = inner(l, g);
        if size.0 > r.w || size.1 > r.h {
            continue;
        }
        let kids: Vec<Rect> = child_rects(l, g)
            .into_iter()
            .filter(|(n, _)| Some(*n) != skip)
            .map(|(_, r)| r)
            .collect();
        for row in r.row..=r.row + r.h - size.1 {
            for col in r.col..=r.col + r.w - size.0 {
                let cand = Rect {
                    col,
                    row,
                    w: size.0,
                    h: size.1,
                };
                if kids.iter().any(|k| k.overlaps(cand)) {
                    continue;
                }
                let dx = 2 * i64::from(col) + i64::from(size.0) - anchor.0;
                let dy = 2 * i64::from(row) + i64::from(size.1) - anchor.1;
                let c = (dx * dx + dy * dy, row, col, g);
                if best.is_none_or(|b| c < b) {
                    best = Some(c);
                }
            }
        }
    }
    best.map(|(_, row, col, g)| (g, (col, row)))
}

#[test]
fn single_changes_follow_rule_1_after_growth() {
    // Rewritten for decision 0030. One change per batch: a file placed by
    // rule 1 sits where rule 1 puts it over its container and the
    // container's annexes, and a new annex sits where rule 1 puts it in its
    // container's parent (and the parent's annexes), anchored on its
    // container's centre. (It replaces the check of containers moved by
    // rule 4, which no longer happens.)
    let (mut live, mut mirror) = start(17);
    let mut rng = Rng(0x51_6E);
    let (mut files_checked, mut annexes_checked) = (0, 0);
    for _ in 0..3_000 {
        let batch = mirror.random_batch(&mut rng, 1);
        let before = live.layout();
        let hb = held(&live);
        let r = live.apply(&batch).expect("valid batch");
        mirror.apply(&batch);
        let after = live.layout();
        check_batch(&before, &after, (&hb, &held(&live)), &mirror, &batch, &r);
        let placed = match &batch[..] {
            [Change::Add(f, _)] => Some(f.id),
            [Change::Measure(id, _)] => {
                // Rule 1 ran unless the file grew or shrank in place or was
                // held, which leaves its corner as it was.
                let (o, n) = (before.plot(*id).unwrap(), after.plot(*id).unwrap());
                ((o.col, o.row) != (n.col, n.row)).then_some(*id)
            }
            [Change::Rename { id, new_parent, .. }]
                if before.owner(before.plot(*id).unwrap().parent) != *new_parent =>
            {
                Some(*id)
            }
            _ => None,
        };
        if let Some(id) = placed {
            let p = after.plot(id).unwrap();
            let key = file_key(&mirror.files[&id].0);
            let side = p.bucket.side();
            let owner = after.owner(p.parent);
            let want = oracle(&after, &mirror, owner, &key, (side, side), Some(id));
            assert_eq!(
                Some((p.parent, (p.col, p.row))),
                want,
                "rule 1 for {id:?}: {batch:?}"
            );
            files_checked += 1;
        }
        for a in &after.annexes {
            // Another change of the batch may have grown it since, and a
            // container or annex emptied at the end of the batch frees
            // cells after the annex was placed.
            let swept = !r.removed.is_empty()
                || before
                    .annexes
                    .iter()
                    .any(|b| after.annex(b.annex).is_none());
            if before.annex(a.annex).is_some() || batch.len() > 1 || swept {
                continue;
            }
            let owner = after.container(a.container).unwrap();
            let parent = after.owner(owner.parent.unwrap());
            let want = oracle_at(
                &after,
                parent,
                centre(owner.rect),
                (a.w, a.h),
                Some(a.annex),
            );
            let host = after.container(a.annex).unwrap().parent.unwrap();
            assert_eq!(
                Some((host, (a.col, a.row))),
                want,
                "rule 4 annex {a:?}: {batch:?}"
            );
            annexes_checked += 1;
        }
    }
    eprintln!("checked {files_checked} file placements, {annexes_checked} annexes");
    assert!(files_checked > 500 && annexes_checked > 20);
}
