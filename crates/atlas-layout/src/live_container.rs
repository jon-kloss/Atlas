//! The rules for change of SDD 4.3 for containers (story #91): new and
//! emptied containers, whole batches applied in a fixed order, and rule 4 as
//! it was before decision 0030 ([`crate::Growth::Sdd`], kept for the
//! research examples; the rule in force is the annex rule of
//! `crate::growth`).
//!
//! - Rule 4 before decision 0030: a container with no room grows south by the fewest whole rows
//!   that make room, in place when the strip below it (and the strip east of
//!   it, when it must also widen) is free in its parent. Otherwise it moves
//!   within its parent by rule 1 at its new size, which may make the parent
//!   grow or move in turn, up to the city. The city always grows: east, by
//!   the fewest whole columns.
//! - A moved container takes everything in it along by the same offset;
//!   every plot that shifts is reported.
//! - A new container ([`Change::AddContainer`]) is sized by the first survey
//!   of its contents and placed by rule 1 among its siblings.
//! - A container left with no files and no sub-containers at the end of a
//!   batch is removed, and so is its parent if that leaves it empty, up to
//!   (not including) the city.
//! - [`LiveLayout::apply`] applies a batch in a fixed order, so the same
//!   batch in any order gives the same layout: (1) removals, (2) renames and
//!   moves, (3) measure changes, shrinking before growing, (4) additions of
//!   files and containers in step 1 order (first commit, path); within a
//!   class by node id. Held files (rule 3) whose rectangle lost a plot or
//!   gained cells grow in place after (3), after (4) and after emptied
//!   containers and annexes are removed at the end; rectangles in node id
//!   order, and the files of one rectangle in node id order.
//!
//! Assumptions where the SDD is open (decision 0028, story #91):
//! - The city grows east (QUESTIONS item 6); it grows south only when a
//!   child is taller than the city.
//! - A child wider than its container makes the container widen east as
//!   well as grow south; in place only when both strips are free.
//! - While a container looks for its new place, its old rectangle still
//!   counts as taken.
//! - An emptied container disappears at the end of the batch that empties
//!   it. Containers never shrink; only a re-survey (#92) reclaims space.
//! - A new container is sized with the default survey rules (slack 1.12).
//! - The parent of every change must exist before the batch.
//!
//! A batch is checked in full before anything changes: an invalid batch
//! returns an error and leaves the layout as it was. A valid batch cannot
//! fail, because the city can always grow.

use std::collections::{BTreeMap, BTreeSet};

use atlas_core::NodeId;

use crate::grid::{Bucket, Rect};
use crate::growth::Growth;
use crate::live::{
    Change, ChangeError, Cont, ContainerOcc, FileMeta, Key, Kid, LiveLayout, Moved, Place,
    inner_of, owned, plot_rect,
};
use crate::model::{ContainerIn, FileIn, Measure};
use crate::survey::{container_key, file_key, place_subtree};

/// What a batch did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatchReport {
    /// One entry per file whose place or bucket differs between the start
    /// and the end of the batch (new, removed, moved, resized, or carried
    /// along by a moved container), by node id.
    pub moved: Vec<Moved>,
    /// Containers that grew (in place or while moving), by node id; not the
    /// city (see `city_grew`), not containers added in this batch. An annex
    /// that grew in place is listed by its own id, as it appears in
    /// [`crate::Layout::containers`].
    pub grown: Vec<NodeId>,
    /// Containers that moved within their parent by rule 4, by node id.
    /// Their sub-containers moved with them and are not listed.
    pub relocated: Vec<NodeId>,
    /// Containers added by the batch.
    pub added: Vec<NodeId>,
    /// Containers removed because the batch emptied them.
    pub removed: Vec<NodeId>,
    /// The city's extent grew.
    pub city_grew: bool,
}

/// What happened while a change was applied.
#[derive(Debug, Default)]
pub(crate) struct Rep {
    /// Every file touched, with its place when touched, in the order of
    /// touching (an id may repeat; the first entry is its place at the
    /// start).
    start: Vec<(NodeId, Option<Place>)>,
    pub(crate) grown: BTreeSet<NodeId>,
    pub(crate) relocated: BTreeSet<NodeId>,
    added: BTreeSet<NodeId>,
    removed: BTreeSet<NodeId>,
    pub(crate) city_grew: bool,
    /// Rectangles that lost a plot or gained cells: a held file there may
    /// now grow in place.
    pub(crate) freed: BTreeSet<NodeId>,
}

impl Rep {
    pub(crate) fn touch(&mut self, id: NodeId, now: Option<Place>) {
        self.start.push((id, now));
    }

    /// Every file touched with its place at the start, by node id.
    pub(crate) fn starts(&mut self) -> &[(NodeId, Option<Place>)] {
        // Stable: the first entry of each id stays first.
        self.start.sort_by_key(|e| e.0);
        self.start.dedup_by_key(|e| e.0);
        &self.start
    }
}

/// How a free position is searched: on the occupancy bitmap (files, small
/// squares) or on the list of sibling rectangles (containers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Search {
    Bitmap,
    Rects,
}

/// A batch sorted into the fixed order.
struct Plan<'a> {
    removes: Vec<NodeId>,
    /// Renames and moves into new containers, by file id.
    moves: Vec<(NodeId, Option<Rename<'a>>)>,
    measures: Vec<(NodeId, Measure)>,
    adds: Vec<Addition<'a>>,
}

/// A rename's new path and parent.
type Rename<'a> = (&'a [u8], NodeId);

enum Addition<'a> {
    File(&'a FileIn, NodeId),
    Container(&'a ContainerIn, NodeId),
}

impl Addition<'_> {
    fn order(&self) -> (i64, &[u8], NodeId) {
        match self {
            Addition::File(f, _) => (f.first_commit, &f.path, f.id),
            Addition::Container(c, _) => (c.first_commit, &c.path, c.id),
        }
    }
}

const ADD: u8 = 1;
const REMOVE: u8 = 2;
const MEASURE: u8 = 4;
const RENAME: u8 = 8;
const IN_CONTAINER: u8 = 16;

impl LiveLayout {
    /// Applies a batch of changes (one watcher batch or one commit) by every
    /// rule for change, in the fixed order of the module documentation, and
    /// reports what changed. An invalid batch is refused whole and changes
    /// nothing; the error returned is the one about the smallest node id, so
    /// it does not depend on the order of the batch either.
    pub fn apply(&mut self, batch: &[Change]) -> Result<BatchReport, ChangeError> {
        let plan = self.plan(batch)?;
        let mut rep = Rep::default();
        let mut emptied = BTreeSet::new();
        // A file moving into a new container: its bucket before the move.
        let mut detached: BTreeMap<NodeId, Bucket> = BTreeMap::new();
        let valid = "the batch was checked";

        for &id in &plan.removes {
            let p = self.remove(id, &mut rep).expect(valid);
            emptied.insert(p.parent);
        }
        for &(id, rename) in &plan.moves {
            let from = self.plots[&id].parent;
            match rename {
                Some((path, parent)) => {
                    self.rename(id, path.to_vec(), parent, true, &mut rep)
                        .expect(valid);
                    if parent != from {
                        emptied.insert(from);
                    }
                }
                None => {
                    let p = self.remove(id, &mut rep).expect(valid);
                    detached.insert(id, p.bucket);
                    emptied.insert(from);
                }
            }
        }
        let (shrink, grow): (Vec<_>, Vec<_>) = plan.measures.iter().partition(|(id, m)| {
            let b = self.plots[id].bucket;
            Bucket::next(Some(b), *m) < b
        });
        for (id, m) in shrink.into_iter().chain(grow) {
            let from = self.plots[&id].parent;
            self.measure(id, m, true, &mut rep).expect(valid);
            // Only an annex rule moves a file to another rectangle here.
            if self.plots[&id].parent != from {
                emptied.insert(from);
            }
        }
        self.retry_held(&mut rep);
        for a in plan.adds {
            match a {
                Addition::File(f, parent) => {
                    self.add(f.clone(), parent, true, &mut rep).expect(valid);
                }
                Addition::Container(c, parent) => {
                    self.add_container(c, parent, &detached, &mut rep)
                }
            }
        }
        self.retry_held(&mut rep);
        self.sweep(emptied, &mut rep);
        // A removed container or annex frees cells in its parent.
        self.retry_held(&mut rep);

        let moved = self.moved(&mut rep);
        let keep = |s: &BTreeSet<NodeId>| -> Vec<NodeId> {
            s.iter()
                .copied()
                .filter(|id| !rep.added.contains(id) && !rep.removed.contains(id))
                .collect()
        };
        Ok(BatchReport {
            moved,
            grown: keep(&rep.grown),
            relocated: keep(&rep.relocated),
            added: rep.added.iter().copied().collect(),
            removed: rep.removed.iter().copied().collect(),
            city_grew: rep.city_grew,
        })
    }

    /// Checks a batch against the layout and sorts it into the fixed order.
    fn plan<'a>(&self, batch: &'a [Change]) -> Result<Plan<'a>, ChangeError> {
        let mut errors: Vec<ChangeError> = Vec::new();
        let mut uses: BTreeMap<NodeId, u8> = BTreeMap::new();
        let mut new_containers: BTreeSet<NodeId> = BTreeSet::new();
        let mut plan = Plan {
            removes: Vec::new(),
            moves: Vec::new(),
            measures: Vec::new(),
            adds: Vec::new(),
        };
        let mut mark = |id: NodeId, what: u8, errors: &mut Vec<ChangeError>| {
            let u = uses.entry(id).or_insert(0);
            if *u & what != 0 {
                errors.push(ChangeError::Conflict(id));
            }
            *u |= what;
        };
        let placed = |id: NodeId| self.plots.contains_key(&id);
        // Ids taken by a container or an annex; a parent must be a container
        // of the tree.
        let taken = |id: NodeId| self.conts.contains_key(&id);
        let known = |id: NodeId| taken(id) && !self.annex_of.contains_key(&id);
        for change in batch {
            match change {
                Change::Add(f, parent) => {
                    mark(f.id, ADD, &mut errors);
                    if !known(*parent) {
                        errors.push(ChangeError::UnknownContainer(*parent));
                    }
                    if placed(f.id) || taken(f.id) {
                        errors.push(ChangeError::DuplicateFile(f.id));
                    }
                    plan.adds.push(Addition::File(f, *parent));
                }
                Change::Remove(id) => {
                    mark(*id, REMOVE, &mut errors);
                    if !placed(*id) {
                        errors.push(ChangeError::UnknownFile(*id));
                    }
                    plan.removes.push(*id);
                }
                Change::Measure(id, m) => {
                    mark(*id, MEASURE, &mut errors);
                    if !placed(*id) {
                        errors.push(ChangeError::UnknownFile(*id));
                    }
                    plan.measures.push((*id, *m));
                }
                Change::Rename {
                    id,
                    new_path,
                    new_parent,
                } => {
                    mark(*id, RENAME, &mut errors);
                    if !placed(*id) {
                        errors.push(ChangeError::UnknownFile(*id));
                    }
                    if !known(*new_parent) {
                        errors.push(ChangeError::UnknownContainer(*new_parent));
                    }
                    plan.moves.push((*id, Some((new_path, *new_parent))));
                }
                Change::AddContainer(c, parent) => {
                    if !known(*parent) {
                        errors.push(ChangeError::UnknownContainer(*parent));
                    }
                    let mut stack = vec![c];
                    while let Some(s) = stack.pop() {
                        if taken(s.id) || placed(s.id) || !new_containers.insert(s.id) {
                            errors.push(ChangeError::DuplicateContainer(s.id));
                        }
                        if !holds_a_file(s) {
                            errors.push(ChangeError::EmptyContainer(s.id));
                        }
                        for f in &s.files {
                            mark(f.id, IN_CONTAINER, &mut errors);
                            if taken(f.id) {
                                errors.push(ChangeError::DuplicateFile(f.id));
                            }
                            if placed(f.id) {
                                plan.moves.push((f.id, None));
                            }
                        }
                        stack.extend(&s.children);
                    }
                    plan.adds.push(Addition::Container(c, *parent));
                }
            }
        }
        for (&id, &u) in &uses {
            if u.count_ones() > 1 && u != MEASURE | RENAME {
                errors.push(ChangeError::Conflict(id));
            }
            if new_containers.contains(&id) {
                errors.push(ChangeError::DuplicateContainer(id));
            }
        }
        if let Some(e) = errors.iter().min_by_key(|e| (e.node(), error_rank(e))) {
            return Err(*e);
        }
        plan.removes.sort_unstable();
        plan.moves.sort_unstable_by_key(|m| m.0);
        plan.measures.sort_unstable_by_key(|m| m.0);
        plan.adds.sort_unstable_by(|a, b| a.order().cmp(&b.order()));
        Ok(plan)
    }

    /// Places a new container and everything in it.
    fn add_container(
        &mut self,
        c: &ContainerIn,
        parent: NodeId,
        detached: &BTreeMap<NodeId, Bucket>,
        rep: &mut Rep,
    ) {
        let bucket = |f: &FileIn| Bucket::next(detached.get(&f.id).copied(), f.measure);
        let (size, mut recs, plots) = place_subtree(c, parent, &self.new_rules, &bucket);
        let key = owned(container_key(c));
        let (parent, (col, row)) = self
            .find_pos(parent, size, &key, None, Search::Rects, true, rep)
            .expect("rule 4 always makes room");
        // An annex rule may place the container in an annex of `parent`.
        for r in recs.iter_mut().filter(|r| r.node == c.id) {
            r.parent = Some(parent);
        }

        // Keys and children of every new container, from the tree.
        let mut lists: BTreeMap<NodeId, (Key, Vec<Kid>)> = BTreeMap::new();
        let mut files: BTreeMap<NodeId, &FileIn> = BTreeMap::new();
        let mut stack = vec![c];
        while let Some(s) = stack.pop() {
            let mut kids: Vec<Kid> = s
                .children
                .iter()
                .map(|sub| Kid {
                    key: owned(container_key(sub)),
                    file: false,
                })
                .chain(s.files.iter().map(|f| Kid {
                    key: owned(file_key(f.first_commit, &f.path, f.id)),
                    file: true,
                }))
                .collect();
            kids.sort_unstable_by(|a, b| a.key.cmp(&b.key));
            lists.insert(s.id, (owned(container_key(s)), kids));
            files.extend(s.files.iter().map(|f| (f.id, f)));
            stack.extend(&s.children);
        }

        for mut r in recs {
            r.rect.col += col;
            r.rect.row += row;
            let (key, kids) = lists.remove(&r.node).expect("record of the subtree");
            let cont = Cont {
                rec: r,
                key,
                occ: ContainerOcc::new(inner_of(&r)),
                kids,
            };
            self.conts.insert(r.node, cont);
            if r.node != c.id {
                let p = r.parent.expect("a sub-container has a parent");
                self.occ_mut(p).set(r.rect, true);
            }
            rep.added.insert(r.node);
        }
        let rect = self.conts[&c.id].rec.rect;
        self.occ_mut(parent).set(rect, true);
        self.insert_kid(parent, key, false);
        for mut p in plots {
            p.col += col;
            p.row += row;
            rep.touch(p.node, None);
            self.occ_mut(p.parent)
                .set(plot_rect(p.col, p.row, p.bucket), true);
            let f = files[&p.node];
            self.meta.insert(
                p.node,
                FileMeta {
                    first_commit: f.first_commit,
                    path: f.path.clone(),
                    measure: f.measure,
                },
            );
            self.plots.insert(p.node, p);
        }
    }

    /// Removes every candidate container that holds nothing, then its parent
    /// if that empties it, never the city.
    fn sweep(&mut self, mut candidates: BTreeSet<NodeId>, rep: &mut Rep) {
        while let Some(id) = candidates.pop_first() {
            if id == self.root
                || self.conts.get(&id).is_none_or(|c| !c.kids.is_empty())
                || self.annexes.contains_key(&id)
            {
                continue;
            }
            let c = self.conts.remove(&id).expect("checked above");
            let parent = c.rec.parent.expect("not the city");
            self.occ_mut(parent).set(c.rec.rect, false);
            rep.freed.insert(parent);
            self.remove_kid(parent, &c.key);
            if let Some(owner) = self.annex_of.remove(&id) {
                // An annex is not a container of the tree: it is not reported.
                let list = self.annexes.get_mut(&owner).expect("annex is listed");
                list.retain(|&a| a != id);
                if list.is_empty() {
                    self.annexes.remove(&owner);
                }
                candidates.insert(owner);
            } else {
                rep.removed.insert(id);
            }
            candidates.insert(parent);
        }
    }

    /// Rule 1 in container `cid` for a child of `size` with step 1 key
    /// `key`; `skip` is a child that is neither anchor nor obstacle (a file
    /// being resized). With `grow`, rule 4 makes room when there is none.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn find_pos(
        &mut self,
        cid: NodeId,
        size: (u32, u32),
        key: &Key,
        skip: Option<NodeId>,
        search: Search,
        grow: bool,
        rep: &mut Rep,
    ) -> Result<(NodeId, (u32, u32)), ChangeError> {
        if self.growth != Growth::Sdd {
            return self.find_pos_candidate(cid, size, key, skip, search, grow, rep);
        }
        // Rule 4 makes enough room in one go; the second search finds it.
        for _ in 0..2 {
            if let Some(pos) = self.search(cid, size, key, skip, search) {
                return Ok((cid, pos));
            }
            if !grow {
                return Err(ChangeError::NoRoom { container: cid });
            }
            self.make_room(cid, size, skip, rep);
        }
        Ok((
            cid,
            self.search(cid, size, key, skip, search)
                .expect("rule 4 made room"),
        ))
    }

    pub(crate) fn search(
        &self,
        cid: NodeId,
        size: (u32, u32),
        key: &Key,
        skip: Option<NodeId>,
        search: Search,
    ) -> Option<(u32, u32)> {
        self.search_from(cid, size, self.anchor(cid, key, skip), skip, search)
    }

    /// Rule 1 in rectangle `cid` from a doubled `anchor`.
    pub(crate) fn search_from(
        &self,
        cid: NodeId,
        size: (u32, u32),
        anchor: (i64, i64),
        skip: Option<NodeId>,
        search: Search,
    ) -> Option<(u32, u32)> {
        let c = &self.conts[&cid];
        match search {
            Search::Bitmap => {
                debug_assert_eq!(size.0, size.1);
                c.occ.nearest(size.0, anchor)
            }
            Search::Rects => {
                // The bitmap's row counts can rule rows out only when every
                // child is an obstacle.
                let rows = skip.is_none().then_some(&c.occ.free[..]);
                nearest_rect(
                    c.occ.inner,
                    &self.child_rects(cid, skip),
                    size,
                    anchor,
                    rows,
                )
            }
        }
    }

    /// Rectangles of the children of `cid`, without `skip`.
    pub(crate) fn child_rects(&self, cid: NodeId, skip: Option<NodeId>) -> Vec<Rect> {
        self.conts[&cid]
            .kids
            .iter()
            .filter(|k| Some(k.key.4) != skip)
            .map(|k| self.kid_rect(k))
            .collect()
    }

    /// Rule 4: makes room in `start` for a child of `need` (width, height).
    /// Walks up while a container can neither grow in place nor move within
    /// its parent, then moves the containers on the way back down.
    fn make_room(&mut self, start: NodeId, need: (u32, u32), skip: Option<NodeId>, rep: &mut Rep) {
        let mut chain: Vec<(NodeId, (u32, u32))> = Vec::new();
        // The place found for the top of the chain, if it had room.
        let mut top = None;
        let (mut c, mut need, mut skip) = (start, need, skip);
        loop {
            if c == self.root {
                self.grow_city(need, skip, rep);
                break;
            }
            let size = self.grown_size(c, need, skip);
            if self.grow_in_place(c, size, rep) {
                break;
            }
            chain.push((c, size));
            let parent = self.conts[&c].rec.parent.expect("not the city");
            top = self.search_move(c, parent, size);
            if top.is_some() {
                break;
            }
            (c, need, skip) = (parent, size, None);
        }
        while let Some((c, size)) = chain.pop() {
            let parent = self.conts[&c].rec.parent.expect("not the city");
            let pos = top
                .take()
                .or_else(|| self.search_move(c, parent, size))
                .expect("room was made");
            self.relocate(c, pos, size, rep);
        }
    }

    /// Rule 1 for container `c` at `size` in `parent`; its old rectangle
    /// still counts as taken.
    pub(crate) fn search_move(
        &self,
        c: NodeId,
        parent: NodeId,
        size: (u32, u32),
    ) -> Option<(u32, u32)> {
        let anchor = self.anchor(parent, &self.conts[&c].key, Some(c));
        let occ = &self.conts[&parent].occ;
        nearest_rect(
            occ.inner,
            &self.child_rects(parent, None),
            size,
            anchor,
            Some(&occ.free),
        )
    }

    /// The smallest outer size of non-root container `c` whose inner
    /// rectangle has room for `need`: as wide as `need` at least, and the
    /// fewest rows added south.
    pub(crate) fn grown_size(
        &self,
        c: NodeId,
        need: (u32, u32),
        skip: Option<NodeId>,
    ) -> (u32, u32) {
        let cont = &self.conts[&c];
        let occ = &cont.occ;
        let Rect { w, h, .. } = occ.inner;
        let w2 = w.max(need.0);
        if w2 > w {
            let wide = Rect { w: w2, ..occ.inner };
            if nearest_rect(wide, &self.child_rects(c, skip), need, (0, 0), None).is_some() {
                return (w2 + 2, h + 2);
            }
        }
        // Free cells at the bottom of each column, up to `need.1`; new
        // columns are free.
        let runs: Vec<u32> = (0..w2)
            .map(|x| {
                if x >= w {
                    return need.1;
                }
                (0..need.1.min(h))
                    .take_while(|&k| occ.is_free(x, h - 1 - k))
                    .count() as u32
            })
            .collect();
        let best = best_window(&runs, need.0 as usize);
        (w2 + 2, h + (need.1 - best) + 2)
    }

    /// Grows `c` to `size` keeping its north-west corner, when the new
    /// cells are inside its parent and free there.
    pub(crate) fn grow_in_place(&mut self, c: NodeId, size: (u32, u32), rep: &mut Rep) -> bool {
        let r = self.conts[&c].rec.rect;
        let parent = self.conts[&c].rec.parent.expect("not the city");
        let n = Rect {
            w: size.0,
            h: size.1,
            ..r
        };
        let east = Rect {
            col: r.col + r.w,
            row: r.row,
            w: n.w - r.w,
            h: n.h,
        };
        let south = Rect {
            col: r.col,
            row: r.row + r.h,
            w: r.w,
            h: n.h - r.h,
        };
        let strips = [east, south];
        let pocc = &self.conts[&parent].occ;
        if !pocc.inner.contains(n) || !strips.iter().all(|s| s.area() == 0 || pocc.fits(*s)) {
            return false;
        }
        let pocc = self.occ_mut(parent);
        for s in strips.iter().filter(|s| s.area() > 0) {
            pocc.set(*s, true);
        }
        let cont = self.conts.get_mut(&c).expect("container exists");
        cont.rec.rect = n;
        cont.occ.reshape(n.inner());
        rep.grown.insert(c);
        rep.freed.insert(c);
        true
    }

    /// The city grows: south to `need.1` if it is shorter, then east by the
    /// fewest columns that make room for `need`.
    pub(crate) fn grow_city(&mut self, need: (u32, u32), skip: Option<NodeId>, rep: &mut Rep) {
        let root = self.root;
        let inner = self.conts[&root].occ.inner;
        let h2 = inner.h.max(need.1);
        let tall = Rect { h: h2, ..inner };
        let k = if h2 > inner.h
            && nearest_rect(tall, &self.child_rects(root, skip), need, (0, 0), None).is_some()
        {
            0
        } else {
            // Free cells at the east end of each row, up to `need.0`; new
            // rows are free.
            let occ = &self.conts[&root].occ;
            let runs: Vec<u32> = (0..h2)
                .map(|y| {
                    if y >= inner.h {
                        return need.0;
                    }
                    (0..need.0.min(inner.w))
                        .take_while(|&k| occ.is_free(inner.w - 1 - k, y))
                        .count() as u32
                })
                .collect();
            need.0 - best_window(&runs, need.1 as usize)
        };
        let n = Rect {
            w: inner.w + k,
            h: h2,
            ..inner
        };
        let cont = self.conts.get_mut(&root).expect("the city exists");
        cont.rec.rect = n;
        cont.occ.reshape(n);
        self.extent = (
            self.extent.0.max(n.col + n.w),
            self.extent.1.max(n.row + n.h),
        );
        rep.city_grew = true;
        rep.freed.insert(root);
    }

    /// Rule 3 hold: every held file in a rectangle that lost a plot or
    /// gained cells since the last call grows in place to its bucket when
    /// the cells east and south are now free. Rectangles in id order, files
    /// in id order.
    pub(crate) fn retry_held(&mut self, rep: &mut Rep) {
        let freed = std::mem::take(&mut rep.freed);
        for cid in freed {
            let Some(ids) = self.held.get(&cid) else {
                continue;
            };
            for id in ids.clone() {
                let p = self.plots[&id];
                let nb = Bucket::next(Some(p.bucket), self.meta[&id].measure);
                let old = plot_rect(p.col, p.row, p.bucket);
                let new = plot_rect(p.col, p.row, nb);
                let occ = self.occ_mut(cid);
                occ.set(old, false);
                let fits = occ.fits(new);
                occ.set(if fits { new } else { old }, true);
                if fits {
                    rep.touch(id, Some((p.col, p.row, p.bucket)));
                    self.plots.get_mut(&id).expect("plot exists").bucket = nb;
                    self.unhold(cid, id);
                }
            }
        }
    }

    /// Moves container `c` to `pos` at `size` within its parent, carrying
    /// everything in it.
    pub(crate) fn relocate(&mut self, c: NodeId, pos: (u32, u32), size: (u32, u32), rep: &mut Rep) {
        let old = self.conts[&c].rec.rect;
        let parent = self.conts[&c].rec.parent.expect("not the city");
        let new = Rect {
            col: pos.0,
            row: pos.1,
            w: size.0,
            h: size.1,
        };
        let pocc = self.occ_mut(parent);
        pocc.set(old, false);
        pocc.set(new, true);
        let dx = i64::from(new.col) - i64::from(old.col);
        let dy = i64::from(new.row) - i64::from(old.row);
        let shift = |v: u32, d: i64| u32::try_from(i64::from(v) + d).expect("inside the city");
        let mut stack = vec![c];
        while let Some(id) = stack.pop() {
            let cont = self.conts.get_mut(&id).expect("container exists");
            cont.rec.rect.col = shift(cont.rec.rect.col, dx);
            cont.rec.rect.row = shift(cont.rec.rect.row, dy);
            cont.occ.inner.col = shift(cont.occ.inner.col, dx);
            cont.occ.inner.row = shift(cont.occ.inner.row, dy);
            let kids: Vec<(NodeId, bool)> = cont.kids.iter().map(|k| (k.key.4, k.file)).collect();
            for (kid, file) in kids {
                if file {
                    let p = self.plots.get_mut(&kid).expect("plot exists");
                    rep.touch(kid, Some((p.col, p.row, p.bucket)));
                    p.col = shift(p.col, dx);
                    p.row = shift(p.row, dy);
                } else {
                    stack.push(kid);
                }
            }
        }
        let cont = self.conts.get_mut(&c).expect("container exists");
        debug_assert_eq!((cont.rec.rect.col, cont.rec.rect.row), pos);
        cont.rec.rect = new;
        cont.occ.reshape(new.inner());
        rep.relocated.insert(c);
        if (new.w, new.h) != (old.w, old.h) {
            rep.grown.insert(c);
        }
    }
}

/// Does the container hold a file somewhere below it?
fn holds_a_file(c: &ContainerIn) -> bool {
    !c.files.is_empty() || c.children.iter().any(holds_a_file)
}

/// Order of error kinds about the same id, so the error reported does not
/// depend on the order of the batch.
fn error_rank(e: &ChangeError) -> u8 {
    match e {
        ChangeError::NoRoom { .. } => 0,
        ChangeError::UnknownContainer(_) => 1,
        ChangeError::UnknownFile(_) => 2,
        ChangeError::DuplicateFile(_) => 3,
        ChangeError::DuplicateContainer(_) => 4,
        ChangeError::EmptyContainer(_) => 5,
        ChangeError::Conflict(_) => 6,
    }
}

/// The largest minimum of `runs` over any `n` consecutive entries (0 if
/// there are fewer than `n`).
fn best_window(runs: &[u32], n: usize) -> u32 {
    if n == 0 || runs.len() < n {
        return 0;
    }
    // Sliding-window minimum with a monotone queue of indices.
    let mut q: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
    let mut best = 0;
    for (i, &v) in runs.iter().enumerate() {
        while q.back().is_some_and(|&j| runs[j] >= v) {
            q.pop_back();
        }
        q.push_back(i);
        if q.front().is_some_and(|&j| j + n <= i) {
            q.pop_front();
        }
        if i + 1 >= n {
            best = best.max(runs[*q.front().expect("not empty")]);
        }
    }
    best
}

/// Rule 1 on a list of obstacles: the position in `inner` for a `size`
/// rectangle, free of every obstacle, whose doubled centre is closest to the
/// doubled `anchor`; ties to the smallest row, then the smallest column.
///
/// The best row is always the ideal row (rounded either way) or a row where
/// the rectangle touches an obstacle or the edge to its north or south:
/// from any other row one step towards the anchor is free and strictly
/// closer. For each such row the best column is found exactly from the
/// blocked intervals. With `n` obstacles this is O(n² log n), for the few
/// dozen to few hundred containers of one parent.
///
/// `row_free`, when given, is the number of free cells in each row of
/// `inner` with every obstacle in place: a row where some row of the
/// rectangle has fewer than its width free is skipped without a scan.
pub(crate) fn nearest_rect(
    inner: Rect,
    obstacles: &[Rect],
    size: (u32, u32),
    anchor: (i64, i64),
    row_free: Option<&[u32]>,
) -> Option<(u32, u32)> {
    let (w, h) = (i64::from(size.0), i64::from(size.1));
    if size.0 > inner.w || size.1 > inner.h {
        return None;
    }
    // Prefix counts of rows too full for the width.
    let short: Option<Vec<u32>> = row_free.map(|f| {
        debug_assert_eq!(f.len(), inner.h as usize);
        std::iter::once(0)
            .chain(f.iter().scan(0, |n, &v| {
                *n += u32::from(v < size.0);
                Some(*n)
            }))
            .collect()
    });
    let (x0, y0) = (i64::from(inner.col), i64::from(inner.row));
    let (x1, y1) = (x0 + i64::from(inner.w) - w, y0 + i64::from(inner.h) - h);
    let ideal = |a: i64, s: i64| (a - s).div_euclid(2);
    let iy = ideal(anchor.1, h);
    let mut rows: Vec<i64> = vec![y0, y1, iy, iy + 1];
    for o in obstacles {
        rows.push(i64::from(o.row) + i64::from(o.h));
        rows.push(i64::from(o.row) - h);
    }
    rows.retain(|&y| y >= y0 && y <= y1);
    rows.sort_unstable();
    rows.dedup();

    // Nearest rows first: once a row is further than the best position,
    // so is every row after it.
    rows.sort_unstable_by_key(|&y| ((2 * y + h - anchor.1).abs(), y));
    // In column order the blocked intervals of a row come out sorted.
    let mut obs: Vec<Rect> = obstacles.to_vec();
    obs.sort_unstable_by_key(|o| o.col);

    let ix = ideal(anchor.0, w);
    let mut best: Option<(i128, i64, i64)> = None;
    let mut blocked: Vec<(i64, i64)> = Vec::new();
    for y in rows {
        let dy = i128::from(2 * y + h - anchor.1);
        if best.is_some_and(|b| dy * dy > b.0) {
            break;
        }
        if let Some(s) = &short {
            let top = (y - y0) as usize;
            if s[top + h as usize] != s[top] {
                continue;
            }
        }
        blocked.clear();
        for o in &obs {
            let (oc, or) = (i64::from(o.col), i64::from(o.row));
            if or < y + h && y < or + i64::from(o.h) {
                blocked.push((oc - w + 1, oc + i64::from(o.w) - 1));
            }
        }
        // Walk the free gaps between blocked intervals.
        let mut from = x0;
        let consider = |a: i64, b: i64, best: &mut Option<(i128, i64, i64)>| {
            if a > b {
                return;
            }
            let x = ix.clamp(a, b);
            let dx = i128::from(2 * x + w - anchor.0);
            let c = (dx * dx + dy * dy, y, x);
            if best.is_none_or(|b| c < b) {
                *best = Some(c);
            }
        };
        for &(a, b) in &blocked {
            if a > from {
                consider(from, (a - 1).min(x1), &mut best);
            }
            from = from.max(b + 1);
            if from > x1 {
                break;
            }
        }
        consider(from, x1, &mut best);
    }
    best.map(|(_, y, x)| (x as u32, y as u32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ContainerKind, ContainerRec, Layout, PlotRec, Role};

    fn rect(col: u32, row: u32, w: u32, h: u32) -> Rect {
        Rect { col, row, w, h }
    }

    const CITY: NodeId = NodeId(1);

    fn file(id: u64, lines: u32) -> FileIn {
        FileIn {
            id: NodeId(id),
            measure: Measure::Lines(lines),
            first_commit: id as i64,
            path: format!("f{id:04}").into_bytes(),
        }
    }

    fn cin(id: u64, kind: ContainerKind) -> ContainerIn {
        ContainerIn {
            id: NodeId(id),
            kind,
            role: Role::Library,
            pinned_order: None,
            first_commit: id as i64,
            path: format!("c{id:04}").into_bytes(),
            children: Vec::new(),
            files: Vec::new(),
        }
    }

    /// Files as (id, col, row, bucket); a module as (id, rect, files); a
    /// district as (id, rect, modules). File and container `id` is also its
    /// first commit, so lower ids come first in step 1 order.
    type Files = Vec<(u64, u32, u32, u8)>;
    type Modules = Vec<(u64, Rect, Files)>;

    fn city(extent: (u32, u32), districts: Vec<(u64, Rect, Modules)>) -> LiveLayout {
        let rec = |id: u64, kind, parent: Option<NodeId>, rect| ContainerRec {
            node: NodeId(id),
            kind,
            parent,
            rect,
        };
        let mut recs = vec![rec(
            1,
            ContainerKind::City,
            None,
            rect(0, 0, extent.0, extent.1),
        )];
        let mut plots = Vec::new();
        let mut tree = cin(1, ContainerKind::City);
        for (d, dr, modules) in districts {
            recs.push(rec(d, ContainerKind::District, Some(CITY), dr));
            let mut dt = cin(d, ContainerKind::District);
            for (m, mr, files) in modules {
                recs.push(rec(m, ContainerKind::Module, Some(NodeId(d)), mr));
                let mut mt = cin(m, ContainerKind::Module);
                for (f, col, row, b) in files {
                    plots.push(PlotRec {
                        node: NodeId(f),
                        parent: NodeId(m),
                        col,
                        row,
                        bucket: Bucket(b),
                    });
                    mt.files.push(file(f, 1));
                }
                dt.children.push(mt);
            }
            tree.children.push(dt);
        }
        LiveLayout::from_layout(Layout::new(extent, recs, plots), &tree).expect("valid layout")
    }

    /// A container's inner grid as rows of `.` (free) and `#` (taken).
    fn draw(l: &LiveLayout, id: u64) -> Vec<String> {
        let o = &l.conts[&NodeId(id)].occ;
        (0..o.inner.h)
            .map(|y| {
                (0..o.inner.w)
                    .map(|x| if o.is_free(x, y) { '.' } else { '#' })
                    .collect()
            })
            .collect()
    }

    fn rect_of(l: &LiveLayout, id: u64) -> Rect {
        l.container(NodeId(id)).unwrap().rect
    }

    fn ids(v: &[u64]) -> Vec<NodeId> {
        v.iter().map(|&i| NodeId(i)).collect()
    }

    fn moved_ids(r: &BatchReport) -> Vec<NodeId> {
        r.moved.iter().map(|m| m.node).collect()
    }

    /// A full 2 x 2 module 20 at the north-west of district 10.
    fn full_module() -> Modules {
        vec![(
            20,
            rect(1, 1, 4, 4),
            vec![
                (100, 2, 2, 0),
                (101, 3, 2, 0),
                (102, 2, 3, 0),
                (103, 3, 3, 0),
            ],
        )]
    }

    const ANNEX1: NodeId = NodeId(u64::MAX - 1);
    const ANNEX2: NodeId = NodeId(u64::MAX - 2);

    #[test]
    fn blocked_growth_adds_an_annex() {
        // Rewritten for decision 0030 (was blocked_growth_moves_only_that_
        // module). 21 is below 20, so 20 cannot grow south: it keeps its
        // place and gains a 3 x 3 annex (inner side max(1, ceil(sqrt(4 /
        // 4)))), placed in the district closest to 20's centre, ties north.
        let mut modules = full_module();
        modules.push((21, rect(1, 5, 4, 4), vec![(110, 2, 6, 0)]));
        let mut l = city((20, 20), vec![(10, rect(0, 0, 12, 12), modules)]);
        let before = l.layout();
        let r = l.apply(&[Change::Add(file(104, 1), NodeId(20))]).unwrap();
        for c in &before.containers {
            assert_eq!(l.container(c.node), Some(c));
        }
        assert_eq!(rect_of(&l, ANNEX1.0), rect(5, 1, 3, 3));
        assert_eq!(l.container(ANNEX1).unwrap().parent, Some(NodeId(10)));
        assert_eq!(l.annexes_of(NodeId(20)), &[ANNEX1]);
        let p = *l.plot(NodeId(104)).unwrap();
        assert_eq!((p.parent, p.col, p.row), (ANNEX1, 6, 2));
        assert_eq!(moved_ids(&r), ids(&[104]));
        assert!(r.grown.is_empty() && r.relocated.is_empty() && r.added.is_empty());
        let lay = l.layout();
        assert_eq!(lay.annexes.len(), 1);
        assert_eq!(lay.annexes[0].container, NodeId(20));
        assert_eq!(lay.owner(ANNEX1), NodeId(20));
        assert!(l.occupancy_matches());
    }

    #[test]
    fn a_full_district_grows_to_hold_the_annex() {
        // Rewritten for decision 0030 (was a_full_district_grows_and_the_
        // module_moves_inside_it). The district has no room for 20's annex:
        // it follows the same rule and grows south in place by three rows.
        let mut l = city((12, 12), vec![(10, rect(0, 0, 6, 6), full_module())]);
        let r = l.apply(&[Change::Add(file(104, 1), NodeId(20))]).unwrap();
        assert_eq!(rect_of(&l, 10), rect(0, 0, 6, 9));
        assert_eq!(rect_of(&l, 20), rect(1, 1, 4, 4));
        // Columns 1 and 2 tie on distance to 20's centre: west wins.
        assert_eq!(rect_of(&l, ANNEX1.0), rect(1, 5, 3, 3));
        assert_eq!(l.place_of(NodeId(104)), Some((2, 6, Bucket(0))));
        assert_eq!(r.grown, ids(&[10]));
        assert!(r.relocated.is_empty());
        assert_eq!(moved_ids(&r), ids(&[104]));
        assert!(!r.city_grew);
        assert!(l.occupancy_matches());
    }

    #[test]
    fn a_full_district_gains_an_annex_and_the_city_grows_east() {
        // Rewritten for decision 0030 (was the_cascade_reaches_the_city_
        // which_grows_east). The district cannot grow either: it gains a
        // 5 x 5 annex (inner side max(3, ceil(sqrt(16 / 4)))), for which the
        // city grows east by five columns; 20's annex lies in it.
        let mut l = city((6, 6), vec![(10, rect(0, 0, 6, 6), full_module())]);
        let r = l.apply(&[Change::Add(file(104, 1), NodeId(20))]).unwrap();
        assert!(r.city_grew);
        assert_eq!(l.extent(), (11, 6));
        assert_eq!(rect_of(&l, 10), rect(0, 0, 6, 6));
        assert_eq!(rect_of(&l, 20), rect(1, 1, 4, 4));
        // The district's annex is made first, so it has the first id.
        assert_eq!(l.annexes_of(NodeId(10)), &[ANNEX1]);
        assert_eq!(l.annexes_of(NodeId(20)), &[ANNEX2]);
        assert_eq!(rect_of(&l, ANNEX1.0), rect(6, 0, 5, 5));
        assert_eq!(rect_of(&l, ANNEX2.0), rect(7, 1, 3, 3));
        assert_eq!(l.container(ANNEX2).unwrap().parent, Some(ANNEX1));
        assert_eq!(l.place_of(NodeId(104)), Some((8, 2, Bucket(0))));
        assert!(r.relocated.is_empty() && r.grown.is_empty());
        assert_eq!(moved_ids(&r), ids(&[104]));
        assert!(l.occupancy_matches());
        // Deleting the file empties both annexes, and both go.
        l.apply(&[Change::Remove(NodeId(104))]).unwrap();
        assert!(l.layout().annexes.is_empty());
        assert!(l.container(ANNEX1).is_none() && l.container(ANNEX2).is_none());
        assert!(l.occupancy_matches());
    }

    #[test]
    fn a_district_with_room_below_grows_for_the_annex() {
        // Rewritten for decision 0030 (was a_district_with_room_below_
        // grows_in_place): nothing relocates.
        let mut l = city((6, 20), vec![(10, rect(0, 0, 6, 6), full_module())]);
        let r = l.apply(&[Change::Add(file(104, 1), NodeId(20))]).unwrap();
        assert_eq!(rect_of(&l, 10), rect(0, 0, 6, 9));
        assert!(r.relocated.is_empty());
        assert!(!r.city_grew);
    }

    #[test]
    fn a_full_module_grows_south_in_place() {
        let mut l = city((20, 20), vec![(10, rect(0, 0, 12, 12), full_module())]);
        let r = l.apply(&[Change::Add(file(104, 1), NodeId(20))]).unwrap();
        assert_eq!(rect_of(&l, 20), rect(1, 1, 4, 5));
        // Closest to 103 at (3, 3): straight below it.
        assert_eq!(l.place_of(NodeId(104)), Some((3, 4, Bucket(0))));
        assert_eq!(draw(&l, 20), ["##", "##", ".#"]);
        assert_eq!(moved_ids(&r), ids(&[104]));
        assert_eq!((r.grown.clone(), r.relocated.clone()), (ids(&[20]), vec![]));
        assert!(!r.city_grew);
        assert!(l.occupancy_matches());
    }

    #[test]
    fn research_blocked_growth_moves_only_that_module() {
        // SDD rule 4 before decision 0030, kept selectable for the spike.
        let mut modules = full_module();
        modules.push((21, rect(1, 5, 4, 4), vec![(110, 2, 6, 0)]));
        let mut l = city((20, 20), vec![(10, rect(0, 0, 12, 12), modules)]);
        let before = l.layout();
        l.set_growth(Growth::Sdd);
        let r = l.apply(&[Change::Add(file(104, 1), NodeId(20))]).unwrap();
        // 21 is below 20: 20 moves by rule 1 at its grown size (4 x 5),
        // anchored on the district's north-west corner (no earlier sibling),
        // with its old rectangle still taken: east of itself.
        assert_eq!(rect_of(&l, 20), rect(5, 1, 4, 5));
        assert_eq!(rect_of(&l, 21), rect(1, 5, 4, 4));
        assert_eq!(l.place_of(NodeId(100)), Some((6, 2, Bucket(0))));
        assert_eq!(l.place_of(NodeId(104)), Some((7, 4, Bucket(0))));
        assert_eq!(l.place_of(NodeId(110)), Some((2, 6, Bucket(0))));
        assert_eq!(moved_ids(&r), ids(&[100, 101, 102, 103, 104]));
        for m in &r.moved[..4] {
            let (c, row, b) = m.from.unwrap();
            assert_eq!(
                m.to,
                Some((c + 4, row, b)),
                "shifted by the module's offset"
            );
        }
        assert_eq!(
            (r.grown.clone(), r.relocated.clone()),
            (ids(&[20]), ids(&[20]))
        );
        assert_eq!(
            l.layout().container(NodeId(10)),
            before.container(NodeId(10))
        );
        assert!(l.occupancy_matches());
    }

    #[test]
    fn research_a_full_district_grows_and_the_module_moves_inside_it() {
        // SDD rule 4 before decision 0030, kept selectable for the spike.
        // District 10 is exactly module 20 plus its border.
        let mut l = city((12, 12), vec![(10, rect(0, 0, 6, 6), full_module())]);
        l.set_growth(Growth::Sdd);
        let r = l.apply(&[Change::Add(file(104, 1), NodeId(20))]).unwrap();
        // 20 cannot grow past the district's edge, and the district has no
        // free position for 4 x 5 with 20's old rectangle taken: the
        // district grows south in place by the 5 rows that make room.
        assert_eq!(rect_of(&l, 10), rect(0, 0, 6, 11));
        assert_eq!(rect_of(&l, 20), rect(1, 5, 4, 5));
        assert_eq!(draw(&l, 10)[..4], ["....", "....", "....", "...."]);
        assert_eq!(r.grown, ids(&[10, 20]));
        assert_eq!(r.relocated, ids(&[20]));
        assert!(!r.city_grew);
        assert_eq!(l.extent(), (12, 12));
        assert!(l.occupancy_matches());
    }

    #[test]
    fn research_the_cascade_reaches_the_city_which_grows_east() {
        // SDD rule 4 before decision 0030, kept selectable for the spike.
        let mut l = city((6, 6), vec![(10, rect(0, 0, 6, 6), full_module())]);
        l.set_growth(Growth::Sdd);
        let r = l.apply(&[Change::Add(file(104, 1), NodeId(20))]).unwrap();
        // The district needs 6 x 11; the city is 6 rows high, so it grows
        // south to 11 rows, then east by the 6 columns that make room next
        // to the district's old rectangle.
        assert!(r.city_grew);
        assert_eq!(l.extent(), (12, 11));
        assert_eq!(rect_of(&l, 1), rect(0, 0, 12, 11));
        assert_eq!(rect_of(&l, 10), rect(6, 0, 6, 11));
        assert_eq!(rect_of(&l, 20), rect(7, 5, 4, 5));
        assert_eq!(r.relocated, ids(&[10, 20]));
        assert_eq!(r.grown, ids(&[10, 20]));
        assert_eq!(l.place_of(NodeId(104)), Some((9, 8, Bucket(0))));
        assert!(l.occupancy_matches());
    }

    #[test]
    fn research_a_district_with_room_below_grows_in_place() {
        // SDD rule 4 before decision 0030, kept selectable for the spike.
        // The city has room below the district: no plot moves except the
        // module's, which moves inside the grown district.
        let mut l = city((6, 20), vec![(10, rect(0, 0, 6, 6), full_module())]);
        l.set_growth(Growth::Sdd);
        let r = l.apply(&[Change::Add(file(104, 1), NodeId(20))]).unwrap();
        assert_eq!(rect_of(&l, 10), rect(0, 0, 6, 11));
        assert_eq!(r.relocated, ids(&[20]));
        assert!(!r.city_grew);
    }

    #[test]
    fn a_wide_file_widens_the_module() {
        // Module 20 is 2 cells wide inside; a 300-line file needs 5.
        let mut l = city((20, 20), vec![(10, rect(0, 0, 12, 12), full_module())]);
        let r = l.apply(&[Change::Add(file(104, 300), NodeId(20))]).unwrap();
        // Widened to 5 and 5 rows added: in place, the strips are free.
        assert_eq!(rect_of(&l, 20), rect(1, 1, 7, 9));
        assert_eq!(r.grown, ids(&[20]));
        assert!(r.relocated.is_empty());
        assert_eq!(l.place_of(NodeId(104)).unwrap().2, Bucket(4));
        assert!(l.occupancy_matches());
    }

    #[test]
    fn a_new_container_is_surveyed_and_placed_by_rule_1() {
        let mut l = city((20, 20), vec![(10, rect(0, 0, 12, 12), full_module())]);
        let mut m = cin(30, ContainerKind::Module);
        m.files = vec![file(200, 1), file(201, 1)];
        let r = l.apply(&[Change::AddContainer(m, NodeId(10))]).unwrap();
        // Two 1 x 1 files: 2 x 2 inside (survey step 2), 4 x 4 with the
        // border; closest to module 20, the previous sibling: east of it.
        assert_eq!(rect_of(&l, 30), rect(5, 1, 4, 4));
        assert_eq!(l.place_of(NodeId(200)), Some((6, 2, Bucket(0))));
        assert_eq!(l.place_of(NodeId(201)), Some((7, 2, Bucket(0))));
        assert_eq!(r.added, ids(&[30]));
        assert_eq!(moved_ids(&r), ids(&[200, 201]));
        assert!(l.occupancy_matches());
    }

    #[test]
    fn a_move_into_a_new_container_is_one_trip() {
        let mut l = city((20, 20), vec![(10, rect(0, 0, 12, 12), full_module())]);
        let mut m = cin(30, ContainerKind::Module);
        m.files = vec![file(103, 1)];
        let r = l.apply(&[Change::AddContainer(m, NodeId(10))]).unwrap();
        assert_eq!(r.moved.len(), 1);
        assert_eq!(r.moved[0].from, Some((3, 3, Bucket(0))));
        assert_eq!(l.plot(NodeId(103)).unwrap().parent, NodeId(30));
        assert!(l.occupancy_matches());
    }

    #[test]
    fn an_emptied_container_is_removed_at_the_end_of_the_batch() {
        let mut modules = full_module();
        modules.push((21, rect(5, 1, 3, 3), vec![(110, 6, 2, 0)]));
        let mut l = city((20, 20), vec![(10, rect(0, 0, 12, 12), modules)]);
        // Removing the last file and adding one in the same batch keeps 21.
        let r = l
            .apply(&[
                Change::Add(file(111, 1), NodeId(21)),
                Change::Remove(NodeId(110)),
            ])
            .unwrap();
        assert!(r.removed.is_empty());
        assert_eq!(l.place_of(NodeId(111)), Some((6, 2, Bucket(0))));
        // Now empty it: 21 goes, its rectangle is free again.
        let r = l.apply(&[Change::Remove(NodeId(111))]).unwrap();
        assert_eq!(r.removed, ids(&[21]));
        assert!(l.container(NodeId(21)).is_none());
        assert_eq!(draw(&l, 10)[0], "####......");
        // Emptying the last module empties the district too; the city stays.
        let all: Vec<Change> = (100..104).map(|i| Change::Remove(NodeId(i))).collect();
        let r = l.apply(&all).unwrap();
        assert_eq!(r.removed, ids(&[10, 20]));
        assert_eq!(l.layout().containers.len(), 1);
        assert!(l.occupancy_matches());
    }

    #[test]
    fn invalid_batches_change_nothing() {
        let mut l = city((20, 20), vec![(10, rect(0, 0, 12, 12), full_module())]);
        let before = l.layout();
        let mut dup = cin(20, ContainerKind::Module);
        dup.files = vec![file(300, 1)];
        let empty = cin(31, ContainerKind::Module);
        let cases: Vec<(Vec<Change>, ChangeError)> = vec![
            (
                vec![
                    Change::Add(file(104, 1), NodeId(20)),
                    Change::Remove(NodeId(999)),
                ],
                ChangeError::UnknownFile(NodeId(999)),
            ),
            (
                vec![Change::Remove(NodeId(100)), Change::Remove(NodeId(100))],
                ChangeError::Conflict(NodeId(100)),
            ),
            (
                vec![
                    Change::Remove(NodeId(100)),
                    Change::Measure(NodeId(100), Measure::Lines(90)),
                ],
                ChangeError::Conflict(NodeId(100)),
            ),
            (
                vec![Change::Add(file(104, 1), NodeId(77))],
                ChangeError::UnknownContainer(NodeId(77)),
            ),
            (
                vec![Change::AddContainer(dup, NodeId(10))],
                ChangeError::DuplicateContainer(NodeId(20)),
            ),
            (
                vec![Change::AddContainer(empty, NodeId(10))],
                ChangeError::EmptyContainer(NodeId(31)),
            ),
            (
                vec![Change::Add(file(20, 1), NodeId(10))],
                ChangeError::DuplicateFile(NodeId(20)),
            ),
        ];
        for (batch, want) in cases {
            assert_eq!(l.apply(&batch), Err(want), "{batch:?}");
            let mut rev = batch.clone();
            rev.reverse();
            assert_eq!(l.apply(&rev), Err(want), "reversed {batch:?}");
            assert_eq!(l.layout(), before);
        }
        // No hidden state changed either: the occupancy matches, and the
        // same valid batch gives the same result as on an untouched copy.
        assert!(l.occupancy_matches());
        let mut fresh = city((20, 20), vec![(10, rect(0, 0, 12, 12), full_module())]);
        let next = [
            Change::Add(file(104, 300), NodeId(20)),
            Change::Measure(NodeId(101), Measure::Lines(60)),
        ];
        assert_eq!(l.clone().apply(&next), fresh.apply(&next));
        let mut a = l.clone();
        a.apply(&next).unwrap();
        assert_eq!(a.layout(), fresh.layout());
        // A rename and an edit of one file go together.
        l.apply(&[
            Change::Measure(NodeId(100), Measure::Lines(1)),
            Change::Rename {
                id: NodeId(100),
                new_path: b"x".to_vec(),
                new_parent: NodeId(20),
            },
        ])
        .unwrap();
    }

    /// Brute force rule 1 over every position.
    fn brute(inner: Rect, obs: &[Rect], size: (u32, u32), a: (i64, i64)) -> Option<(u32, u32)> {
        let mut best: Option<(i64, u32, u32)> = None;
        if size.0 > inner.w || size.1 > inner.h {
            return None;
        }
        for row in inner.row..=inner.row + inner.h - size.1 {
            for col in inner.col..=inner.col + inner.w - size.0 {
                let r = rect(col, row, size.0, size.1);
                if obs.iter().any(|o| o.overlaps(r)) {
                    continue;
                }
                let dx = 2 * i64::from(col) + i64::from(size.0) - a.0;
                let dy = 2 * i64::from(row) + i64::from(size.1) - a.1;
                let c = (dx * dx + dy * dy, row, col);
                if best.is_none_or(|b| c < b) {
                    best = Some(c);
                }
            }
        }
        best.map(|(_, r, c)| (c, r))
    }

    #[test]
    fn nearest_rect_matches_brute_force() {
        let mut s = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = |n: u64| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s % n
        };
        for _ in 0..3_000 {
            let inner = rect(
                rnd(4) as u32,
                rnd(4) as u32,
                1 + rnd(14) as u32,
                1 + rnd(14) as u32,
            );
            let mut obs = Vec::new();
            for _ in 0..rnd(9) {
                let w = 1 + rnd(5) as u32;
                let h = 1 + rnd(5) as u32;
                let o = rect(
                    inner.col + rnd(u64::from(inner.w)) as u32,
                    inner.row + rnd(u64::from(inner.h)) as u32,
                    w,
                    h,
                );
                // Obstacles may overlap each other or the edge: the search
                // only needs them as blocked cells.
                obs.push(o);
            }
            let size = (1 + rnd(6) as u32, 1 + rnd(6) as u32);
            let a = (rnd(40) as i64 - 4, rnd(40) as i64 - 4);
            let want = brute(inner, &obs, size, a);
            assert_eq!(nearest_rect(inner, &obs, size, a, None), want);
            // With row counts of the same obstacles.
            let rows: Vec<u32> = (inner.row..inner.row + inner.h)
                .map(|y| {
                    (inner.col..inner.col + inner.w)
                        .filter(|&x| !obs.iter().any(|o| o.overlaps(rect(x, y, 1, 1))))
                        .count() as u32
                })
                .collect();
            assert_eq!(
                nearest_rect(inner, &obs, size, a, Some(&rows)),
                want,
                "{inner:?} {obs:?} {size:?} {a:?}"
            );
        }
    }

    #[test]
    fn best_window_is_the_max_of_window_minimums() {
        let runs = [3, 1, 4, 4, 2, 5, 5, 5, 0];
        assert_eq!(best_window(&runs, 1), 5);
        assert_eq!(best_window(&runs, 2), 5);
        assert_eq!(best_window(&runs, 3), 5);
        assert_eq!(best_window(&runs, 4), 2);
        assert_eq!(best_window(&runs, 9), 0);
        assert_eq!(best_window(&runs, 10), 0);
    }
}
