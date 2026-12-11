//! Ground tiles (SDD 18.1, 18.5): a quadtree over the city grid.
//!
//! The root is a square of a power-of-two side that covers the city. Each
//! node splits into four equal squares down to leaves of `leaf_cells` cells a
//! side. Only children that hold something exist.
//!
//! A building belongs to the leaf that holds its plot origin (top-left cell);
//! a module or district to the leaf that holds its rectangle's origin. The
//! tree keeps every building, module and district index in one array per kind,
//! sorted by leaf in Morton (Z) order, so every node owns one contiguous range
//! of each array. Nodes are stored level by level, and within a level in
//! Morton order, so neighbouring nodes of one level are neighbours in memory.
//!
//! Integer maths only: the same city always gives the same tree, byte for
//! byte, on every system.

use crate::grid::Rect;
use crate::model::City;

/// Marks "no node" in [`TileNode::parent`].
pub const NO_NODE: u32 = u32::MAX;

/// A half-open range `start..end` of indices, `Copy` unlike `Range<u32>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    #[must_use]
    pub const fn new(start: u32, end: u32) -> Self {
        Span { start, end }
    }

    #[must_use]
    pub const fn len(self) -> u32 {
        self.end - self.start
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.end == self.start
    }

    #[must_use]
    pub fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

/// One tile of the quadtree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileNode {
    /// The tile's square, in city cells. May reach past the city's extent.
    pub rect: Rect,
    /// 0 for the root.
    pub depth: u8,
    /// Index of the parent node, [`NO_NODE`] for the root.
    pub parent: u32,
    /// Index of the first child; children are contiguous. Meaningless when
    /// `child_count` is 0.
    pub first_child: u32,
    /// 0 for a leaf, else 1 to 4.
    pub child_count: u8,
    /// Which quarter of the parent this is: bit 0 east, bit 1 south.
    pub quadrant: u8,
    /// Range of [`TileTree::building_order`] whose plot origin lies here.
    pub buildings: Span,
    /// Range of [`TileTree::module_order`] whose rectangle origin lies here.
    pub modules: Span,
    /// Range of [`TileTree::district_order`] whose rectangle origin lies here.
    pub districts: Span,
}

impl TileNode {
    #[must_use]
    pub fn is_leaf(&self) -> bool {
        self.child_count == 0
    }

    #[must_use]
    pub fn children(&self) -> Span {
        if self.child_count == 0 {
            Span::default()
        } else {
            Span::new(
                self.first_child,
                self.first_child + u32::from(self.child_count),
            )
        }
    }
}

/// The ground quadtree of a city.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileTree {
    /// Side of a leaf in cells, a power of two.
    pub leaf_cells: u32,
    /// Side of the root in cells, a power of two, at least `leaf_cells`.
    pub root_cells: u32,
    /// Depth of the leaves (the root is depth 0).
    pub leaf_depth: u8,
    /// Every node, level by level, Morton order within a level. Node 0 is the
    /// root.
    pub nodes: Vec<TileNode>,
    /// Node index range of each depth, `levels[d]`.
    pub levels: Vec<Span>,
    /// Building indices in leaf Morton order, then by index.
    pub building_order: Vec<u32>,
    /// Module indices in leaf Morton order, then by index.
    pub module_order: Vec<u32>,
    /// District indices in leaf Morton order, then by index.
    pub district_order: Vec<u32>,
}

/// Interleaves the low 16 bits of `x` (even bits) and `y` (odd bits).
fn morton(x: u32, y: u32) -> u32 {
    fn spread(v: u32) -> u32 {
        let mut v = v & 0xFFFF;
        v = (v | (v << 8)) & 0x00FF_00FF;
        v = (v | (v << 4)) & 0x0F0F_0F0F;
        v = (v | (v << 2)) & 0x3333_3333;
        v = (v | (v << 1)) & 0x5555_5555;
        v
    }
    spread(x) | (spread(y) << 1)
}

/// Sorts indices `0..keys.len()` by (key, index) and returns the order and
/// the sorted keys.
fn sort_by_key(keys: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let mut packed: Vec<u64> = keys
        .iter()
        .enumerate()
        .map(|(i, &k)| (u64::from(k) << 32) | i as u64)
        .collect();
    packed.sort_unstable();
    let order = packed.iter().map(|&p| p as u32).collect();
    let sorted = packed.iter().map(|&p| (p >> 32) as u32).collect();
    (order, sorted)
}

/// End of the run in `sorted[from..end]` whose key, shifted right by
/// `shift`, equals `prefix`. `sorted` is ascending.
fn run_end(sorted: &[u32], from: u32, end: u32, shift: u32, prefix: u32) -> u32 {
    let slice = &sorted[from as usize..end as usize];
    from + slice.partition_point(|&k| (k >> shift) <= prefix) as u32
}

impl TileTree {
    /// Builds the quadtree for a city of `extent` (east-west, north-south)
    /// cells. `leaf_cells` is rounded up to a power of two (at least 1).
    ///
    /// Panics if the tree would be deeper than 16 levels (a root over 65,536
    /// leaves a side).
    #[must_use]
    pub fn build(city: &City, leaf_cells: u32) -> TileTree {
        let extent = city.extent;
        let (buildings, modules, districts) = (&city.buildings, &city.modules, &city.districts);
        let leaf_cells = leaf_cells.max(1).next_power_of_two();
        // Cover the extent and every origin, so nothing falls outside the
        // root even if `extent` is too small.
        let origins = buildings
            .iter()
            .map(|b| b.col.max(b.row))
            .chain(
                modules
                    .iter()
                    .chain(districts.iter())
                    .map(|c| c.rect.col.max(c.rect.row)),
            )
            .max()
            .map_or(0, |m| m.saturating_add(1));
        let longest = extent.0.max(extent.1).max(origins).max(1);
        let root_cells = longest.next_power_of_two().max(leaf_cells);
        let leaf_depth = (root_cells / leaf_cells).trailing_zeros();
        assert!(leaf_depth <= 16, "tile tree deeper than 16 levels");
        let shift = leaf_cells.trailing_zeros();

        let key = |col: u32, row: u32| morton(col >> shift, row >> shift);
        let b_keys: Vec<u32> = buildings.iter().map(|b| key(b.col, b.row)).collect();
        let m_keys: Vec<u32> = modules
            .iter()
            .map(|m| key(m.rect.col, m.rect.row))
            .collect();
        let d_keys: Vec<u32> = districts
            .iter()
            .map(|d| key(d.rect.col, d.rect.row))
            .collect();
        let (building_order, b_sorted) = sort_by_key(&b_keys);
        let (module_order, m_sorted) = sort_by_key(&m_keys);
        let (district_order, d_sorted) = sort_by_key(&d_keys);

        let all = |v: &[u32]| Span::new(0, v.len() as u32);
        let mut nodes = vec![TileNode {
            rect: Rect {
                col: 0,
                row: 0,
                w: root_cells,
                h: root_cells,
            },
            depth: 0,
            parent: NO_NODE,
            first_child: 0,
            child_count: 0,
            quadrant: 0,
            buildings: all(&building_order),
            modules: all(&module_order),
            districts: all(&district_order),
        }];
        let mut levels = vec![Span::new(0, 1)];
        // Morton prefix of each node at its own depth, parallel to `nodes`.
        let mut prefixes = vec![0u32];

        for depth in 0..leaf_depth {
            let level = levels[depth as usize];
            let level_start = nodes.len() as u32;
            // Bits of the key below the children's level.
            let child_shift = 2 * (leaf_depth - depth - 1);
            for parent in level.start..level.end {
                let p = nodes[parent as usize];
                let p_prefix = prefixes[parent as usize];
                let half = p.rect.w / 2;
                let first_child = nodes.len() as u32;
                let (mut b, mut m, mut d) = (p.buildings.start, p.modules.start, p.districts.start);
                for q in 0..4u32 {
                    let prefix = (p_prefix << 2) | q;
                    let b_end = run_end(&b_sorted, b, p.buildings.end, child_shift, prefix);
                    let m_end = run_end(&m_sorted, m, p.modules.end, child_shift, prefix);
                    let d_end = run_end(&d_sorted, d, p.districts.end, child_shift, prefix);
                    if b_end > b || m_end > m || d_end > d {
                        nodes.push(TileNode {
                            rect: Rect {
                                col: p.rect.col + (q & 1) * half,
                                row: p.rect.row + (q >> 1) * half,
                                w: half,
                                h: half,
                            },
                            depth: depth as u8 + 1,
                            parent,
                            first_child: 0,
                            child_count: 0,
                            quadrant: q as u8,
                            buildings: Span::new(b, b_end),
                            modules: Span::new(m, m_end),
                            districts: Span::new(d, d_end),
                        });
                        prefixes.push(prefix);
                    }
                    (b, m, d) = (b_end, m_end, d_end);
                }
                let count = nodes.len() as u32 - first_child;
                let pn = &mut nodes[parent as usize];
                pn.first_child = first_child;
                pn.child_count = count as u8;
            }
            levels.push(Span::new(level_start, nodes.len() as u32));
        }

        TileTree {
            leaf_cells,
            root_cells,
            leaf_depth: leaf_depth as u8,
            nodes,
            levels,
            building_order,
            module_order,
            district_order,
        }
    }

    /// Approximate heap size of the tree in bytes.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        self.nodes.capacity() * size_of::<TileNode>()
            + self.levels.capacity() * size_of::<Span>()
            + (self.building_order.capacity()
                + self.module_order.capacity()
                + self.district_order.capacity())
                * size_of::<u32>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Building;

    #[test]
    fn morton_interleaves() {
        assert_eq!(morton(0, 0), 0);
        assert_eq!(morton(1, 0), 1);
        assert_eq!(morton(0, 1), 2);
        assert_eq!(morton(1, 1), 3);
        assert_eq!(morton(2, 0), 4);
        assert_eq!(morton(0xFFFF, 0xFFFF), u32::MAX);
    }

    fn city(extent: (u32, u32), buildings: Vec<Building>) -> City {
        City {
            extent,
            buildings,
            ..City::default()
        }
    }

    fn building(col: u32, row: u32) -> Building {
        Building {
            col,
            row,
            bucket: 0,
            module: 0,
            height: 1.0,
        }
    }

    #[test]
    fn empty_city_has_only_a_root() {
        let t = TileTree::build(&city((0, 0), vec![]), 64);
        assert_eq!(t.nodes.len(), 1);
        assert!(t.nodes[0].is_leaf());
        assert_eq!(t.root_cells, 64);
        assert_eq!(t.leaf_depth, 0);
    }

    #[test]
    fn leaf_cells_round_up_to_a_power_of_two() {
        let t = TileTree::build(&city((100, 30), vec![building(99, 29)]), 20);
        assert_eq!(t.leaf_cells, 32);
        assert_eq!(t.root_cells, 128);
        assert_eq!(t.leaf_depth, 2);
        let leaf = t.nodes.iter().find(|n| n.is_leaf()).unwrap();
        assert_eq!(leaf.depth, 2);
        assert_eq!((leaf.rect.col, leaf.rect.row), (96, 0));
    }

    #[test]
    fn root_covers_origins_past_the_extent() {
        let t = TileTree::build(&city((4, 4), vec![building(0, 0), building(100, 3)]), 8);
        assert!(t.root_cells > 100);
        let leaves = t.levels[usize::from(t.leaf_depth)];
        let owned: u32 = t.nodes[leaves.range()]
            .iter()
            .map(|n| n.buildings.len())
            .sum();
        assert_eq!(owned, 2);
    }

    #[test]
    fn small_tree_by_hand() {
        // Root 4x4 cells, leaves 1x1: buildings at (0,0), (3,0), (0,3), (3,3), (1,1).
        let bs = vec![
            building(3, 3),
            building(0, 0),
            building(3, 0),
            building(1, 1),
            building(0, 3),
        ];
        let t = TileTree::build(&city((4, 4), bs), 1);
        assert_eq!(t.leaf_depth, 2);
        // Morton order: (0,0), (1,1) in the NW quarter, then (3,0) NE, (0,3) SW, (3,3) SE.
        assert_eq!(t.building_order, vec![1, 3, 2, 4, 0]);
        let root = t.nodes[0];
        assert_eq!(root.child_count, 4);
        let quarters: Vec<_> = (root.first_child..root.first_child + 4)
            .map(|i| t.nodes[i as usize].buildings.len())
            .collect();
        assert_eq!(quarters, vec![2, 1, 1, 1]);
    }
}
