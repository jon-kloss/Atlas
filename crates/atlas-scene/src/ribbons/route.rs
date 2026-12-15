//! Routing along the containment tree (SDD 6.3): a ribbon goes up from one
//! end through the shared exit of each container to the common container,
//! then down through the exits on the other side to the other end.
//!
//! All coordinates are computed in half cells as integers and converted to
//! cells at the end, which is exact in `f32` for any city under 2^23 cells.

use atlas_layout::{City, NONE, Rect};

use super::{ContainerLevel, ContainerRef, Drop, MAX_CONTROLS, Ribbon, split_key};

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
            ContainerLevel::Building => {
                let b = &self.city.buildings[i];
                let side = atlas_layout::Bucket(b.bucket).side();
                Rect {
                    col: b.col,
                    row: b.row,
                    w: side,
                    h: side,
                }
            }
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
            ContainerLevel::Building => (
                self.city.buildings.get(i)?.module,
                ContainerLevel::Module,
                self.city.modules.len(),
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
    /// by its parent. [`Drop::Top`] when an end has no parent,
    /// [`Drop::Met`] when the ends meet (one contains the other).
    pub(super) fn lift_pair(&self, key: u64) -> Result<u64, Drop> {
        let (a, b) = split_key(key);
        let up = |c| self.parent(c).ok_or(Drop::Top);
        let (a, b) = match a.level().cmp(&b.level()) {
            std::cmp::Ordering::Greater => (up(a)?, b),
            std::cmp::Ordering::Less => (a, up(b)?),
            std::cmp::Ordering::Equal => (up(a)?, up(b)?),
        };
        if self.ancestor_at(a, b.level()) == Some(b) || self.ancestor_at(b, a.level()) == Some(a) {
            return Err(Drop::Met);
        }
        Ok(super::pair_key(a, b))
    }

    /// `c` and its ancestors, nearest first.
    fn chain(&self, c: ContainerRef) -> ([ContainerRef; 4], usize) {
        let mut out = [c; 4];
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
        // A building has no exit of its own: its ribbon leaves from its
        // centre straight for its module's exit (#536).
        let has_exit = |c: &&ContainerRef| c.level() != ContainerLevel::Building;
        for &c in ca[..up].iter().filter(has_exit) {
            controls[n] = exit(self.city, c);
            n += 1;
        }
        for &c in cb[..down].iter().rev().filter(has_exit) {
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

/// Whether a straight segment of `r`'s 2D path (end, controls, end) passes
/// over the plate of a module or district that is neither end, nor one of
/// their ancestors, nor inside one of them. A measure for the render story (#08): routing through
/// shared exits keeps control points on streets, but the straight line
/// between two of them can still cross a sibling's plate.
#[must_use]
pub fn crosses_sibling_plate(city: &City, r: &Ribbon) -> bool {
    let t = Tree::new(city);
    let (ca, na) = t.chain(r.from);
    let (cb, nb) = t.chain(r.to);
    // The ends, their ancestors and their descendants (a district end's
    // own modules lie under its own block) are not siblings.
    let own = |c: ContainerRef| {
        ca[..na].contains(&c)
            || cb[..nb].contains(&c)
            || t.ancestor_at(c, r.from.level()) == Some(r.from)
            || t.ancestor_at(c, r.to.level()) == Some(r.to)
    };
    let mut path = Vec::with_capacity(MAX_CONTROLS + 2);
    path.push(r.ends[0]);
    path.extend_from_slice(r.control_points());
    path.push(r.ends[1]);
    let plates = city
        .modules
        .iter()
        .enumerate()
        .map(|(i, m)| (ContainerRef::new(ContainerLevel::Module, i as u32), m.rect))
        .chain(city.districts.iter().enumerate().map(|(i, d)| {
            (
                ContainerRef::new(ContainerLevel::District, i as u32),
                d.rect,
            )
        }));
    for (c, rect) in plates {
        if own(c) {
            continue;
        }
        if path.windows(2).any(|w| segment_enters(w[0], w[1], rect)) {
            return true;
        }
    }
    false
}

/// Whether the segment `p`-`q` passes through the open interior of `r`
/// (touching an edge or a corner does not count).
fn segment_enters(p: [f32; 2], q: [f32; 2], r: Rect) -> bool {
    let (x0, y0) = (f64::from(r.col), f64::from(r.row));
    let (x1, y1) = (x0 + f64::from(r.w), y0 + f64::from(r.h));
    let (px, py) = (f64::from(p[0]), f64::from(p[1]));
    let (dx, dy) = (f64::from(q[0]) - px, f64::from(q[1]) - py);
    // Liang-Barsky clip against the rect; then the clipped part must have
    // a point strictly inside.
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (pk, qk) in [(-dx, px - x0), (dx, x1 - px), (-dy, py - y0), (dy, y1 - py)] {
        if pk == 0.0 {
            if qk < 0.0 {
                return false;
            }
        } else {
            let t = qk / pk;
            if pk < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    if t0 >= t1 {
        return false;
    }
    let tm = (t0 + t1) / 2.0;
    let (mx, my) = (px + tm * dx, py + tm * dy);
    mx > x0 && mx < x1 && my > y0 && my < y1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_interior_test() {
        let r = Rect {
            col: 10,
            row: 10,
            w: 10,
            h: 10,
        };
        assert!(segment_enters([0.0, 15.0], [30.0, 15.0], r));
        assert!(segment_enters([12.0, 12.0], [13.0, 13.0], r));
        assert!(
            !segment_enters([0.0, 10.0], [30.0, 10.0], r),
            "along an edge"
        );
        assert!(!segment_enters([0.0, 0.0], [10.0, 10.0], r), "to a corner");
        assert!(!segment_enters([0.0, 0.0], [5.0, 30.0], r));
        assert!(
            !segment_enters([20.0, 5.0], [20.0, 25.0], r),
            "along the east edge"
        );
    }
}
