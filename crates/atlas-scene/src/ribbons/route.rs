//! Routing along the containment tree (SDD 6.3): a ribbon goes up from one
//! end through the shared exit of each container to the common container,
//! then down through the exits on the other side to the other end.
//!
//! All coordinates are computed in half cells as integers and converted to
//! cells at the end, which is exact in `f32` for any city under 2^23 cells.

use atlas_layout::{City, NONE, Rect};

use super::{ContainerLevel, ContainerRef, MAX_CONTROLS, split_key};

/// The containment tree of a city, read for routing and lifting.
pub(super) struct Tree<'a> {
    city: &'a City,
}

impl<'a> Tree<'a> {
    pub(super) fn new(city: &'a City) -> Tree<'a> {
        Tree { city }
    }

    fn rect(&self, c: ContainerRef) -> Rect {
        let i = c.index() as usize;
        match c.level() {
            ContainerLevel::Region => self.city.regions[i].rect,
            ContainerLevel::District => self.city.districts[i].rect,
            ContainerLevel::Module => self.city.modules[i].rect,
        }
    }

    /// The parent container, or `None` at the top (the city itself).
    pub(super) fn parent(&self, c: ContainerRef) -> Option<ContainerRef> {
        let i = c.index() as usize;
        let (p, level, len) = match c.level() {
            ContainerLevel::Region => return None,
            ContainerLevel::District => (
                self.city.districts.get(i)?.parent,
                ContainerLevel::Region,
                self.city.regions.len(),
            ),
            ContainerLevel::Module => (
                self.city.modules.get(i)?.parent,
                ContainerLevel::District,
                self.city.districts.len(),
            ),
        };
        (p != NONE && (p as usize) < len).then(|| ContainerRef::new(level, p))
    }

    /// `c` or its ancestor at `level`, if it has one.
    pub(super) fn ancestor_at(
        &self,
        mut c: ContainerRef,
        level: ContainerLevel,
    ) -> Option<ContainerRef> {
        while c.level() > level {
            c = self.parent(c)?;
        }
        (c.level() == level).then_some(c)
    }

    /// The pair one step up: the deeper end (both, at equal depth) replaced
    /// by its parent. `None` when an end has no parent, or when the ends
    /// meet (one contains the other).
    pub(super) fn lift_pair(&self, key: u64) -> Option<u64> {
        let (a, b) = split_key(key);
        let (a, b) = match a.level().cmp(&b.level()) {
            std::cmp::Ordering::Greater => (self.parent(a)?, b),
            std::cmp::Ordering::Less => (a, self.parent(b)?),
            std::cmp::Ordering::Equal => (self.parent(a)?, self.parent(b)?),
        };
        if self.ancestor_at(a, b.level()) == Some(b) || self.ancestor_at(b, a.level()) == Some(a) {
            return None;
        }
        Some(super::pair_key(a, b))
    }

    /// `c` and its ancestors, nearest first.
    fn chain(&self, c: ContainerRef) -> ([ContainerRef; 3], usize) {
        let mut out = [c; 3];
        let mut n = 1;
        let mut x = c;
        while let Some(p) = self.parent(x) {
            out[n] = p;
            n += 1;
            x = p;
        }
        (out, n)
    }

    /// Ends and control points of a ribbon between `from` and `to`.
    pub(super) fn route(
        &self,
        from: ContainerRef,
        to: ContainerRef,
    ) -> ([[f32; 2]; 2], [[f32; 2]; MAX_CONTROLS], u8) {
        let (ca, na) = self.chain(from);
        let (cb, nb) = self.chain(to);
        // Containers below the common container on each side.
        let up = (0..na).find(|&i| cb[..nb].contains(&ca[i])).unwrap_or(na);
        let down = (0..nb).find(|&i| ca[..na].contains(&cb[i])).unwrap_or(nb);
        let mut controls = [[0.0; 2]; MAX_CONTROLS];
        let mut n = 0;
        for &c in &ca[..up] {
            controls[n] = exit(self.city, c);
            n += 1;
        }
        for &c in cb[..down].iter().rev() {
            controls[n] = exit(self.city, c);
            n += 1;
        }
        let centre = |c| to_cells(centre2(self.rect(c)));
        ([centre(from), centre(to)], controls, n as u8)
    }

    /// The parent's centre in half cells: the parent container's, or the
    /// city's at the top.
    fn parent_centre2(&self, c: ContainerRef) -> (i64, i64) {
        match self.parent(c) {
            Some(p) => centre2(self.rect(p)),
            None => (i64::from(self.city.extent.0), i64::from(self.city.extent.1)),
        }
    }
}

/// A rect's centre in half cells.
fn centre2(r: Rect) -> (i64, i64) {
    (
        2 * i64::from(r.col) + i64::from(r.w),
        2 * i64::from(r.row) + i64::from(r.h),
    )
}

fn to_cells((x, y): (i64, i64)) -> [f32; 2] {
    [x as f32 / 2.0, y as f32 / 2.0]
}

/// The shared exit of a container: the midpoint of its plate edge that
/// faces its parent's centre (the city's centre for a container with no
/// parent), in cells. The edge is the one a ray from the plate's centre to
/// that point leaves through; a ray through a corner leaves through the
/// north or south edge, and a container centred on its parent leaves
/// through the south edge.
#[must_use]
pub fn exit(city: &City, c: ContainerRef) -> [f32; 2] {
    let t = Tree::new(city);
    let r = t.rect(c);
    let (cx, cy) = centre2(r);
    let (px, py) = t.parent_centre2(c);
    let (dx, dy) = (px - cx, py - cy);
    let (w, h) = (i64::from(r.w), i64::from(r.h));
    let p = if dx == 0 && dy == 0 {
        (cx, cy + h)
    } else if dx.abs() * h > dy.abs() * w {
        // Leaves through the east or west edge.
        (cx + dx.signum() * w, cy)
    } else {
        (cx, cy + dy.signum() * h)
    };
    to_cells(p)
}
