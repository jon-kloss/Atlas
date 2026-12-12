//! The rules for change of SDD 4.3: a [`LiveLayout`] that applies changes and
//! moves as little as possible.
//!
//! - Rule 1, a new file: the free position that fits it and lies closest to
//!   the previous sibling in step 1 order.
//! - Rule 2, a deleted file frees its plot.
//! - Rule 3, a bucket change: grow in place when the cells east and south are
//!   free, always shrink in place, otherwise keep the plot and the old
//!   footprint until it can grow in place (decision 0030, `crate::growth`).
//! - Rule 4, a container with no room: [`LiveLayout::apply`] grows it in
//!   place or gives it an annex (decision 0030, `crate::growth`).
//! - Rule 5, a rename inside one container keeps the plot; a move to another
//!   container is a deletion and a new file, reported as one [`Moved`].
//!
//! [`LiveLayout::apply_file`] applies one file change without rule 4: a
//! change that does not fit returns [`ChangeError::NoRoom`] and changes
//! nothing. [`LiveLayout::apply`] applies a whole batch with every rule.
//!
//! Assumptions where the SDD is open (decision 0028, story #90):
//! - "Closest" is the Euclidean distance between plot centres, compared as
//!   squared integers on doubled coordinates so every system agrees.
//! - Ties go north first, then west (smallest row, then smallest column).
//! - With no earlier sibling the anchor is the north-west corner of the
//!   container's inner rectangle (the point, not a cell).
//! - The previous sibling may be a sub-container (the survey packs mixed
//!   children); its rectangle centre is the anchor.
//! - Growing keeps the north-west corner fixed; so does shrinking.
//! - A move to another container keeps the file's bucket and first commit.
//! - A change of measure type (text to asset) is an ordinary measure change.
//!
//! Every error leaves the layout exactly as it was. Nothing iterates a hash
//! map, and every choice is made in integers with a total order, so a change
//! gives the same result on every system and however the `LiveLayout` was
//! reached.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use atlas_core::NodeId;

use crate::grid::{Bucket, Rect};
use crate::growth::{Growth, Rule3};
use crate::live_container::{Rep, Search};
use crate::model::{AnnexRec, ContainerIn, ContainerRec, FileIn, Layout, Measure, PlotRec};
use crate::survey::{SurveyRules, container_key, file_key};

/// A position and bucket of a plot: column, row, bucket.
pub type Place = (u32, u32, Bucket);

/// One change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// A new file in the container `parent` (rule 1).
    Add(FileIn, NodeId),
    /// A deleted file (rule 2).
    Remove(NodeId),
    /// A file's new size; its bucket follows [`Bucket::next`] (rule 3).
    Measure(NodeId, Measure),
    /// A rename or move (rule 5). The id stays.
    Rename {
        id: NodeId,
        new_path: Vec<u8>,
        new_parent: NodeId,
    },
    /// A new container in the container `parent`, with everything in it
    /// (story #91). It is sized by the first survey of its contents and
    /// placed by rule 1 among its siblings. A file in it that is already
    /// placed elsewhere moves into it (rule 5, one trip); its bucket follows
    /// [`Bucket::next`] from its old bucket. Every container in it must hold
    /// at least one file somewhere below it.
    AddContainer(ContainerIn, NodeId),
}

/// One entry of the change report: where a file was and where it is now.
/// `from` is `None` for a new file, `to` is `None` for a deleted one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moved {
    pub node: NodeId,
    pub from: Option<Place>,
    pub to: Option<Place>,
}

/// Why a change or a batch was not applied. The layout is unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeError {
    /// The container has no free position where the file fits. Only
    /// [`LiveLayout::apply_file`] returns it; [`LiveLayout::apply`] makes
    /// room by rule 4.
    NoRoom { container: NodeId },
    /// No container with this id.
    UnknownContainer(NodeId),
    /// No file with this id.
    UnknownFile(NodeId),
    /// A file with this id is already placed, or the id is taken.
    DuplicateFile(NodeId),
    /// A new container's id is already taken.
    DuplicateContainer(NodeId),
    /// A new container with no file anywhere below it.
    EmptyContainer(NodeId),
    /// A file named by more than one change of a batch (only a measure and
    /// a rename of the same file may go together).
    Conflict(NodeId),
}

impl ChangeError {
    /// The id the error is about.
    #[must_use]
    pub fn node(&self) -> NodeId {
        match *self {
            ChangeError::NoRoom { container } => container,
            ChangeError::UnknownContainer(id)
            | ChangeError::UnknownFile(id)
            | ChangeError::DuplicateFile(id)
            | ChangeError::DuplicateContainer(id)
            | ChangeError::EmptyContainer(id)
            | ChangeError::Conflict(id) => id,
        }
    }
}

impl fmt::Display for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChangeError::NoRoom { container } => write!(f, "no room in container {container:?}"),
            ChangeError::UnknownContainer(id) => write!(f, "unknown container {id:?}"),
            ChangeError::UnknownFile(id) => write!(f, "unknown file {id:?}"),
            ChangeError::DuplicateFile(id) => write!(f, "file {id:?} is already placed"),
            ChangeError::DuplicateContainer(id) => write!(f, "container id {id:?} is taken"),
            ChangeError::EmptyContainer(id) => write!(f, "new container {id:?} holds no file"),
            ChangeError::Conflict(id) => write!(f, "file {id:?} is named by conflicting changes"),
        }
    }
}

impl std::error::Error for ChangeError {}

/// Why a [`LiveLayout`] could not be built: the layout and the tree disagree,
/// or the layout breaks the invariants of #88.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildError {
    /// A container of the tree has no record in the layout.
    MissingContainer(NodeId),
    /// A file of the tree has no plot in the layout.
    MissingPlot(NodeId),
    /// A container or plot of the layout is not in the tree.
    NotInTree(NodeId),
    /// The layout's parent of this node differs from the tree's.
    WrongParent(NodeId),
    /// The id appears twice.
    Duplicate(NodeId),
    /// A plot or container lies outside its parent's inner rectangle.
    OutOfBounds(NodeId),
    /// A plot or container overlaps a sibling.
    Overlap(NodeId),
    /// An annex record without a matching container record, of a container
    /// not in the tree (or the city, or another annex), outside its
    /// container's parent, or holding nothing.
    Annex(NodeId),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (what, id) = match self {
            BuildError::MissingContainer(id) => ("container missing from the layout", id),
            BuildError::MissingPlot(id) => ("file missing from the layout", id),
            BuildError::NotInTree(id) => ("layout node not in the tree", id),
            BuildError::WrongParent(id) => ("parent differs between layout and tree", id),
            BuildError::Duplicate(id) => ("duplicate id", id),
            BuildError::OutOfBounds(id) => ("outside its parent", id),
            BuildError::Overlap(id) => ("overlaps a sibling", id),
            BuildError::Annex(id) => ("annex does not match its container", id),
        };
        write!(f, "{what}: {id:?}")
    }
}

impl std::error::Error for BuildError {}

/// Owned step 1 key: pin, role, first commit, path, id.
pub(crate) type Key = ((u8, u32), u8, i64, Vec<u8>, NodeId);

pub(crate) fn owned(k: crate::survey::Key<'_>) -> Key {
    (k.0, k.1, k.2, k.3.to_vec(), k.4)
}

/// A child of a container in step 1 order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kid {
    pub(crate) key: Key,
    pub(crate) file: bool,
}

/// What a file needs for its order key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileMeta {
    pub(crate) first_commit: i64,
    pub(crate) path: Vec<u8>,
    /// The size last reported; with the drawn bucket it says whether the
    /// footprint is held (rule 3).
    pub(crate) measure: Measure,
}

/// A placed container with its own step 1 key, the occupancy of its inner
/// rectangle and its children sorted by step 1 key.
#[derive(Clone, Debug)]
pub(crate) struct Cont {
    pub(crate) rec: ContainerRec,
    pub(crate) key: Key,
    pub(crate) occ: ContainerOcc,
    pub(crate) kids: Vec<Kid>,
}

/// A layout that applies changes by the rules for change.
#[derive(Clone, Debug)]
pub struct LiveLayout {
    pub(crate) extent: (u32, u32),
    /// The container with no parent.
    pub(crate) root: NodeId,
    pub(crate) conts: BTreeMap<NodeId, Cont>,
    pub(crate) plots: BTreeMap<NodeId, PlotRec>,
    pub(crate) meta: BTreeMap<NodeId, FileMeta>,
    /// Which container-growth rule applies (spike #178); SDD rule 4 by
    /// default.
    pub(crate) growth: Growth,
    /// The survey rules that size a new container.
    pub(crate) new_rules: SurveyRules,
    /// Annexes (candidate C, spike #178): annex -> the container it extends.
    pub(crate) annex_of: BTreeMap<NodeId, NodeId>,
    /// Annexes of each container, oldest first.
    pub(crate) annexes: BTreeMap<NodeId, Vec<NodeId>>,
    /// Annexes made so far; ids count down from `u64::MAX`.
    pub(crate) annex_count: u64,
    /// Which rule 3 variant applies; hold (SDD 4.3 rule 3) by default.
    pub(crate) rule3: Rule3,
    /// Files whose footprint is smaller than their size says, by the
    /// rectangle that holds them (rule 3 hold).
    pub(crate) held: BTreeMap<NodeId, BTreeSet<NodeId>>,
}

impl LiveLayout {
    /// Builds a live layout from a placed `layout` (a survey or a reloaded
    /// lock) and the tree it places, which supplies step 1 order. Every
    /// container and file must appear in both, with the same parents, and the
    /// layout must hold the invariants of #88 (inside the parent's inner
    /// rectangle, no overlap).
    pub fn from_layout(layout: Layout, tree: &ContainerIn) -> Result<LiveLayout, BuildError> {
        let Layout {
            extent,
            containers: rec_vec,
            plots: plot_vec,
            annexes: annex_vec,
        } = layout;
        let mut recs: BTreeMap<NodeId, ContainerRec> = BTreeMap::new();
        for c in rec_vec {
            if recs.insert(c.node, c).is_some() {
                return Err(BuildError::Duplicate(c.node));
            }
        }
        let mut plots = BTreeMap::new();
        for p in plot_vec {
            if plots.insert(p.node, p).is_some() {
                return Err(BuildError::Duplicate(p.node));
            }
        }
        // Annex -> the container it belongs to.
        let mut annex_of: BTreeMap<NodeId, NodeId> = BTreeMap::new();
        for a in &annex_vec {
            if annex_of.insert(a.annex, a.container).is_some() {
                return Err(BuildError::Duplicate(a.annex));
            }
        }
        let owner = |id: NodeId| annex_of.get(&id).copied().unwrap_or(id);

        // Children of every rectangle (container or annex), and the step 1
        // key of every container of the tree.
        let mut lists: BTreeMap<NodeId, Vec<Kid>> = BTreeMap::new();
        let mut keys: BTreeMap<NodeId, Key> = BTreeMap::new();
        let mut meta = BTreeMap::new();
        let mut stack: Vec<(&ContainerIn, Option<NodeId>)> = vec![(tree, None)];
        while let Some((c, parent)) = stack.pop() {
            let rec = recs.get(&c.id).ok_or(BuildError::MissingContainer(c.id))?;
            if annex_of.contains_key(&c.id) || keys.contains_key(&c.id) {
                return Err(BuildError::Duplicate(c.id));
            }
            if rec.parent.map(owner) != parent {
                return Err(BuildError::WrongParent(c.id));
            }
            if let Some(p) = rec.parent {
                lists.entry(p).or_default().push(Kid {
                    key: owned(container_key(c)),
                    file: false,
                });
            }
            for sub in &c.children {
                stack.push((sub, Some(c.id)));
            }
            for f in &c.files {
                let p = plots.get(&f.id).ok_or(BuildError::MissingPlot(f.id))?;
                if owner(p.parent) != c.id {
                    return Err(BuildError::WrongParent(f.id));
                }
                let m = FileMeta {
                    first_commit: f.first_commit,
                    path: f.path.clone(),
                    measure: f.measure,
                };
                if meta.insert(f.id, m).is_some() {
                    return Err(BuildError::Duplicate(f.id));
                }
                lists.entry(p.parent).or_default().push(Kid {
                    key: owned(file_key(f.first_commit, &f.path, f.id)),
                    file: true,
                });
            }
            keys.insert(c.id, owned(container_key(c)));
        }
        // Every annex: a record that matches, its container in the tree and
        // not the city, inside its container's parent or one of that
        // parent's annexes, of its container's kind, holding something.
        for a in &annex_vec {
            let rec = recs.get(&a.annex).ok_or(BuildError::Annex(a.annex))?;
            let ok = keys.contains_key(&a.container)
                && !annex_of.contains_key(&a.container)
                && rec.rect == a.rect()
                && recs[&a.container].kind == rec.kind
                && rec
                    .parent
                    .is_some_and(|p| Some(owner(p)) == recs[&a.container].parent.map(owner));
            if !ok {
                return Err(BuildError::Annex(a.annex));
            }
            let mut key = keys[&a.container].clone();
            key.4 = a.annex;
            lists
                .entry(rec.parent.expect("checked above"))
                .or_default()
                .push(Kid {
                    key: key.clone(),
                    file: false,
                });
            keys.insert(a.annex, key);
        }
        if let Some(a) = annex_vec
            .iter()
            .find(|a| lists.get(&a.annex).is_none_or(Vec::is_empty))
        {
            return Err(BuildError::Annex(a.annex));
        }
        if let Some(id) = recs.keys().find(|id| !keys.contains_key(id)) {
            return Err(BuildError::NotInTree(*id));
        }
        if let Some(id) = plots.keys().find(|id| recs.contains_key(id)) {
            return Err(BuildError::Duplicate(*id));
        }
        let root = recs[&tree.id];
        let whole = Rect {
            col: 0,
            row: 0,
            w: extent.0,
            h: extent.1,
        };
        if !whole.contains(root.rect) {
            return Err(BuildError::OutOfBounds(root.node));
        }
        if let Some(id) = plots.keys().find(|id| !meta.contains_key(id)) {
            return Err(BuildError::NotInTree(*id));
        }

        let mut conts: BTreeMap<NodeId, Cont> = recs
            .values()
            .map(|c| {
                let key = keys.remove(&c.node).expect("every record is keyed");
                let mut list = lists.remove(&c.node).unwrap_or_default();
                list.sort_unstable_by(|a, b| a.key.cmp(&b.key));
                let cont = Cont {
                    rec: *c,
                    key,
                    occ: ContainerOcc::new(inner_of(c)),
                    kids: list,
                };
                (c.node, cont)
            })
            .collect();
        for c in recs.values() {
            let Some(parent) = c.parent else { continue };
            let pc = conts
                .get_mut(&parent)
                .ok_or(BuildError::WrongParent(c.node))?;
            pc.occ.place(c.node, c.rect)?;
        }
        let mut held: BTreeMap<NodeId, BTreeSet<NodeId>> = BTreeMap::new();
        for p in plots.values() {
            let pc = conts
                .get_mut(&p.parent)
                .ok_or(BuildError::WrongParent(p.node))?;
            pc.occ.place(p.node, plot_rect(p.col, p.row, p.bucket))?;
            if Bucket::next(Some(p.bucket), meta[&p.node].measure) > p.bucket {
                held.entry(p.parent).or_default().insert(p.node);
            }
        }
        let mut annexes: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for (&a, &o) in &annex_of {
            annexes.entry(o).or_default().push(a);
        }

        Ok(LiveLayout {
            extent,
            root: tree.id,
            conts,
            plots,
            meta,
            growth: Growth::default(),
            new_rules: SurveyRules::default(),
            annex_of,
            annexes,
            annex_count: 0,
            rule3: Rule3::default(),
            held,
        })
    }

    /// The current layout, sorted by node id.
    #[must_use]
    pub fn layout(&self) -> Layout {
        Layout {
            extent: self.extent,
            containers: self.conts.values().map(|c| c.rec).collect(),
            plots: self.plots.values().copied().collect(),
            annexes: self
                .annex_of
                .iter()
                .map(|(&annex, &container)| {
                    let r = self.conts[&annex].rec.rect;
                    AnnexRec {
                        annex,
                        container,
                        col: r.col,
                        row: r.row,
                        w: r.w,
                        h: r.h,
                    }
                })
                .collect(),
        }
    }

    /// The plot of a file.
    #[must_use]
    pub fn plot(&self, id: NodeId) -> Option<&PlotRec> {
        self.plots.get(&id)
    }

    /// The record of a container.
    #[must_use]
    pub fn container(&self, id: NodeId) -> Option<&ContainerRec> {
        self.conts.get(&id).map(|c| &c.rec)
    }

    /// Number of placed files.
    #[must_use]
    pub fn plot_count(&self) -> usize {
        self.plots.len()
    }

    /// East-west and north-south size of the city in cells.
    #[must_use]
    pub fn extent(&self) -> (u32, u32) {
        self.extent
    }

    /// Free cells in a container's inner rectangle.
    #[must_use]
    pub fn free_cells(&self, container: NodeId) -> Option<u64> {
        let c = self.conts.get(&container)?;
        Some(c.occ.free.iter().map(|&f| u64::from(f)).sum())
    }

    /// Applies one file change by rules 1, 2, 3 and 5 and reports what
    /// moved; a change that does not fit returns [`ChangeError::NoRoom`]
    /// (no rule 4), and containers are never added or removed. On error
    /// nothing has changed. A [`Change::AddContainer`] has no such form: it
    /// is applied as a batch of one by [`LiveLayout::apply`].
    pub fn apply_file(&mut self, change: Change) -> Result<Vec<Moved>, ChangeError> {
        let mut rep = Rep::default();
        match change {
            Change::Add(f, parent) => self.add(f, parent, false, &mut rep)?,
            Change::Remove(id) => self.remove(id, &mut rep).map(|_| ())?,
            Change::Measure(id, m) => self.measure(id, m, false, &mut rep)?,
            Change::Rename {
                id,
                new_path,
                new_parent,
            } => self.rename(id, new_path, new_parent, false, &mut rep)?,
            c @ Change::AddContainer(..) => return self.apply(&[c]).map(|r| r.moved),
        }
        self.retry_held(&mut rep);
        Ok(self.moved(&mut rep))
    }

    /// Doubled centre of the child just before `key` in container `cid`,
    /// skipping `skip`; the doubled north-west inner corner if none.
    pub(crate) fn anchor(&self, cid: NodeId, key: &Key, skip: Option<NodeId>) -> (i64, i64) {
        let c = &self.conts[&cid];
        let end = c.kids.partition_point(|k| k.key < *key);
        for k in c.kids[..end].iter().rev() {
            let id = k.key.4;
            if Some(id) == skip {
                continue;
            }
            let r = self.kid_rect(k);
            return (
                2 * i64::from(r.col) + i64::from(r.w),
                2 * i64::from(r.row) + i64::from(r.h),
            );
        }
        let inner = c.occ.inner;
        (2 * i64::from(inner.col), 2 * i64::from(inner.row))
    }

    /// The rectangle a child takes in its parent.
    pub(crate) fn kid_rect(&self, k: &Kid) -> Rect {
        let id = k.key.4;
        if k.file {
            let p = &self.plots[&id];
            plot_rect(p.col, p.row, p.bucket)
        } else {
            self.conts[&id].rec.rect
        }
    }

    fn file_key_of(&self, id: NodeId) -> Key {
        let m = &self.meta[&id];
        owned(file_key(m.first_commit, &m.path, id))
    }

    pub(crate) fn insert_kid(&mut self, cid: NodeId, key: Key, file: bool) {
        let kids = &mut self.conts.get_mut(&cid).expect("container exists").kids;
        let i = kids.partition_point(|k| k.key < key);
        kids.insert(i, Kid { key, file });
    }

    pub(crate) fn remove_kid(&mut self, cid: NodeId, key: &Key) {
        let kids = &mut self.conts.get_mut(&cid).expect("container exists").kids;
        let i = kids
            .binary_search_by(|k| k.key.cmp(key))
            .expect("a child is listed in its parent");
        kids.remove(i);
    }

    pub(crate) fn place_of(&self, id: NodeId) -> Option<Place> {
        self.plots.get(&id).map(|p| (p.col, p.row, p.bucket))
    }

    pub(crate) fn touch(&self, rep: &mut Rep, id: NodeId) {
        rep.touch(id, self.place_of(id));
    }

    /// The consolidated report: every file whose place differs from what it
    /// was when `rep` first saw it, by node id.
    pub(crate) fn moved(&self, rep: &mut Rep) -> Vec<Moved> {
        rep.starts()
            .iter()
            .filter_map(|&(node, from)| {
                let to = self.place_of(node);
                (from != to).then_some(Moved { node, from, to })
            })
            .collect()
    }

    /// Rule 1. With `grow`, rule 4 makes room when there is none.
    pub(crate) fn add(
        &mut self,
        f: FileIn,
        parent: NodeId,
        grow: bool,
        rep: &mut Rep,
    ) -> Result<(), ChangeError> {
        if !self.is_tree_container(parent) {
            return Err(ChangeError::UnknownContainer(parent));
        }
        if self.plots.contains_key(&f.id) || self.conts.contains_key(&f.id) {
            return Err(ChangeError::DuplicateFile(f.id));
        }
        let bucket = Bucket::next(None, f.measure);
        let key = owned(file_key(f.first_commit, &f.path, f.id));
        let side = bucket.side();
        let (parent, (col, row)) =
            self.find_pos(parent, (side, side), &key, None, Search::Bitmap, grow, rep)?;
        rep.touch(f.id, None);
        self.occ_mut(parent).set(plot_rect(col, row, bucket), true);
        self.insert_kid(parent, key, true);
        self.plots.insert(
            f.id,
            PlotRec {
                node: f.id,
                parent,
                col,
                row,
                bucket,
            },
        );
        self.meta.insert(
            f.id,
            FileMeta {
                first_commit: f.first_commit,
                path: f.path,
                measure: f.measure,
            },
        );
        Ok(())
    }

    /// Rule 2. Returns the plot that was removed.
    pub(crate) fn remove(&mut self, id: NodeId, rep: &mut Rep) -> Result<PlotRec, ChangeError> {
        let p = *self.plots.get(&id).ok_or(ChangeError::UnknownFile(id))?;
        self.touch(rep, id);
        let key = self.file_key_of(id);
        self.occ_mut(p.parent)
            .set(plot_rect(p.col, p.row, p.bucket), false);
        self.remove_kid(p.parent, &key);
        self.plots.remove(&id);
        self.meta.remove(&id);
        self.unhold(p.parent, id);
        rep.freed.insert(p.parent);
        Ok(p)
    }

    /// Marks file `id` in rectangle `cid` as held below its size.
    pub(crate) fn hold(&mut self, cid: NodeId, id: NodeId) {
        self.held.entry(cid).or_default().insert(id);
    }

    /// Clears the mark; returns whether the file was held.
    pub(crate) fn unhold(&mut self, cid: NodeId, id: NodeId) -> bool {
        let Some(set) = self.held.get_mut(&cid) else {
            return false;
        };
        let was = set.remove(&id);
        if set.is_empty() {
            self.held.remove(&cid);
        }
        was
    }

    /// Rule 3. With `grow`, rule 4 makes room when there is none. Under
    /// [`Rule3::Hold`] a file that cannot grow in place keeps its plot and
    /// bucket and is marked held.
    pub(crate) fn measure(
        &mut self,
        id: NodeId,
        m: Measure,
        grow: bool,
        rep: &mut Rep,
    ) -> Result<(), ChangeError> {
        let p = *self.plots.get(&id).ok_or(ChangeError::UnknownFile(id))?;
        let nb = Bucket::next(Some(p.bucket), m);
        let cid = p.parent;
        if nb == p.bucket {
            self.meta.get_mut(&id).expect("meta exists").measure = m;
            self.unhold(cid, id);
            return Ok(());
        }
        let old = plot_rect(p.col, p.row, p.bucket);
        let in_place = plot_rect(p.col, p.row, nb);
        self.touch(rep, id);
        let occ = self.occ_mut(cid);
        occ.set(old, false);
        // Shrinking always fits; growing fits when the strip east and south
        // is free and inside the container.
        let (to, (col, row)) = if occ.fits(in_place) {
            (cid, (p.col, p.row))
        } else if let Some(pos) = self.nudge_pos(cid, &p, nb) {
            (cid, pos)
        } else if self.rule3 == Rule3::Hold && nb > p.bucket {
            // Rule 3: a file that cannot grow in place keeps its plot and
            // its footprint.
            self.occ_mut(cid).set(old, true);
            self.meta.get_mut(&id).expect("meta exists").measure = m;
            self.hold(cid, id);
            return Ok(());
        } else {
            let key = self.file_key_of(id);
            let side = nb.side();
            match self.find_pos(cid, (side, side), &key, Some(id), Search::Bitmap, grow, rep) {
                Ok(found) => found,
                Err(e) => {
                    // Without growth nothing else has moved.
                    self.occ_mut(cid).set(old, true);
                    return Err(e);
                }
            }
        };
        self.occ_mut(to).set(plot_rect(col, row, nb), true);
        if to != cid {
            // Only an annex rule places a file in another rectangle of its
            // container.
            let key = self.file_key_of(id);
            self.remove_kid(cid, &key);
            self.insert_kid(to, key, true);
        }
        if nb < p.bucket || (to, col, row) != (cid, p.col, p.row) {
            rep.freed.insert(cid);
        }
        self.unhold(cid, id);
        self.meta.get_mut(&id).expect("meta exists").measure = m;
        let rec = self.plots.get_mut(&id).expect("plot exists");
        rec.parent = to;
        rec.col = col;
        rec.row = row;
        rec.bucket = nb;
        Ok(())
    }

    /// Rule 5. With `grow`, rule 4 makes room when there is none.
    pub(crate) fn rename(
        &mut self,
        id: NodeId,
        new_path: Vec<u8>,
        new_parent: NodeId,
        grow: bool,
        rep: &mut Rep,
    ) -> Result<(), ChangeError> {
        let from = self
            .plots
            .get(&id)
            .ok_or(ChangeError::UnknownFile(id))?
            .parent;
        if !self.is_tree_container(new_parent) {
            return Err(ChangeError::UnknownContainer(new_parent));
        }
        let old_key = self.file_key_of(id);
        let first_commit = self.meta[&id].first_commit;
        let new_key = owned(file_key(first_commit, &new_path, id));
        if self.owner(new_parent) == self.owner(from) {
            self.remove_kid(from, &old_key);
            self.insert_kid(from, new_key, true);
            self.meta.get_mut(&id).expect("meta exists").path = new_path;
            return Ok(());
        }
        // A deletion and a new file, keeping the bucket. Find the new place
        // first so a failure changes nothing.
        let side = self.plots[&id].bucket.side();
        self.touch(rep, id);
        let (new_parent, (col, row)) = self.find_pos(
            new_parent,
            (side, side),
            &new_key,
            None,
            Search::Bitmap,
            grow,
            rep,
        )?;
        // Rule 4 may have shifted the old plot: read it again.
        let p = self.plots[&id];
        self.occ_mut(from)
            .set(plot_rect(p.col, p.row, p.bucket), false);
        self.remove_kid(from, &old_key);
        self.occ_mut(new_parent)
            .set(plot_rect(col, row, p.bucket), true);
        self.insert_kid(new_parent, new_key, true);
        rep.freed.insert(from);
        if self.unhold(from, id) {
            // It keeps its bucket (rule 5); it grows if its new place lets it.
            self.hold(new_parent, id);
            rep.freed.insert(new_parent);
        }
        let rec = self.plots.get_mut(&id).expect("plot exists");
        rec.parent = new_parent;
        rec.col = col;
        rec.row = row;
        self.meta.get_mut(&id).expect("meta exists").path = new_path;
        Ok(())
    }

    /// A container of the tree (not an annex): what a change may name as a
    /// parent.
    pub(crate) fn is_tree_container(&self, id: NodeId) -> bool {
        self.conts.contains_key(&id) && !self.annex_of.contains_key(&id)
    }

    pub(crate) fn occ_mut(&mut self, cid: NodeId) -> &mut ContainerOcc {
        &mut self.conts.get_mut(&cid).expect("container exists").occ
    }

    /// Checks that the occupancy grids match the plots and containers.
    #[cfg(test)]
    pub(crate) fn occupancy_matches(&self) -> bool {
        let mut fresh: BTreeMap<NodeId, ContainerOcc> = self
            .conts
            .iter()
            .map(|(&id, c)| (id, ContainerOcc::new(inner_of(&c.rec))))
            .collect();
        for c in self.conts.values() {
            if let Some(o) = c.rec.parent.and_then(|p| fresh.get_mut(&p)) {
                o.set(c.rec.rect, true);
            }
        }
        for p in self.plots.values() {
            fresh
                .get_mut(&p.parent)
                .expect("parent exists")
                .set(plot_rect(p.col, p.row, p.bucket), true);
        }
        fresh
            .iter()
            .all(|(id, o)| o.same_cells(&self.conts[id].occ))
    }
}

/// The area children may use: the root has no border (SDD 4.3 step 4 and the
/// survey's assumption), every other container a one-cell border.
pub(crate) fn inner_of(c: &ContainerRec) -> Rect {
    if c.parent.is_none() {
        c.rect
    } else {
        c.rect.inner()
    }
}

pub(crate) fn plot_rect(col: u32, row: u32, b: Bucket) -> Rect {
    Rect {
        col,
        row,
        w: b.side(),
        h: b.side(),
    }
}

/// One bit per cell of a container's inner rectangle, in rows of `stride`
/// `u64` words, with a free count per row. Bits past the inner width are
/// always clear, so a container can widen without touching them.
#[derive(Clone, Debug)]
pub(crate) struct ContainerOcc {
    pub(crate) inner: Rect,
    words: usize,
    bits: Vec<u64>,
    pub(crate) free: Vec<u32>,
}

/// The words of a row covering columns `x..x + n`, with their masks.
fn row_parts(x: u32, n: u32) -> impl Iterator<Item = (usize, u64)> {
    let end = u64::from(x) + u64::from(n);
    let mut cur = u64::from(x);
    std::iter::from_fn(move || {
        if cur >= end {
            return None;
        }
        let word = cur / 64;
        let lo = cur % 64;
        let hi = (end - word * 64).min(64);
        let len = hi - lo;
        let mask = if len == 64 {
            u64::MAX
        } else {
            ((1u64 << len) - 1) << lo
        };
        cur = (word + 1) * 64;
        Some((word as usize, mask))
    })
}

impl ContainerOcc {
    pub(crate) fn new(inner: Rect) -> Self {
        let words = (inner.w as usize).div_ceil(64);
        ContainerOcc {
            inner,
            words,
            bits: vec![0; words * inner.h as usize],
            free: vec![inner.w; inner.h as usize],
        }
    }

    /// Is the absolute rectangle inside and entirely free?
    pub(crate) fn fits(&self, r: Rect) -> bool {
        self.inner.contains(r)
            && self.free_local(r.col - self.inner.col, r.row - self.inner.row, r.w, r.h)
    }

    pub(crate) fn free_local(&self, x: u32, y: u32, w: u32, h: u32) -> bool {
        (y..y + h).all(|row| {
            let base = row as usize * self.words;
            row_parts(x, w).all(|(i, m)| self.bits[base + i] & m == 0)
        })
    }

    /// Is the local cell free?
    pub(crate) fn is_free(&self, x: u32, y: u32) -> bool {
        self.bits[y as usize * self.words + x as usize / 64] & (1u64 << (x % 64)) == 0
    }

    /// Same occupied cells and same inner rectangle (the stride may differ).
    #[cfg(test)]
    pub(crate) fn same_cells(&self, o: &ContainerOcc) -> bool {
        self.inner == o.inner
            && self.free == o.free
            && (0..self.inner.h)
                .all(|y| (0..self.inner.w).all(|x| self.is_free(x, y) == o.is_free(x, y)))
    }

    /// Sets or clears an absolute rectangle that lies inside. Callers keep
    /// the grid consistent: they set only free cells and clear only set ones.
    pub(crate) fn set(&mut self, r: Rect, on: bool) {
        debug_assert!(self.inner.contains(r));
        let (x, y) = (r.col - self.inner.col, r.row - self.inner.row);
        for row in y..y + r.h {
            let base = row as usize * self.words;
            for (i, m) in row_parts(x, r.w) {
                if on {
                    debug_assert_eq!(self.bits[base + i] & m, 0);
                    self.bits[base + i] |= m;
                } else {
                    debug_assert_eq!(self.bits[base + i] & m, m);
                    self.bits[base + i] &= !m;
                }
            }
            let f = &mut self.free[row as usize];
            *f = if on { *f - r.w } else { *f + r.w };
        }
    }

    /// Moves the inner rectangle to `inner`, which is at least as wide and
    /// as tall: the cells keep their place relative to the north-west
    /// corner, and the new cells east and south are free.
    pub(crate) fn reshape(&mut self, inner: Rect) {
        let old = self.inner;
        debug_assert!(inner.w >= old.w && inner.h >= old.h);
        let need = (inner.w as usize).div_ceil(64);
        if need > self.words {
            // Leave room to widen again without copying (the city grows
            // east one step at a time).
            let words = need.max(2 * self.words);
            let mut bits = vec![0; words * old.h as usize];
            for y in 0..old.h as usize {
                bits[y * words..y * words + self.words]
                    .copy_from_slice(&self.bits[y * self.words..(y + 1) * self.words]);
            }
            self.bits = bits;
            self.words = words;
        }
        let dw = inner.w - old.w;
        for f in &mut self.free {
            *f += dw;
        }
        self.free.resize(inner.h as usize, inner.w);
        self.bits.resize(self.words * inner.h as usize, 0);
        self.inner = inner;
    }

    /// Places a child while building, checking the invariants.
    pub(crate) fn place(&mut self, id: NodeId, r: Rect) -> Result<(), BuildError> {
        if !self.inner.contains(r) {
            return Err(BuildError::OutOfBounds(id));
        }
        if !self.fits(r) {
            return Err(BuildError::Overlap(id));
        }
        self.set(r, true);
        Ok(())
    }

    /// Rule 1: the free position for a `side` square whose doubled centre is
    /// closest to the doubled `anchor`, ties to the smallest row, then the
    /// smallest column. Absolute (column, row).
    pub(crate) fn nearest(&self, side: u32, anchor: (i64, i64)) -> Option<(u32, u32)> {
        let Rect { col, row, w, h } = self.inner;
        if side > w || side > h {
            return None;
        }
        let side64 = i64::from(side);
        // Best so far: (squared distance, local x, local y).
        let mut best: Option<(i128, u32, u32)> = None;
        for y in 0..=h - side {
            let dy = i128::from(2 * i64::from(row + y) + side64 - anchor.1);
            let dy2 = dy * dy;
            if let Some((b, _, _)) = best
                && dy2 > b
            {
                if dy > 0 {
                    break; // Every later row is further south.
                }
                continue;
            }
            if (y..y + side).any(|r| self.free[r as usize] < side) {
                continue;
            }
            for x in 0..=w - side {
                let dx = i128::from(2 * i64::from(col + x) + side64 - anchor.0);
                let d2 = dx * dx + dy2;
                if let Some((b, _, _)) = best
                    && d2 >= b
                {
                    if dx > 0 {
                        break; // Every later column is further east.
                    }
                    continue;
                }
                // Rows go north to south and columns west to east, so the
                // first position at a distance is already the north-west one.
                if self.free_local(x, y, side, side) {
                    best = Some((d2, x, y));
                }
            }
        }
        best.map(|(_, x, y)| (col + x, row + y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ContainerKind;

    const MODULE: NodeId = NodeId(2);

    fn file(id: u64, t: i64, lines: u32) -> FileIn {
        FileIn {
            id: NodeId(id),
            measure: Measure::Lines(lines),
            first_commit: t,
            path: format!("m/f{id:04}").into_bytes(),
        }
    }

    /// One module with an inner rectangle of `w` by `h` and plots at the
    /// given (id, col, row, bucket), absolute. The module's rect starts at
    /// (0, 0), so inner cells start at (1, 1). File `id` has first commit
    /// `id`.
    fn module(w: u32, h: u32, plots: &[(u64, u32, u32, u8)]) -> LiveLayout {
        let rect = Rect {
            col: 0,
            row: 0,
            w: w + 2,
            h: h + 2,
        };
        let root = ContainerRec {
            node: NodeId(1),
            kind: ContainerKind::City,
            parent: None,
            rect,
        };
        let m = ContainerRec {
            node: MODULE,
            kind: ContainerKind::Module,
            parent: Some(NodeId(1)),
            rect,
        };
        let recs: Vec<PlotRec> = plots
            .iter()
            .map(|&(id, col, row, b)| PlotRec {
                node: NodeId(id),
                parent: MODULE,
                col,
                row,
                bucket: Bucket(b),
            })
            .collect();
        let files = plots
            .iter()
            .map(|&(id, ..)| file(id, id as i64, 1))
            .collect();
        let tree = ContainerIn {
            id: NodeId(1),
            kind: ContainerKind::City,
            role: crate::model::Role::Library,
            pinned_order: None,
            first_commit: 0,
            path: Vec::new(),
            children: vec![ContainerIn {
                id: MODULE,
                kind: ContainerKind::Module,
                role: crate::model::Role::Library,
                pinned_order: None,
                first_commit: 0,
                path: b"m".to_vec(),
                children: Vec::new(),
                files,
            }],
            files: Vec::new(),
        };
        let layout = Layout::new((w + 2, h + 2), vec![root, m], recs);
        LiveLayout::from_layout(layout, &tree).expect("valid layout")
    }

    /// The module's inner grid drawn as rows of `.` (free) and `#` (taken).
    fn draw(l: &LiveLayout) -> Vec<String> {
        let o = &l.conts[&MODULE].occ;
        (0..o.inner.h)
            .map(|y| {
                (0..o.inner.w)
                    .map(|x| if o.free_local(x, y, 1, 1) { '.' } else { '#' })
                    .collect()
            })
            .collect()
    }

    fn place(l: &LiveLayout, id: u64) -> Place {
        let p = l.plot(NodeId(id)).unwrap();
        (p.col, p.row, p.bucket)
    }

    #[test]
    fn row_parts_cover_word_boundaries() {
        let v: Vec<_> = row_parts(60, 8).collect();
        assert_eq!(v, vec![(0, 0xF << 60), (1, 0xF)]);
        let v: Vec<_> = row_parts(0, 64).collect();
        assert_eq!(v, vec![(0, u64::MAX)]);
        let v: Vec<_> = row_parts(64, 130).collect();
        assert_eq!(v, vec![(1, u64::MAX), (2, u64::MAX), (3, 0b11)]);
    }

    #[test]
    fn occupancy_fills_and_counts() {
        let l = module(70, 3, &[(10, 1, 1, 0), (11, 63, 2, 1)]);
        let o = &l.conts[&MODULE].occ;
        assert_eq!(o.free, vec![69, 68, 68]);
        assert!(!o.free_local(0, 0, 1, 1));
        assert!(!o.free_local(62, 1, 2, 2));
        assert!(o.free_local(64, 1, 6, 2));
        assert_eq!(l.free_cells(MODULE), Some(205));
    }

    #[test]
    fn rule1_first_file_goes_north_west() {
        let mut l = module(4, 3, &[]);
        let r = l.apply_file(Change::Add(file(10, 10, 30), MODULE)).unwrap();
        assert_eq!(r[0].to, Some((1, 1, Bucket(1))));
        assert_eq!(draw(&l), ["##..", "##..", "...."]);
    }

    #[test]
    fn rule1_closest_to_previous_sibling() {
        // Sibling 10 sits in the middle; 12 is later in the order. A new file
        // 11 (between them) goes next to 10, not next to 12.
        let mut l = module(7, 5, &[(10, 3, 3, 0), (12, 7, 5, 0)]);
        l.apply_file(Change::Add(file(11, 11, 1), MODULE)).unwrap();
        // Four cells touch 10 at distance 2 (doubled): north wins.
        assert_eq!(place(&l, 11), (3, 2, Bucket(0)));
        assert_eq!(
            draw(&l),
            [".......", "..#....", "..#....", ".......", "......#"]
        );
    }

    #[test]
    fn rule1_ties_go_north_then_west() {
        // Anchor 10 at (3,3) with (3,2) north of it taken: west (2,3), east
        // (4,3) and south (3,4) tie. West and east are further north than
        // south; west has the smaller column.
        let mut l = module(5, 5, &[(10, 3, 3, 0), (9, 3, 2, 0)]);
        l.apply_file(Change::Add(file(11, 11, 1), MODULE)).unwrap();
        assert_eq!(place(&l, 11), (2, 3, Bucket(0)));
    }

    #[test]
    fn rule1_distance_is_between_centres() {
        // A 2x2 next to a 1x1 anchor at (1,1): centres decide, so (2,1)
        // (doubled centre distance (6-3, 4-3)) beats (1,2).
        let mut l = module(4, 4, &[(10, 1, 1, 0)]);
        l.apply_file(Change::Add(file(11, 11, 30), MODULE)).unwrap();
        // (2,1): dx 3, dy 1 -> 10. (1,2): dx 1, dy 3 -> 10. Tie: north wins.
        assert_eq!(place(&l, 11), (2, 1, Bucket(1)));
    }

    #[test]
    fn rule1_adding_moves_nothing_else() {
        let mut l = module(6, 6, &[(10, 1, 1, 1), (11, 3, 1, 0), (12, 1, 3, 2)]);
        let before = l.layout();
        let r = l.apply_file(Change::Add(file(13, 13, 60), MODULE)).unwrap();
        assert_eq!(r.len(), 1);
        for p in &before.plots {
            assert_eq!(l.plot(p.node), Some(p));
        }
        assert!(l.occupancy_matches());
    }

    #[test]
    fn rule1_no_room_changes_nothing() {
        let mut l = module(2, 2, &[(10, 1, 1, 0)]);
        let before = l.layout();
        let e = l.apply_file(Change::Add(file(11, 11, 30), MODULE));
        assert_eq!(e, Err(ChangeError::NoRoom { container: MODULE }));
        assert_eq!(l.layout(), before);
        assert!(l.occupancy_matches());
    }

    #[test]
    fn a_file_cannot_take_a_container_id() {
        let mut l = module(3, 3, &[]);
        let before = l.layout();
        assert_eq!(
            l.apply_file(Change::Add(file(2, 0, 1), MODULE)),
            Err(ChangeError::DuplicateFile(MODULE))
        );
        assert_eq!(l.layout(), before);
    }

    #[test]
    fn rule2_delete_frees_the_plot() {
        let mut l = module(3, 2, &[(10, 1, 1, 1), (11, 3, 1, 0)]);
        let r = l.apply_file(Change::Remove(NodeId(10))).unwrap();
        assert_eq!(r[0].from, Some((1, 1, Bucket(1))));
        assert_eq!(r[0].to, None);
        assert_eq!(draw(&l), ["..#", "..."]);
        assert_eq!(place(&l, 11), (3, 1, Bucket(0)));
        assert_eq!(
            l.apply_file(Change::Remove(NodeId(10))),
            Err(ChangeError::UnknownFile(NodeId(10)))
        );
    }

    #[test]
    fn rule3_grows_in_place_when_east_and_south_are_free() {
        let mut l = module(4, 4, &[(10, 2, 2, 0), (11, 1, 1, 0)]);
        let r = l
            .apply_file(Change::Measure(NodeId(10), Measure::Lines(100)))
            .unwrap();
        assert_eq!(r[0].from, Some((2, 2, Bucket(0))));
        assert_eq!(r[0].to, Some((2, 2, Bucket(2))));
        assert_eq!(draw(&l), ["#...", ".###", ".###", ".###"]);
        assert_eq!(place(&l, 11), (1, 1, Bucket(0)));
    }

    #[test]
    fn rule3_shrinks_in_place() {
        let mut l = module(4, 4, &[(10, 1, 1, 3)]);
        l.apply_file(Change::Measure(NodeId(10), Measure::Lines(1)))
            .unwrap();
        assert_eq!(place(&l, 10), (1, 1, Bucket(0)));
        assert_eq!(draw(&l), ["#...", "....", "....", "...."]);
    }

    #[test]
    fn rule3_blocked_growth_holds_the_footprint() {
        // Rewritten for decision 0030 (was rule3_blocked_growth_moves_only_
        // that_file): 10 at (1,1) cannot grow, 11 is east of it. It keeps
        // its plot and its bucket, and is held.
        let mut l = module(4, 3, &[(10, 1, 1, 0), (11, 2, 1, 0)]);
        let r = l
            .apply_file(Change::Measure(NodeId(10), Measure::Lines(40)))
            .unwrap();
        assert!(r.is_empty());
        assert_eq!(place(&l, 10), (1, 1, Bucket(0)));
        assert!(l.is_held(NodeId(10)));
        assert_eq!(l.held_count(), 1);
        assert_eq!(draw(&l), ["##..", "....", "...."]);
        // Deleting 11 frees the cells east of 10: it grows in place now.
        let r = l.apply_file(Change::Remove(NodeId(11))).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].to, Some((1, 1, Bucket(1))));
        assert_eq!(r[1].to, None);
        assert!(!l.is_held(NodeId(10)));
        assert_eq!(draw(&l), ["##..", "##..", "...."]);
        assert!(l.occupancy_matches());
    }

    #[test]
    fn rule3_growth_past_the_edge_holds() {
        // Rewritten for decision 0030 (was rule3_growth_past_the_edge_moves).
        let mut l = module(3, 3, &[(10, 3, 1, 0)]);
        l.apply_file(Change::Measure(NodeId(10), Measure::Lines(40)))
            .unwrap();
        assert_eq!(place(&l, 10), (3, 1, Bucket(0)));
        assert!(l.is_held(NodeId(10)));
        // Shrinking back below the boundary clears the hold.
        l.apply_file(Change::Measure(NodeId(10), Measure::Lines(20)))
            .unwrap();
        assert!(!l.is_held(NodeId(10)));
        assert_eq!(place(&l, 10), (3, 1, Bucket(0)));
    }

    #[test]
    fn research_rule3_blocked_growth_moves_only_that_file() {
        // The rule before decision 0030, kept selectable for the spike.
        let mut l = module(4, 3, &[(10, 1, 1, 0), (11, 2, 1, 0)]);
        l.set_rule3(Rule3::Sdd);
        let r = l
            .apply_file(Change::Measure(NodeId(10), Measure::Lines(40)))
            .unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].to, Some((1, 2, Bucket(1))));
        assert_eq!(place(&l, 11), (2, 1, Bucket(0)));
        assert_eq!(draw(&l), [".#..", "##..", "##.."]);
        assert!(l.occupancy_matches());
    }

    #[test]
    fn research_rule3_growth_past_the_edge_moves() {
        let mut l = module(3, 3, &[(10, 3, 1, 0)]);
        l.set_rule3(Rule3::Sdd);
        l.apply_file(Change::Measure(NodeId(10), Measure::Lines(40)))
            .unwrap();
        assert_eq!(place(&l, 10), (1, 1, Bucket(1)));
    }

    #[test]
    fn rule3_hysteresis_keeps_the_bucket() {
        let mut l = module(3, 3, &[(10, 1, 1, 0)]);
        // 28 lines is past 25 but not by 15%.
        let r = l
            .apply_file(Change::Measure(NodeId(10), Measure::Lines(28)))
            .unwrap();
        assert!(r.is_empty());
        assert_eq!(place(&l, 10), (1, 1, Bucket(0)));
    }

    #[test]
    fn rule3_hold_needs_no_room() {
        // Rewritten for decision 0030 (was rule3_no_room_changes_nothing,
        // now research_rule3_no_room_changes_nothing): a held file needs
        // no room, so there is no error.
        let mut l = module(2, 2, &[(10, 1, 1, 0), (11, 2, 1, 0)]);
        let before = l.layout();
        let r = l.apply_file(Change::Measure(NodeId(10), Measure::Lines(40)));
        assert_eq!(r, Ok(Vec::new()));
        assert_eq!(l.layout(), before);
        assert!(l.is_held(NodeId(10)));
        assert!(l.occupancy_matches());
    }

    #[test]
    fn research_rule3_no_room_changes_nothing() {
        let mut l = module(2, 2, &[(10, 1, 1, 0), (11, 2, 1, 0)]);
        l.set_rule3(Rule3::Sdd);
        let before = l.layout();
        let e = l.apply_file(Change::Measure(NodeId(10), Measure::Lines(40)));
        assert_eq!(e, Err(ChangeError::NoRoom { container: MODULE }));
        assert_eq!(l.layout(), before);
        assert!(l.occupancy_matches());
    }

    #[test]
    fn rule5_rename_keeps_the_plot_and_updates_order() {
        // 11 (commit 11) at the north-west, 10 (commit 10) at the far corner.
        let mut l = module(5, 5, &[(10, 5, 5, 0), (11, 1, 1, 0)]);
        let r = l
            .apply_file(Change::Rename {
                id: NodeId(10),
                new_path: b"m/zzzzz".to_vec(),
                new_parent: MODULE,
            })
            .unwrap();
        assert!(r.is_empty());
        assert_eq!(place(&l, 10), (5, 5, Bucket(0)));
        // A new file with commit 10 and path "m/zzzz" now sorts before 10
        // (path breaks the tie), so it has no earlier sibling and goes to
        // the north-west corner. With the old path "m/f0010" it would have
        // anchored on 10 and gone to (5, 4).
        let mut f = file(12, 10, 1);
        f.path = b"m/zzzz".to_vec();
        l.apply_file(Change::Add(f, MODULE)).unwrap();
        assert_eq!(place(&l, 12), (2, 1, Bucket(0)));
    }
}
