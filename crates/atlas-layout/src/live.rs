//! The rules for change of SDD 4.3 for files: a [`LiveLayout`] that applies
//! one file change at a time and moves as little as possible.
//!
//! - Rule 1, a new file: the free position that fits it and lies closest to
//!   the previous sibling in step 1 order.
//! - Rule 2, a deleted file frees its plot.
//! - Rule 3, a bucket change: grow in place when the cells east and south are
//!   free, always shrink in place, otherwise move by rule 1.
//! - Rule 5, a rename inside one container keeps the plot; a move to another
//!   container is a deletion and a new file, reported as one [`Moved`].
//!
//! Rule 4 (a container with no room) and batch ordering are #91: here a change
//! that does not fit returns [`ChangeError::NoRoom`] and changes nothing.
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

use std::collections::BTreeMap;
use std::fmt;

use atlas_core::NodeId;

use crate::grid::{Bucket, Rect};
use crate::model::{ContainerIn, ContainerRec, FileIn, Layout, Measure, PlotRec};
use crate::survey::{container_key, file_key};

/// A position and bucket of a plot: column, row, bucket.
pub type Place = (u32, u32, Bucket);

/// One file change.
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
}

/// One entry of the change report: where a file was and where it is now.
/// `from` is `None` for a new file, `to` is `None` for a deleted one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moved {
    pub node: NodeId,
    pub from: Option<Place>,
    pub to: Option<Place>,
}

/// Why a change was not applied. The layout is unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeError {
    /// The container has no free position where the file fits (rule 4, #91).
    NoRoom { container: NodeId },
    /// No container with this id.
    UnknownContainer(NodeId),
    /// No file with this id.
    UnknownFile(NodeId),
    /// A file with this id is already placed.
    DuplicateFile(NodeId),
}

impl fmt::Display for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChangeError::NoRoom { container } => write!(f, "no room in container {container:?}"),
            ChangeError::UnknownContainer(id) => write!(f, "unknown container {id:?}"),
            ChangeError::UnknownFile(id) => write!(f, "unknown file {id:?}"),
            ChangeError::DuplicateFile(id) => write!(f, "file {id:?} is already placed"),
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
        };
        write!(f, "{what}: {id:?}")
    }
}

impl std::error::Error for BuildError {}

/// Owned step 1 key: pin, role, first commit, path, id.
type Key = ((u8, u32), u8, i64, Vec<u8>, NodeId);

fn owned(k: crate::survey::Key<'_>) -> Key {
    (k.0, k.1, k.2, k.3.to_vec(), k.4)
}

/// A child of a container in step 1 order.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Kid {
    key: Key,
    file: bool,
}

/// What a file needs for its order key.
#[derive(Clone, Debug, PartialEq, Eq)]
struct FileMeta {
    first_commit: i64,
    path: Vec<u8>,
}

/// A layout that applies file changes by the rules for change.
#[derive(Clone, Debug)]
pub struct LiveLayout {
    extent: (u32, u32),
    /// Sorted by node id; fixed in this story.
    containers: Vec<ContainerRec>,
    plots: BTreeMap<NodeId, PlotRec>,
    meta: BTreeMap<NodeId, FileMeta>,
    /// Per container index: occupancy of its inner rectangle.
    occ: Vec<ContainerOcc>,
    /// Per container index: children sorted by step 1 key.
    kids: Vec<Vec<Kid>>,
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
            mut containers,
            plots: plot_vec,
        } = layout;
        containers.sort_by_key(|c| c.node);
        if let Some(w) = containers.windows(2).find(|w| w[0].node == w[1].node) {
            return Err(BuildError::Duplicate(w[0].node));
        }
        let mut plots = BTreeMap::new();
        for p in plot_vec {
            if plots.insert(p.node, p).is_some() {
                return Err(BuildError::Duplicate(p.node));
            }
        }

        let index = |id: NodeId| containers.binary_search_by_key(&id, |c| c.node).ok();
        let mut kids: Vec<Vec<Kid>> = vec![Vec::new(); containers.len()];
        let mut seen = vec![false; containers.len()];
        let mut meta = BTreeMap::new();
        let mut stack: Vec<(&ContainerIn, Option<NodeId>)> = vec![(tree, None)];
        while let Some((c, parent)) = stack.pop() {
            let ci = index(c.id).ok_or(BuildError::MissingContainer(c.id))?;
            if std::mem::replace(&mut seen[ci], true) {
                return Err(BuildError::Duplicate(c.id));
            }
            if containers[ci].parent != parent {
                return Err(BuildError::WrongParent(c.id));
            }
            for sub in &c.children {
                kids[ci].push(Kid {
                    key: owned(container_key(sub)),
                    file: false,
                });
                stack.push((sub, Some(c.id)));
            }
            for f in &c.files {
                let p = plots.get(&f.id).ok_or(BuildError::MissingPlot(f.id))?;
                if p.parent != c.id {
                    return Err(BuildError::WrongParent(f.id));
                }
                let m = FileMeta {
                    first_commit: f.first_commit,
                    path: f.path.clone(),
                };
                if meta.insert(f.id, m).is_some() {
                    return Err(BuildError::Duplicate(f.id));
                }
                kids[ci].push(Kid {
                    key: owned(file_key(f.first_commit, &f.path, f.id)),
                    file: true,
                });
            }
        }
        if let Some(i) = seen.iter().position(|&s| !s) {
            return Err(BuildError::NotInTree(containers[i].node));
        }
        if let Some(id) = plots.keys().find(|id| index(**id).is_some()) {
            return Err(BuildError::Duplicate(*id));
        }
        if let Some(root) = containers.iter().find(|c| c.parent.is_none()) {
            let whole = Rect {
                col: 0,
                row: 0,
                w: extent.0,
                h: extent.1,
            };
            if !whole.contains(root.rect) {
                return Err(BuildError::OutOfBounds(root.node));
            }
        }
        if let Some(id) = plots.keys().find(|id| !meta.contains_key(id)) {
            return Err(BuildError::NotInTree(*id));
        }
        for k in &mut kids {
            k.sort_unstable_by(|a, b| a.key.cmp(&b.key));
        }

        let mut occ: Vec<ContainerOcc> = containers
            .iter()
            .map(|c| ContainerOcc::new(inner_of(c)))
            .collect();
        for c in &containers {
            let Some(parent) = c.parent else { continue };
            let pi = index(parent).ok_or(BuildError::WrongParent(c.node))?;
            occ[pi].place(c.node, c.rect)?;
        }
        for p in plots.values() {
            let pi = index(p.parent).ok_or(BuildError::WrongParent(p.node))?;
            occ[pi].place(p.node, plot_rect(p.col, p.row, p.bucket))?;
        }

        Ok(LiveLayout {
            extent,
            containers,
            plots,
            meta,
            occ,
            kids,
        })
    }

    /// The current layout, sorted by node id.
    #[must_use]
    pub fn layout(&self) -> Layout {
        Layout {
            extent: self.extent,
            containers: self.containers.clone(),
            plots: self.plots.values().copied().collect(),
        }
    }

    /// The plot of a file.
    #[must_use]
    pub fn plot(&self, id: NodeId) -> Option<&PlotRec> {
        self.plots.get(&id)
    }

    /// Number of placed files.
    #[must_use]
    pub fn plot_count(&self) -> usize {
        self.plots.len()
    }

    /// Free cells in a container's inner rectangle.
    #[must_use]
    pub fn free_cells(&self, container: NodeId) -> Option<u64> {
        let ci = self.index(container)?;
        Some(self.occ[ci].free.iter().map(|&f| u64::from(f)).sum())
    }

    /// Applies one file change and reports what moved. On error nothing has
    /// changed.
    pub fn apply_file(&mut self, change: Change) -> Result<Vec<Moved>, ChangeError> {
        match change {
            Change::Add(f, parent) => self.add(f, parent),
            Change::Remove(id) => self.remove(id),
            Change::Measure(id, m) => self.measure(id, m),
            Change::Rename {
                id,
                new_path,
                new_parent,
            } => self.rename(id, new_path, new_parent),
        }
    }

    fn index(&self, id: NodeId) -> Option<usize> {
        self.containers.binary_search_by_key(&id, |c| c.node).ok()
    }

    /// Doubled centre of the child just before `key` in container `ci`,
    /// skipping `skip`; the doubled north-west inner corner if none.
    fn anchor(&self, ci: usize, key: &Key, skip: Option<NodeId>) -> (i64, i64) {
        let kids = &self.kids[ci];
        let end = kids.partition_point(|k| k.key < *key);
        for k in kids[..end].iter().rev() {
            let id = k.key.4;
            if Some(id) == skip {
                continue;
            }
            let r = if k.file {
                let p = &self.plots[&id];
                plot_rect(p.col, p.row, p.bucket)
            } else {
                self.containers[self.index(id).expect("kid container exists")].rect
            };
            return (
                2 * i64::from(r.col) + i64::from(r.w),
                2 * i64::from(r.row) + i64::from(r.h),
            );
        }
        let inner = self.occ[ci].inner;
        (2 * i64::from(inner.col), 2 * i64::from(inner.row))
    }

    fn file_key_of(&self, id: NodeId) -> Key {
        let m = &self.meta[&id];
        owned(file_key(m.first_commit, &m.path, id))
    }

    fn insert_kid(&mut self, ci: usize, key: Key) {
        let kids = &mut self.kids[ci];
        let i = kids.partition_point(|k| k.key < key);
        kids.insert(i, Kid { key, file: true });
    }

    fn remove_kid(&mut self, ci: usize, key: &Key) {
        let kids = &mut self.kids[ci];
        let i = kids
            .binary_search_by(|k| k.key.cmp(key))
            .expect("file is a kid of its parent");
        kids.remove(i);
    }

    /// Rule 1.
    fn add(&mut self, f: FileIn, parent: NodeId) -> Result<Vec<Moved>, ChangeError> {
        let ci = self
            .index(parent)
            .ok_or(ChangeError::UnknownContainer(parent))?;
        if self.plots.contains_key(&f.id) || self.index(f.id).is_some() {
            return Err(ChangeError::DuplicateFile(f.id));
        }
        let bucket = Bucket::next(None, f.measure);
        let key = owned(file_key(f.first_commit, &f.path, f.id));
        let anchor = self.anchor(ci, &key, None);
        let (col, row) = self.occ[ci]
            .nearest(bucket.side(), anchor)
            .ok_or(ChangeError::NoRoom { container: parent })?;
        self.occ[ci].set(plot_rect(col, row, bucket), true);
        self.insert_kid(ci, key);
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
            },
        );
        Ok(vec![Moved {
            node: f.id,
            from: None,
            to: Some((col, row, bucket)),
        }])
    }

    /// Rule 2.
    fn remove(&mut self, id: NodeId) -> Result<Vec<Moved>, ChangeError> {
        let p = *self.plots.get(&id).ok_or(ChangeError::UnknownFile(id))?;
        let ci = self.index(p.parent).expect("plot parent exists");
        let key = self.file_key_of(id);
        self.occ[ci].set(plot_rect(p.col, p.row, p.bucket), false);
        self.remove_kid(ci, &key);
        self.plots.remove(&id);
        self.meta.remove(&id);
        Ok(vec![Moved {
            node: id,
            from: Some((p.col, p.row, p.bucket)),
            to: None,
        }])
    }

    /// Rule 3.
    fn measure(&mut self, id: NodeId, m: Measure) -> Result<Vec<Moved>, ChangeError> {
        let p = *self.plots.get(&id).ok_or(ChangeError::UnknownFile(id))?;
        let nb = Bucket::next(Some(p.bucket), m);
        if nb == p.bucket {
            return Ok(Vec::new());
        }
        let ci = self.index(p.parent).expect("plot parent exists");
        let old = plot_rect(p.col, p.row, p.bucket);
        let in_place = plot_rect(p.col, p.row, nb);
        let occ = &mut self.occ[ci];
        occ.set(old, false);
        // Shrinking always fits; growing fits when the strip east and south
        // is free and inside the container.
        let (col, row) = if occ.fits(in_place) {
            (p.col, p.row)
        } else {
            let key = self.file_key_of(id);
            let anchor = self.anchor(ci, &key, Some(id));
            match self.occ[ci].nearest(nb.side(), anchor) {
                Some(pos) => pos,
                None => {
                    self.occ[ci].set(old, true);
                    return Err(ChangeError::NoRoom {
                        container: p.parent,
                    });
                }
            }
        };
        self.occ[ci].set(plot_rect(col, row, nb), true);
        let rec = self.plots.get_mut(&id).expect("plot exists");
        rec.col = col;
        rec.row = row;
        rec.bucket = nb;
        Ok(vec![Moved {
            node: id,
            from: Some((p.col, p.row, p.bucket)),
            to: Some((col, row, nb)),
        }])
    }

    /// Rule 5.
    fn rename(
        &mut self,
        id: NodeId,
        new_path: Vec<u8>,
        new_parent: NodeId,
    ) -> Result<Vec<Moved>, ChangeError> {
        let p = *self.plots.get(&id).ok_or(ChangeError::UnknownFile(id))?;
        let to = self
            .index(new_parent)
            .ok_or(ChangeError::UnknownContainer(new_parent))?;
        let from = self.index(p.parent).expect("plot parent exists");
        let old_key = self.file_key_of(id);
        let first_commit = self.meta[&id].first_commit;
        let new_key = owned(file_key(first_commit, &new_path, id));
        if to == from {
            self.remove_kid(from, &old_key);
            self.insert_kid(from, new_key);
            self.meta.get_mut(&id).expect("meta exists").path = new_path;
            return Ok(Vec::new());
        }
        // A deletion and a new file, keeping the bucket. Find the new place
        // first so a failure changes nothing.
        let anchor = self.anchor(to, &new_key, None);
        let (col, row) =
            self.occ[to]
                .nearest(p.bucket.side(), anchor)
                .ok_or(ChangeError::NoRoom {
                    container: new_parent,
                })?;
        self.occ[from].set(plot_rect(p.col, p.row, p.bucket), false);
        self.remove_kid(from, &old_key);
        self.occ[to].set(plot_rect(col, row, p.bucket), true);
        self.insert_kid(to, new_key);
        let rec = self.plots.get_mut(&id).expect("plot exists");
        rec.parent = new_parent;
        rec.col = col;
        rec.row = row;
        self.meta.get_mut(&id).expect("meta exists").path = new_path;
        Ok(vec![Moved {
            node: id,
            from: Some((p.col, p.row, p.bucket)),
            to: Some((col, row, p.bucket)),
        }])
    }

    /// Checks that the occupancy grids match the plots and containers.
    #[cfg(test)]
    fn occupancy_matches(&self) -> bool {
        let mut fresh: Vec<ContainerOcc> = self
            .containers
            .iter()
            .map(|c| ContainerOcc::new(inner_of(c)))
            .collect();
        for c in &self.containers {
            if let Some(pi) = c.parent.and_then(|p| self.index(p)) {
                fresh[pi].set(c.rect, true);
            }
        }
        for p in self.plots.values() {
            let pi = self.index(p.parent).expect("parent exists");
            fresh[pi].set(plot_rect(p.col, p.row, p.bucket), true);
        }
        fresh == self.occ
    }
}

/// The area children may use: the root has no border (SDD 4.3 step 4 and the
/// survey's assumption), every other container a one-cell border.
fn inner_of(c: &ContainerRec) -> Rect {
    if c.parent.is_none() {
        c.rect
    } else {
        c.rect.inner()
    }
}

fn plot_rect(col: u32, row: u32, b: Bucket) -> Rect {
    Rect {
        col,
        row,
        w: b.side(),
        h: b.side(),
    }
}

/// One bit per cell of a container's inner rectangle, in rows of `u64` words,
/// with a free count per row.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ContainerOcc {
    inner: Rect,
    words: usize,
    bits: Vec<u64>,
    free: Vec<u32>,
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
    fn new(inner: Rect) -> Self {
        let words = (inner.w as usize).div_ceil(64);
        ContainerOcc {
            inner,
            words,
            bits: vec![0; words * inner.h as usize],
            free: vec![inner.w; inner.h as usize],
        }
    }

    /// Is the absolute rectangle inside and entirely free?
    fn fits(&self, r: Rect) -> bool {
        self.inner.contains(r)
            && self.free_local(r.col - self.inner.col, r.row - self.inner.row, r.w, r.h)
    }

    fn free_local(&self, x: u32, y: u32, w: u32, h: u32) -> bool {
        (y..y + h).all(|row| {
            let base = row as usize * self.words;
            row_parts(x, w).all(|(i, m)| self.bits[base + i] & m == 0)
        })
    }

    /// Sets or clears an absolute rectangle that lies inside. Callers keep
    /// the grid consistent: they set only free cells and clear only set ones.
    fn set(&mut self, r: Rect, on: bool) {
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

    /// Places a child while building, checking the invariants.
    fn place(&mut self, id: NodeId, r: Rect) -> Result<(), BuildError> {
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
    fn nearest(&self, side: u32, anchor: (i64, i64)) -> Option<(u32, u32)> {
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
        let o = &l.occ[l.index(MODULE).unwrap()];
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
        let o = &l.occ[l.index(MODULE).unwrap()];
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
    fn rule3_blocked_growth_moves_only_that_file() {
        // 10 at (1,1) cannot grow: 11 is east of it. It moves by rule 1
        // (no earlier sibling: anchor the north-west corner).
        let mut l = module(4, 3, &[(10, 1, 1, 0), (11, 2, 1, 0)]);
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
    fn rule3_growth_past_the_edge_moves() {
        let mut l = module(3, 3, &[(10, 3, 1, 0)]);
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
    fn rule3_no_room_changes_nothing() {
        let mut l = module(2, 2, &[(10, 1, 1, 0), (11, 2, 1, 0)]);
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
