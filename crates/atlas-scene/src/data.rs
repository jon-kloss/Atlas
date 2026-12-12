//! Prebuilt instance data for every tile at four levels of detail, with
//! buildings in one array per shape.

use atlas_layout::{Container, Span, TileTree};

use crate::input::{SHAPE_COUNT, SceneInput, Shape};
use crate::pick::{self, PickKind, PickNodes};
use crate::view::Aabb;

/// Buildings are drawn inset from each plot edge by this fraction of the plot
/// side (SDD 4.3). Same value as the renderer's `PLOT_INSET`.
pub const PLOT_INSET: f32 = 0.12;

/// Instance positions are stored relative to an anchor tile at least this
/// many cells wide, so they stay small for 32-bit floats while neighbouring
/// tiles under one anchor can still be drawn in one call.
pub const ANCHOR_CELLS: u32 = 1024;

/// Height of a region plate, a district plate and a module plate above the
/// ground, cells.
pub const REGION_PLATE_Z: f32 = 0.01;
pub const DISTRICT_PLATE_Z: f32 = 0.02;
pub const MODULE_PLATE_Z: f32 = 0.05;

/// Height of tiles and slabs, which ignore lens height (SDD 4.1).
pub const FLAT_HEIGHT: f32 = 0.5;

/// Tallest lens height of a building (SDD 4.1). Tile bounds reach it, since
/// the active lens set can raise any building to it.
pub const LENS_MAX_HEIGHT: f32 = 40.0;

/// Height of a collapsed ghost: a flat outline on its plot.
pub const GHOST_HEIGHT: f32 = 0.1;

/// Colour of a merged block that holds only ghosts.
pub const GHOST_BLOCK_RGB: [u8; 3] = [0x5A, 0x60, 0x6B];

/// Okabe-Ito district colours (SDD 4.4), as in the renderer viewer.
pub const DISTRICT_COLOURS: [[u8; 3]; 8] = [
    [0xE6, 0x9F, 0x00],
    [0x56, 0xB4, 0xE9],
    [0x00, 0x9E, 0x73],
    [0xF0, 0xE4, 0x42],
    [0x00, 0x72, 0xB2],
    [0xD5, 0x5E, 0x00],
    [0xCC, 0x79, 0xA7],
    [0x9A, 0xA3, 0xB2],
];

/// Level of detail of one tile. Coarse to fine.
///
/// This is the per-tile mechanism that keeps the caps. It is separate from
/// the zoom level ([`crate::ZoomLevel`]), which is a statement about the
/// screen centre: at Systems level a far tile can still be drawn as
/// buildings and a near one as district blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rep {
    /// One merged block per region part in the tile. Only cities with
    /// regions (more than 24 units, SDD 4.1 and 21) have these.
    Regions = 0,
    /// One merged block per district part in the tile.
    Districts = 1,
    /// One merged block per module part in the tile.
    Modules = 2,
    /// One instance per file.
    Buildings = 3,
}

impl Rep {
    pub const ALL: [Rep; 4] = [Rep::Regions, Rep::Districts, Rep::Modules, Rep::Buildings];

    #[must_use]
    pub fn finer(self) -> Option<Rep> {
        match self {
            Rep::Regions => Some(Rep::Districts),
            Rep::Districts => Some(Rep::Modules),
            Rep::Modules => Some(Rep::Buildings),
            Rep::Buildings => None,
        }
    }
}

/// One building, positioned relative to its batch origin. Same fields as the
/// renderer's building instance with a single lens set: `local_xy` is the
/// plot's south-west corner, `footprint` the plot side; the renderer insets.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BuildingRecord {
    pub local_xy: [f32; 2],
    pub footprint: f32,
    pub height: f32,
    /// Packed sRGB, red in the lowest byte.
    pub color: u32,
    /// Index of the file in [`atlas_layout::City::buildings`] (and in
    /// [`SceneInput::files`]): its pick word is
    /// `pick::word(PickKind::File, file)`.
    pub file: u32,
    /// [`crate::BuildingFlags`] bits.
    pub flags: u16,
    /// [`Shape`] as `u8`; also given by the array the record is in.
    pub shape: u8,
}

/// A rectangular block: a merged block or a plate. `local_xy` is the
/// south-west corner and `size` the extent, already inset; drawn as is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlockRecord {
    pub local_xy: [f32; 2],
    pub size: [f32; 2],
    pub height: f32,
    pub color: u32,
    /// The pick word of the module, district or region the block stands
    /// for ([`crate::pick`]).
    pub pick: u32,
}

/// Per-tile data, parallel to [`TileTree::nodes`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneNode {
    /// Everything this tile draws at any level: plots and full height.
    /// Heights are the worst case over every lens ([`LENS_MAX_HEIGHT`] for
    /// shapes a lens raises), so the bounds stay valid whichever lens set is
    /// active and need no update when it changes.
    pub bounds: Aabb,
    /// The tile whose north-west corner is the origin of this tile's local
    /// positions.
    pub anchor: u32,
    /// Range of [`SceneData::region_blocks`]; empty when the city has no
    /// regions.
    pub region_blocks: Span,
    /// Range of [`SceneData::district_blocks`].
    pub district_blocks: Span,
    /// Range of [`SceneData::module_blocks`].
    pub module_blocks: Span,
    /// Range of each shape's array in [`SceneData::buildings`]. Empty
    /// ranges sit where the shape's next building would, so ranges of
    /// neighbouring tiles always touch.
    pub building_spans: [Span; SHAPE_COUNT],
}

/// Instance data for the whole city.
#[derive(Clone, Debug)]
pub struct SceneData {
    pub tree: TileTree,
    pub nodes: Vec<SceneNode>,
    /// Depth of the anchor tiles. Building ranges are only drawn from tiles
    /// at this depth or deeper, so one draw never spans two anchors.
    pub anchor_depth: u8,
    /// One array per [`Shape`] (indexed by [`Shape::index`]), each in tile
    /// order ([`TileTree::building_order`]), relative to the anchor of the
    /// building's leaf. Every file is in exactly one array.
    pub buildings: [Vec<BuildingRecord>; SHAPE_COUNT],
    /// Merged module blocks of every tile, tile by tile in node order,
    /// relative to the tile's anchor.
    pub module_blocks: Vec<BlockRecord>,
    /// For each merged module block, the index in `module_plates` of its
    /// module's plate.
    pub module_block_plates: Vec<u32>,
    /// Merged district blocks, laid out like `module_blocks`.
    pub district_blocks: Vec<BlockRecord>,
    /// Merged region blocks, laid out like `module_blocks`; empty when the
    /// city has no regions. A district with no region counts as a region of
    /// its own here.
    pub region_blocks: Vec<BlockRecord>,
    /// One plate per region, in region index order, relative to the world
    /// origin; empty when the city has no regions.
    pub region_plates: Vec<BlockRecord>,
    /// One plate per district in [`TileTree::district_order`], relative to
    /// the world origin.
    pub district_plates: Vec<BlockRecord>,
    /// One plate per module in [`TileTree::module_order`], relative to the
    /// world origin.
    pub module_plates: Vec<BlockRecord>,
    /// How many modules are split over more than one leaf tile.
    pub split_modules: u32,
    /// The node behind every pick word the arrays carry (#109).
    pub pick_nodes: PickNodes,
}

/// Packs 8-bit sRGB into the renderer's `u32` layout (red lowest).
#[must_use]
pub const fn pack_rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

/// World x and y of a cell corner: x east is the column, y north is minus
/// the row.
fn world_xy(col: u32, row: u32) -> [f64; 2] {
    [f64::from(col), -f64::from(row)]
}

/// Colour of a building: its unit's colour, darker when its lens height is
/// low. Tiles, slabs and ghosts take it from the lens height too (SDD 4.1:
/// their colour still follows the lens).
fn building_colour(unit: u32, height: f32) -> [u8; 3] {
    let base = DISTRICT_COLOURS[unit as usize % DISTRICT_COLOURS.len()];
    let k = 0.45 + 0.55 * (height / LENS_MAX_HEIGHT).clamp(0.0, 1.0);
    base.map(|c| (f32::from(c) * k) as u8)
}

/// Height a building of `shape` is drawn at, from its lens height.
pub(crate) fn shape_height(shape: Shape, lens: f32) -> f32 {
    match shape {
        Shape::Tile | Shape::Slab => FLAT_HEIGHT,
        Shape::Ghost => GHOST_HEIGHT,
        _ => lens,
    }
}

/// Accumulates one merged block. Ghosts widen the block to their plot but
/// are left out of its height and colour (SDD 21: left out of metrics).
#[derive(Clone, Copy)]
struct Merge {
    min: [f32; 2],
    max: [f32; 2],
    area: f32,
    height_area: f32,
    rgb_area: [f32; 3],
}

impl Merge {
    fn new() -> Self {
        Merge {
            min: [f32::INFINITY; 2],
            max: [f32::NEG_INFINITY; 2],
            area: 0.0,
            height_area: 0.0,
            rgb_area: [0.0; 3],
        }
    }

    /// Adds a building whose inset footprint is `min..max` (world, relative
    /// to the anchor). `weighed` false only widens the block.
    fn add(&mut self, min: [f32; 2], max: [f32; 2], height: f32, rgb: [u8; 3], weighed: bool) {
        for i in 0..2 {
            self.min[i] = self.min[i].min(min[i]);
            self.max[i] = self.max[i].max(max[i]);
        }
        if !weighed {
            return;
        }
        let a = (max[0] - min[0]) * (max[1] - min[1]);
        self.area += a;
        self.height_area += height * a;
        for i in 0..3 {
            self.rgb_area[i] += f32::from(rgb[i]) * a;
        }
    }

    /// Area-weighted mean height and colour over the bounding box. A block
    /// of ghosts only is a flat grey outline.
    fn finish(&self) -> BlockRecord {
        if self.area <= 0.0 {
            let c = GHOST_BLOCK_RGB;
            return BlockRecord {
                local_xy: self.min,
                size: [self.max[0] - self.min[0], self.max[1] - self.min[1]],
                height: GHOST_HEIGHT,
                color: pack_rgba(c[0], c[1], c[2], 255),
                pick: 0,
            };
        }
        let a = self.area;
        let c = self
            .rgb_area
            .map(|v| (v / a).round().clamp(0.0, 255.0) as u8);
        BlockRecord {
            local_xy: self.min,
            size: [self.max[0] - self.min[0], self.max[1] - self.min[1]],
            height: self.height_area / a,
            color: pack_rgba(c[0], c[1], c[2], 255),
            pick: 0,
        }
    }
}

fn plate(rect: atlas_layout::Rect, inset: f32, z: f32, rgb: [u8; 3], pick: u32) -> BlockRecord {
    let [x, y] = world_xy(rect.col, rect.row + rect.h);
    BlockRecord {
        local_xy: [x as f32 + inset, y as f32 + inset],
        size: [
            (rect.w as f32 - 2.0 * inset).max(0.0),
            (rect.h as f32 - 2.0 * inset).max(0.0),
        ],
        height: z,
        color: pack_rgba(rgb[0], rgb[1], rgb[2], 255),
        pick,
    }
}

/// The pick word of the region key `r` ([`region_key`]): a region, or a
/// district that has none.
fn region_pick(city: &atlas_layout::City, r: usize) -> u32 {
    if r < city.regions.len() {
        pick::word(PickKind::Region, r as u32)
    } else {
        pick::word(PickKind::District, (r - city.regions.len()) as u32)
    }
}

/// Plates relative to the world origin.
struct Plates {
    /// In region index order.
    regions: Vec<BlockRecord>,
    /// In [`TileTree::district_order`].
    districts: Vec<BlockRecord>,
    /// In [`TileTree::module_order`].
    modules: Vec<BlockRecord>,
}

/// Key of the region block a district's buildings go to: its region, or
/// for a district without one (a missing parent), a key of its own past the
/// regions.
pub(crate) fn region_key(city: &atlas_layout::City, d: usize) -> usize {
    let r = city.districts[d].parent as usize;
    if r < city.regions.len() {
        r
    } else {
        city.regions.len() + d
    }
}

fn plates(input: &SceneInput<'_>, tree: &TileTree) -> Plates {
    let city = input.city;
    let plate_rgb = |d: u32, k: f32| {
        DISTRICT_COLOURS[d as usize % DISTRICT_COLOURS.len()].map(|c| (f32::from(c) * k) as u8)
    };
    let regions = city
        .regions
        .iter()
        .enumerate()
        .map(|(r, region)| {
            plate(
                region.rect,
                0.5,
                REGION_PLATE_Z,
                plate_rgb(r as u32, 0.07),
                pick::word(PickKind::Region, r as u32),
            )
        })
        .collect();
    let district_plates = tree
        .district_order
        .iter()
        .map(|&d| {
            plate(
                city.districts[d as usize].rect,
                0.5,
                DISTRICT_PLATE_Z,
                plate_rgb(d, 0.12),
                pick::word(PickKind::District, d),
            )
        })
        .collect();
    let module_plates = tree
        .module_order
        .iter()
        .map(|&m| {
            let module: &Container = &city.modules[m as usize];
            plate(
                module.rect,
                0.25,
                MODULE_PLATE_Z,
                plate_rgb(module.parent, 0.22),
                pick::word(PickKind::Module, m),
            )
        })
        .collect();
    Plates {
        regions,
        districts: district_plates,
        modules: module_plates,
    }
}

fn anchor_depth_of(tree: &TileTree) -> u8 {
    let ratio = (tree.root_cells / ANCHOR_CELLS).max(1);
    (ratio.trailing_zeros() as u8).min(tree.leaf_depth)
}

impl SceneData {
    /// The ground stage of `input` over `tree`: district and module plates
    /// only. Every tile's building and block ranges are empty and its bounds
    /// are its square at plate height, so a selection over it draws plates
    /// and nothing else. Built without walking the buildings: it is what the
    /// scene worker shows first (SDD 17.3 "ground and plots first").
    #[must_use]
    pub fn ground(input: &SceneInput<'_>, tree: TileTree) -> SceneData {
        let plates = plates(input, &tree);
        let anchor_depth = anchor_depth_of(&tree);
        let nodes = tree
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let [x0, y1] = world_xy(n.rect.col, n.rect.row);
                let [x1, y0] = world_xy(n.rect.col + n.rect.w, n.rect.row + n.rect.h);
                SceneNode {
                    bounds: Aabb {
                        min: [x0, y0, 0.0],
                        max: [x1, y1, f64::from(MODULE_PLATE_Z)],
                    },
                    anchor: i as u32,
                    region_blocks: Span::default(),
                    district_blocks: Span::default(),
                    module_blocks: Span::default(),
                    building_spans: [Span::default(); SHAPE_COUNT],
                }
            })
            .collect();
        SceneData {
            tree,
            nodes,
            anchor_depth,
            buildings: Default::default(),
            module_blocks: Vec::new(),
            module_block_plates: Vec::new(),
            district_blocks: Vec::new(),
            region_blocks: Vec::new(),
            region_plates: plates.regions,
            district_plates: plates.districts,
            module_plates: plates.modules,
            split_modules: 0,
            pick_nodes: PickNodes::of(input.city),
        }
    }

    /// Builds the instance data of `input` over `tree` (which must have been
    /// built from the same city).
    #[must_use]
    pub fn build(input: &SceneInput<'_>, tree: TileTree) -> SceneData {
        let city = input.city;
        let files = input.files;
        let anchor_depth = anchor_depth_of(&tree);
        let n_nodes = tree.nodes.len();

        // Anchor of every node: itself down to the anchor depth, then the
        // ancestor at that depth.
        let mut anchors = vec![0u32; n_nodes];
        for (i, node) in tree.nodes.iter().enumerate() {
            anchors[i] = if node.depth <= anchor_depth {
                i as u32
            } else {
                anchors[node.parent as usize]
            };
        }
        let anchor_xy: Vec<[f64; 2]> = anchors
            .iter()
            .map(|&a| {
                let r = tree.nodes[a as usize].rect;
                world_xy(r.col, r.row)
            })
            .collect();

        // Tile-order positions of each shape's buildings, ascending: a
        // building's index in its shape array is its rank here, and a tile's
        // range in a shape array counts the positions before its bounds.
        let mut positions: [Vec<u32>; SHAPE_COUNT] = Default::default();
        for (pos, &b) in tree.building_order.iter().enumerate() {
            positions[files[b as usize].shape.index()].push(pos as u32);
        }
        let mut rank = vec![0u32; tree.building_order.len()];
        for list in &positions {
            for (k, &pos) in list.iter().enumerate() {
                rank[pos as usize] = k as u32;
            }
        }
        let spans_of = |r: Span| -> [Span; SHAPE_COUNT] {
            std::array::from_fn(|s| {
                let list = &positions[s];
                Span::new(
                    list.partition_point(|&p| p < r.start) as u32,
                    list.partition_point(|&p| p < r.end) as u32,
                )
            })
        };

        // Buildings in tile order within each shape, relative to their leaf's
        // anchor; leaf bounds on the way.
        let mut buildings: [Vec<BuildingRecord>; SHAPE_COUNT] =
            std::array::from_fn(|s| vec![BuildingRecord::default(); positions[s].len()]);
        let mut bounds = vec![Aabb::EMPTY; n_nodes];
        let leaves = tree.levels[usize::from(tree.leaf_depth)];
        for leaf in leaves.start..leaves.end {
            let node = &tree.nodes[leaf as usize];
            let [ax, ay] = anchor_xy[leaf as usize];
            let mut bb = Aabb::EMPTY;
            for pos in node.buildings.range() {
                let i = tree.building_order[pos];
                let b = &city.buildings[i as usize];
                let f = &files[i as usize];
                let side = b.bucket as u32 + 1;
                let [x, y] = world_xy(b.col, b.row + side);
                let height = shape_height(f.shape, b.height);
                let rgb = building_colour(f.unit, b.height);
                let s = f.shape.index();
                buildings[s][rank[pos] as usize] = BuildingRecord {
                    local_xy: [(x - ax) as f32, (y - ay) as f32],
                    footprint: side as f32,
                    height,
                    color: pack_rgba(rgb[0], rgb[1], rgb[2], 255),
                    file: i,
                    flags: f.flags.0,
                    shape: f.shape as u8,
                };
                // Bounds hold the tallest height any lens can give this
                // building, so selection never culls what a lens raises.
                let top = height.max(shape_height(f.shape, LENS_MAX_HEIGHT));
                bb = bb.union(&Aabb {
                    min: [x, y, 0.0],
                    max: [x + f64::from(side), y + f64::from(side), f64::from(top)],
                });
            }
            bounds[leaf as usize] = bb;
        }
        // Internal bounds, deepest level first.
        for depth in (0..tree.leaf_depth).rev() {
            let level = tree.levels[usize::from(depth)];
            for i in level.start..level.end {
                let mut bb = Aabb::EMPTY;
                for c in tree.nodes[i as usize].children().range() {
                    bb = bb.union(&bounds[c]);
                }
                bounds[i as usize] = bb;
            }
        }

        // Merged blocks per tile, node by node. `stamp` marks which tile a
        // module's or district's current block belongs to.
        let mut module_blocks = Vec::new();
        let mut district_blocks = Vec::new();
        let mut nodes = Vec::with_capacity(n_nodes);
        let mut m_stamp = vec![u32::MAX; city.modules.len()];
        let mut m_slot = vec![0u32; city.modules.len()];
        let mut d_stamp = vec![u32::MAX; city.districts.len()];
        let mut d_slot = vec![0u32; city.districts.len()];
        let mut m_acc: Vec<Merge> = Vec::new();
        let mut m_ids: Vec<u32> = Vec::new();
        // Pick word of each block being merged, parallel to the `*_acc`.
        let mut m_picks: Vec<u32> = Vec::new();
        let mut d_picks: Vec<u32> = Vec::new();
        let mut r_picks: Vec<u32> = Vec::new();
        let mut module_block_plates = Vec::new();
        let mut plate_of = vec![0u32; city.modules.len()];
        for (pos, &m) in tree.module_order.iter().enumerate() {
            plate_of[m as usize] = pos as u32;
        }
        let mut d_acc: Vec<Merge> = Vec::new();
        let has_regions = !city.regions.is_empty();
        let mut region_blocks = Vec::new();
        let n_region_keys = if has_regions {
            city.regions.len() + city.districts.len()
        } else {
            0
        };
        let mut r_stamp = vec![u32::MAX; n_region_keys];
        let mut r_slot = vec![0u32; n_region_keys];
        let mut r_acc: Vec<Merge> = Vec::new();
        let mut leaf_parts = vec![0u32; city.modules.len()];
        for (i, node) in tree.nodes.iter().enumerate() {
            let [ax, ay] = anchor_xy[i];
            m_acc.clear();
            m_ids.clear();
            d_acc.clear();
            r_acc.clear();
            m_picks.clear();
            d_picks.clear();
            r_picks.clear();
            for pos in node.buildings.range() {
                let file = tree.building_order[pos] as usize;
                let b = &city.buildings[file];
                let f = &files[file];
                let side = b.bucket as u32 + 1;
                let inset = PLOT_INSET * side as f32;
                let [x, y] = world_xy(b.col, b.row + side);
                let (x, y) = ((x - ax) as f32, (y - ay) as f32);
                let min = [x + inset, y + inset];
                let max = [x + side as f32 - inset, y + side as f32 - inset];
                let height = shape_height(f.shape, b.height);
                let rgb = building_colour(f.unit, b.height);
                let weighed = f.shape != Shape::Ghost;
                let m = b.module as usize;
                if m_stamp[m] != i as u32 {
                    m_stamp[m] = i as u32;
                    m_slot[m] = m_acc.len() as u32;
                    m_acc.push(Merge::new());
                    m_ids.push(plate_of[m]);
                    m_picks.push(pick::word(PickKind::Module, m as u32));
                    if node.is_leaf() {
                        leaf_parts[m] += 1;
                    }
                }
                m_acc[m_slot[m] as usize].add(min, max, height, rgb, weighed);
                let d = city.modules[m].parent as usize;
                if d_stamp[d] != i as u32 {
                    d_stamp[d] = i as u32;
                    d_slot[d] = d_acc.len() as u32;
                    d_acc.push(Merge::new());
                    d_picks.push(pick::word(PickKind::District, d as u32));
                }
                d_acc[d_slot[d] as usize].add(min, max, height, rgb, weighed);
                if has_regions {
                    let r = region_key(city, d);
                    if r_stamp[r] != i as u32 {
                        r_stamp[r] = i as u32;
                        r_slot[r] = r_acc.len() as u32;
                        r_acc.push(Merge::new());
                        r_picks.push(region_pick(city, r));
                    }
                    r_acc[r_slot[r] as usize].add(min, max, height, rgb, weighed);
                }
            }
            let m_start = module_blocks.len() as u32;
            module_blocks.extend(m_acc.iter().zip(&m_picks).map(|(acc, &pick)| BlockRecord {
                pick,
                ..acc.finish()
            }));
            module_block_plates.extend_from_slice(&m_ids);
            let d_start = district_blocks.len() as u32;
            district_blocks.extend(d_acc.iter().zip(&d_picks).map(|(acc, &pick)| BlockRecord {
                pick,
                ..acc.finish()
            }));
            let r_start = region_blocks.len() as u32;
            region_blocks.extend(r_acc.iter().zip(&r_picks).map(|(acc, &pick)| BlockRecord {
                pick,
                ..acc.finish()
            }));
            nodes.push(SceneNode {
                bounds: bounds[i],
                anchor: anchors[i],
                region_blocks: Span::new(r_start, region_blocks.len() as u32),
                district_blocks: Span::new(d_start, district_blocks.len() as u32),
                module_blocks: Span::new(m_start, module_blocks.len() as u32),
                building_spans: spans_of(node.buildings),
            });
        }
        let split_modules = leaf_parts.iter().filter(|&&p| p > 1).count() as u32;

        let plates = plates(input, &tree);

        SceneData {
            tree,
            nodes,
            anchor_depth,
            buildings,
            module_blocks,
            module_block_plates,
            district_blocks,
            region_blocks,
            region_plates: plates.regions,
            district_plates: plates.districts,
            module_plates: plates.modules,
            split_modules,
            pick_nodes: PickNodes::of(city),
        }
    }

    /// World origin (x, y, z) of a tile's local positions.
    #[must_use]
    pub fn anchor_origin(&self, node: u32) -> [f64; 3] {
        let a = self.nodes[node as usize].anchor;
        let r = self.tree.nodes[a as usize].rect;
        let [x, y] = world_xy(r.col, r.row);
        [x, y, 0.0]
    }

    /// Range of `shape`'s array in [`SceneData::buildings`] that a tile
    /// draws at building level.
    #[must_use]
    pub fn shape_span(&self, node: u32, shape: Shape) -> Span {
        self.nodes[node as usize].building_spans[shape.index()]
    }

    /// Instance range a tile draws at `rep`. For [`Rep::Buildings`] it is
    /// the tile's range in tile order over all shapes: its length is the
    /// tile's building count; [`SceneData::shape_span`] gives the ranges of
    /// the shape arrays.
    #[must_use]
    pub fn span(&self, node: u32, rep: Rep) -> Span {
        let n = &self.nodes[node as usize];
        match rep {
            Rep::Regions => n.region_blocks,
            Rep::Districts => n.district_blocks,
            Rep::Modules => n.module_blocks,
            Rep::Buildings => self.tree.nodes[node as usize].buildings,
        }
    }

    /// Whether a tile may draw at `rep`. Building ranges above the anchor
    /// depth would span several anchors, so those tiles split instead.
    #[must_use]
    pub fn allows(&self, node: u32, rep: Rep) -> bool {
        rep != Rep::Buildings || self.tree.nodes[node as usize].depth >= self.anchor_depth
    }

    /// Whether the city has regions: selection then starts from region
    /// blocks (SDD 4.1, 21: "Systems level shows regions first").
    #[must_use]
    pub fn has_regions(&self) -> bool {
        !self.region_plates.is_empty()
    }

    /// The coarsest level of detail selection starts from.
    #[must_use]
    pub fn coarsest_rep(&self) -> Rep {
        if self.has_regions() {
            Rep::Regions
        } else {
            Rep::Districts
        }
    }

    /// Buildings over all shape arrays: one per file.
    #[must_use]
    pub fn building_count(&self) -> usize {
        self.buildings.iter().map(Vec::len).sum()
    }

    /// Approximate heap size in bytes, tree included.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        self.tree.heap_bytes()
            + self.nodes.capacity() * size_of::<SceneNode>()
            + self
                .buildings
                .iter()
                .map(|b| b.capacity() * size_of::<BuildingRecord>())
                .sum::<usize>()
            + self.module_block_plates.capacity() * size_of::<u32>()
            + self.pick_nodes.heap_bytes()
            + (self.module_blocks.capacity()
                + self.district_blocks.capacity()
                + self.region_blocks.capacity()
                + self.region_plates.capacity()
                + self.district_plates.capacity()
                + self.module_plates.capacity())
                * size_of::<BlockRecord>()
    }
}
