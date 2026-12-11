//! First-survey packing (SDD 4.3 steps 2 to 4).
//!
//! Everything here is integer arithmetic, so a layout is byte-identical on
//! every system.

use crate::grid::ceil_sqrt;
use crate::survey::SurveyRules;

/// Free space factor of SDD 4.3 step 2, as a ratio: a container holds
/// `total_area * 112 / 100` cells. Note that this leaves at least 1 - 1/1.12,
/// about 10.7%, of the container free, not the 12% the prose says.
pub(crate) const SLACK_NUM: u64 = 112;
pub(crate) const SLACK_DEN: u64 = 100;

/// Result of packing: a position per child (same order as the input) and the
/// size of the contents. A container's own rectangle is one cell larger on
/// every side (step 4); the caller adds that.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Packed {
    pub positions: Vec<(u32, u32)>,
    pub width: u32,
    pub height: u32,
}

/// Width in cells of a container with the given total child area and widest
/// child (step 2): `max(ceil(sqrt(1.12 * area)), widest)`.
pub fn container_width(total_child_area: u64, widest_child: u32) -> u32 {
    container_width_with(total_child_area, widest_child, &DEFAULT_RULES)
}

const DEFAULT_RULES: SurveyRules = SurveyRules {
    slack_num: SLACK_NUM,
    slack_den: SLACK_DEN,
};

/// `total_child_area * slack_num / slack_den`, rounded up. A zero
/// denominator counts as one; the product saturates instead of wrapping.
fn slack_area(total_child_area: u64, rules: &SurveyRules) -> u64 {
    total_child_area
        .saturating_mul(rules.slack_num)
        .div_ceil(rules.slack_den.max(1))
}

/// [`container_width`] with the free-space factor taken from `rules`.
pub fn container_width_with(total_child_area: u64, widest_child: u32, rules: &SurveyRules) -> u32 {
    let w = ceil_sqrt(slack_area(total_child_area, rules));
    (w as u32).max(widest_child)
}

/// Smallest height that keeps `width * height >= slack * area`.
fn min_height(total_child_area: u64, width: u32, rules: &SurveyRules) -> u32 {
    if width == 0 {
        return 0;
    }
    slack_area(total_child_area, rules).div_ceil(u64::from(width)) as u32
}

/// Pack `sizes` (width, height) in order into a container of fixed `width`.
/// Each child goes to the northernmost free position where it fits, and the
/// westernmost of those. The container grows south as needed; `height` is at
/// least the rows used.
///
/// Panics if a child is wider than `width`.
pub fn pack(sizes: &[(u32, u32)], width: u32) -> Packed {
    let mut occ = Occupancy::new(width as usize);
    let mut positions = Vec::with_capacity(sizes.len());
    for &(w, h) in sizes {
        assert!(w <= width, "child wider than its container");
        let (c, r) = occ.find(w as usize, h as usize);
        occ.fill(c, r, w as usize, h as usize);
        positions.push((c as u32, r as u32));
    }
    Packed {
        positions,
        width,
        height: occ.used_rows() as u32,
    }
}

/// Pack the children of a module or district: width by step 2, then step 3,
/// with the height raised if needed so the contents leave the step 2 slack.
pub fn pack_container(sizes: &[(u32, u32)]) -> Packed {
    pack_container_with(sizes, &DEFAULT_RULES)
}

/// [`pack_container`] with the free-space factor taken from `rules`.
pub fn pack_container_with(sizes: &[(u32, u32)], rules: &SurveyRules) -> Packed {
    if sizes.is_empty() {
        return Packed::default();
    }
    let area: u64 = sizes
        .iter()
        .map(|&(w, h)| u64::from(w) * u64::from(h))
        .sum();
    let widest = sizes.iter().map(|s| s.0).max().unwrap_or(0);
    let width = container_width_with(area, widest, rules);
    let mut p = pack(sizes, width);
    p.height = p.height.max(min_height(area, width, rules));
    p
}

/// Pack the districts of the city: the rule turned a quarter, westernmost
/// first, then northernmost. The synthetic city fixes the north-south extent
/// at `container_width` of the districts (using the tallest district as the
/// "widest") and lets the city grow east. `width` of the result is the east
/// extent, `height` the north-south extent.
pub fn pack_city(sizes: &[(u32, u32)]) -> Packed {
    pack_city_with(sizes, &DEFAULT_RULES)
}

/// [`pack_city`] with the free-space factor taken from `rules`.
pub fn pack_city_with(sizes: &[(u32, u32)], rules: &SurveyRules) -> Packed {
    if sizes.is_empty() {
        return Packed::default();
    }
    let area: u64 = sizes
        .iter()
        .map(|&(w, h)| u64::from(w) * u64::from(h))
        .sum();
    let tallest = sizes.iter().map(|s| s.1).max().unwrap_or(0);
    let ns = container_width_with(area, tallest, rules);
    // Turn the plane a quarter: east becomes south. In that frame the usual
    // rule (northernmost, then westernmost) is the city rule.
    let turned: Vec<(u32, u32)> = sizes.iter().map(|&(w, h)| (h, w)).collect();
    let p = pack(&turned, ns);
    let east = p.height.max(min_height(area, ns, rules));
    Packed {
        positions: p.positions.iter().map(|&(c, r)| (r, c)).collect(),
        width: east,
        height: ns,
    }
}

/// Occupancy bitmap, one byte per cell, growing south on demand. Rows keep a
/// hint for their first free column, and the grid keeps the first row that has
/// any free cell, so packing stays fast on large containers.
struct Occupancy {
    w: usize,
    cells: Vec<u8>,
    first_free_col: Vec<u32>,
    first_open_row: usize,
}

impl Occupancy {
    fn new(w: usize) -> Self {
        Occupancy {
            w,
            cells: Vec::new(),
            first_free_col: Vec::new(),
            first_open_row: 0,
        }
    }

    fn rows(&self) -> usize {
        self.first_free_col.len()
    }

    fn ensure_rows(&mut self, rows: usize) {
        if rows > self.rows() {
            self.cells.resize(rows * self.w, 0);
            self.first_free_col.resize(rows, 0);
        }
    }

    fn used_rows(&self) -> usize {
        // Rows are only created by `fill`, so the last row holds a child.
        self.rows()
    }

    /// Rightmost occupied column in `c..c+w` of `row`, if any. Rows past the
    /// end are free.
    fn rightmost_blocked(&self, row: usize, c: usize, w: usize) -> Option<usize> {
        if row >= self.rows() {
            return None;
        }
        let base = row * self.w;
        (c..c + w).rev().find(|&x| self.cells[base + x] != 0)
    }

    fn find(&self, w: usize, h: usize) -> (usize, usize) {
        let mut r = self.first_open_row;
        loop {
            let mut c = if r < self.rows() {
                self.first_free_col[r] as usize
            } else {
                0
            };
            'cols: while c + w <= self.w {
                for dr in 0..h {
                    if let Some(x) = self.rightmost_blocked(r + dr, c, w) {
                        c = x + 1;
                        continue 'cols;
                    }
                }
                return (c, r);
            }
            r += 1;
        }
    }

    fn fill(&mut self, c: usize, r: usize, w: usize, h: usize) {
        self.ensure_rows(r + h);
        for row in r..r + h {
            let base = row * self.w;
            self.cells[base + c..base + c + w].fill(1);
            let mut f = self.first_free_col[row] as usize;
            while f < self.w && self.cells[base + f] != 0 {
                f += 1;
            }
            self.first_free_col[row] = f as u32;
        }
        while self.first_open_row < self.rows()
            && self.first_free_col[self.first_open_row] as usize == self.w
        {
            self.first_open_row += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_width_follows_step_two() {
        // 4 cells * 1.12 = 4.48, sqrt = 2.12, up to 3.
        assert_eq!(container_width(4, 1), 3);
        // 100 * 1.12 = 112, sqrt = 10.58, up to 11.
        assert_eq!(container_width(100, 1), 11);
        // Never less than the widest child.
        assert_eq!(container_width(9, 8), 8);
        // Exact square: 25 * 1.12 = 28 -> 6 (5.29 up).
        assert_eq!(container_width(25, 1), 6);
        // Single 1x1: 1.12 -> 2.
        assert_eq!(container_width(1, 1), 2);
    }

    #[test]
    fn northernmost_then_westernmost() {
        // Width 4. A 2x2 then a 3x1 then 1x1s.
        let p = pack(&[(2, 2), (3, 1), (1, 1), (1, 1)], 4);
        // 2x2 at (0,0). 3x1 does not fit beside it on row 0 (2 free), nor on
        // row 1; row 2 is the first row with room: (0,2).
        // 1x1 then takes the northernmost free cell: (2,0). Next: (3,0).
        assert_eq!(p.positions, vec![(0, 0), (0, 2), (2, 0), (3, 0)]);
        assert_eq!(p.height, 3);
    }

    #[test]
    fn northern_beats_western() {
        // Width 3. 2x1 at (0,0); then a 2x2 cannot fit on row 0 (only col 2
        // free), so it goes to row 1 at column 0 even though (2,0) is free;
        // a 1x1 then fills the northern hole (2,0), not a western cell below.
        let p = pack(&[(2, 1), (2, 2), (1, 1)], 3);
        assert_eq!(p.positions, vec![(0, 0), (0, 1), (2, 0)]);
    }

    #[test]
    fn child_fits_in_a_hole_after_a_taller_one() {
        // Width 5: 3x3 at (0,0); 2x1 at (3,0); 2x2 at (3,1); 5x1 below at row 3.
        let p = pack(&[(3, 3), (2, 1), (2, 2), (5, 1)], 5);
        assert_eq!(p.positions, vec![(0, 0), (3, 0), (3, 1), (0, 3)]);
        assert_eq!(p.height, 4);
    }

    #[test]
    fn city_rule_is_westernmost_then_northernmost() {
        // Districts (w,h): 2x3, 2x1, 1x1. North-south extent: area 6+2+1 = 9,
        // 10.08 -> 4, tallest 3 -> 4.
        let p = pack_city(&[(2, 3), (2, 1), (1, 1)]);
        assert_eq!(p.height, 4);
        // 2x3 at (0,0). 2x1 goes to the westernmost free column that fits:
        // column 0 row 3 is free (the extent is 4 rows), so (0,3). The 1x1 then
        // takes column 2 (west is full), northernmost: (2,0).
        assert_eq!(p.positions, vec![(0, 0), (0, 3), (2, 0)]);
    }

    #[test]
    fn city_rule_goes_west_before_north() {
        // Tallest is 4, so the extent is 4 rows. 1x3 at (0,0). The 1x4 cannot
        // fit in column 0 (one row left), so it takes column 1. The 1x1 then
        // goes to the westernmost column with a free cell, (0,3), not to the
        // more northerly (2,0).
        let p = pack_city(&[(1, 3), (1, 4), (1, 1)]);
        assert_eq!(p.height, 4);
        assert_eq!(p.positions, vec![(0, 0), (1, 0), (0, 3)]);
    }

    #[test]
    fn contents_leave_the_slack() {
        let sizes = vec![(1, 1), (1, 1)];
        let p = pack_container(&sizes);
        // Width 2 (2.24 -> 3? ceil_sqrt(ceil(2.24)=3) = 2), area 2, 2*2 = 4 >= 2.24.
        assert_eq!(p.width, 2);
        assert_eq!(p.height, 2);
        assert!(u64::from(p.width) * u64::from(p.height) * 100 >= 2 * 112);
    }

    #[test]
    fn empty_input_packs_to_nothing() {
        assert_eq!(pack_container(&[]), Packed::default());
        assert_eq!(pack_city(&[]), Packed::default());
    }

    #[test]
    fn packing_is_a_pure_function() {
        let sizes: Vec<(u32, u32)> = (0..200).map(|i| (1 + i % 7, 1 + (i * 3) % 5)).collect();
        assert_eq!(pack_container(&sizes), pack_container(&sizes));
    }
}
