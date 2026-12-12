//! The M0 scene (one array per kind over one tile tree) and its selection,
//! copied from `main` before #102 and frozen: the reference the chunked
//! scene is checked against.
#![allow(dead_code, clippy::all, clippy::pedantic)]

pub mod data {
    //! M0 (#100) scene data, frozen as the reference for #102.
    //! Prebuilt instance data for every tile at four levels of detail, with
    //! buildings in one array per shape.

    use atlas_layout::{Container, Span, TileTree};
    use atlas_scene::{
        ANCHOR_CELLS, Aabb, BlockRecord, BuildingRecord, DISTRICT_COLOURS, DISTRICT_PLATE_Z,
        FLAT_HEIGHT, GHOST_BLOCK_RGB, GHOST_HEIGHT, LENS_MAX_HEIGHT, MODULE_PLATE_Z, PLOT_INSET,
        REGION_PLATE_Z, Rep, SHAPE_COUNT, SceneInput, Shape, pack_rgba,
    };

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
    fn shape_height(shape: Shape, lens: f32) -> f32 {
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

    fn plate(rect: atlas_layout::Rect, inset: f32, z: f32, rgb: [u8; 3]) -> BlockRecord {
        let [x, y] = world_xy(rect.col, rect.row + rect.h);
        BlockRecord {
            local_xy: [x as f32 + inset, y as f32 + inset],
            size: [
                (rect.w as f32 - 2.0 * inset).max(0.0),
                (rect.h as f32 - 2.0 * inset).max(0.0),
            ],
            height: z,
            color: pack_rgba(rgb[0], rgb[1], rgb[2], 255),
            pick: 0,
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
    fn region_key(city: &atlas_layout::City, d: usize) -> usize {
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
            .map(|(r, region)| plate(region.rect, 0.5, REGION_PLATE_Z, plate_rgb(r as u32, 0.07)))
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
                    }
                    d_acc[d_slot[d] as usize].add(min, max, height, rgb, weighed);
                    if has_regions {
                        let r = region_key(city, d);
                        if r_stamp[r] != i as u32 {
                            r_stamp[r] = i as u32;
                            r_slot[r] = r_acc.len() as u32;
                            r_acc.push(Merge::new());
                        }
                        r_acc[r_slot[r] as usize].add(min, max, height, rgb, weighed);
                    }
                }
                let m_start = module_blocks.len() as u32;
                module_blocks.extend(m_acc.iter().map(Merge::finish));
                module_block_plates.extend_from_slice(&m_ids);
                let d_start = district_blocks.len() as u32;
                district_blocks.extend(d_acc.iter().map(Merge::finish));
                let r_start = region_blocks.len() as u32;
                region_blocks.extend(r_acc.iter().map(Merge::finish));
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
                + (self.module_blocks.capacity()
                    + self.district_blocks.capacity()
                    + self.region_blocks.capacity()
                    + self.region_plates.capacity()
                    + self.district_plates.capacity()
                    + self.module_plates.capacity())
                    * size_of::<BlockRecord>()
        }
    }
}

pub mod select {
    //! M0 (#100) selection, frozen as the reference for #102.
    //! Per-frame selection: which tiles to draw at which level of detail, under
    //! hard caps on instances and draw calls (SDD 18.5, 19; decision 0004).

    use std::cmp::Reverse;
    use std::collections::{BTreeMap, BinaryHeap};

    use atlas_layout::Span;
    use atlas_scene::{Caps, LodParams, RESERVED_DRAWS, Rep, SHAPE_COUNT, Shape, View, Visibility};

    use super::data::SceneData;

    /// What a batch draws.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum BatchKind {
        /// A range of one shape's array in [`SceneData::buildings`].
        Buildings(Shape),
        /// A range of [`SceneData::module_blocks`].
        ModuleBlocks,
        /// A range of [`SceneData::district_blocks`].
        DistrictBlocks,
        /// A range of [`SceneData::region_blocks`].
        RegionBlocks,
        /// A range of [`SceneData::region_plates`].
        RegionPlates,
        /// A range of [`SceneData::district_plates`].
        DistrictPlates,
        /// A range of [`SceneData::module_plates`].
        ModulePlates,
    }

    /// One draw: a contiguous range of one array, positioned at `origin`.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct SceneBatch {
        pub kind: BatchKind,
        /// World position (cells) that the instances' local positions are
        /// relative to.
        pub origin: [f64; 3],
        pub range: Span,
    }

    /// Counts for the frame meter.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct SelectionStats {
        /// Buildings plus merged blocks: what the instance cap limits.
        pub instances: u32,
        pub buildings: u32,
        pub module_blocks: u32,
        pub district_blocks: u32,
        pub region_blocks: u32,
        /// Plates drawn; not counted as instances.
        pub plate_instances: u32,
        /// Every draw this selection asks for: ground, plates, batches.
        pub draw_calls: u32,
        /// Building draws of each shape, by [`Shape::index`].
        pub draws_by_shape: [u32; SHAPE_COUNT],
        /// Tiles drawn (before merging into batches).
        pub tiles: u32,
        /// Tiles examined.
        pub visited: u32,
        /// True when a cap stopped some refinement.
        pub capped: bool,
    }

    /// No level recorded for a tile in [`Selection::levels`].
    const NONE: u8 = u8::MAX;

    /// The result of [`select`].
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct Selection {
        /// Building and merged-block draws.
        pub batches: Vec<SceneBatch>,
        /// Plate draws: all region plates (when the city has regions), all
        /// district plates, then runs of module plates. The ground is one more
        /// draw, always.
        pub plates: Vec<SceneBatch>,
        /// The tiles drawn and their level, in node order.
        pub cut: Vec<(u32, Rep)>,
        pub stats: SelectionStats,
        /// Per tile, the finest level drawn at or below it this frame, or
        /// [`u8::MAX`]. Fed back as `previous` for hysteresis.
        levels: Vec<u8>,
        /// Per tile, the coarsest level drawn at or below it, or [`u8::MAX`].
        coarsest: Vec<u8>,
    }

    impl Selection {
        /// The finest level drawn at or below tile `node`, if any.
        #[must_use]
        pub fn level(&self, node: u32) -> Option<Rep> {
            let l = self.levels.get(node as usize).copied()?;
            Rep::ALL.get(usize::from(l)).copied()
        }
    }

    /// Orders tiles by priority, then by index for determinism.
    type Queue = BinaryHeap<(u64, Reverse<u32>)>;

    /// The building draws of the tiles drawn at building level, counted
    /// exactly: per shape, a tile's non-empty range joins the range that ends
    /// where it starts if both share an anchor, as [`finish`] merges them.
    /// Draws are ranges minus joins.
    #[derive(Default)]
    struct Runs {
        /// Per shape: start of each range drawn, to its anchor.
        by_start: [BTreeMap<u32, u32>; SHAPE_COUNT],
        /// Per shape: end of each range drawn, to its anchor.
        by_end: [BTreeMap<u32, u32>; SHAPE_COUNT],
        ranges: u32,
        joins: u32,
    }

    impl Runs {
        fn draws(&self) -> u32 {
            self.ranges - self.joins
        }

        /// Adds every non-empty shape range of tile `node`.
        fn add(&mut self, scene: &SceneData, node: u32) {
            let anchor = scene.nodes[node as usize].anchor;
            for (s, r) in scene.nodes[node as usize].building_spans.iter().enumerate() {
                if r.is_empty() {
                    continue;
                }
                self.ranges += 1;
                self.joins += u32::from(self.by_end[s].get(&r.start) == Some(&anchor));
                self.joins += u32::from(self.by_start[s].get(&r.end) == Some(&anchor));
                self.by_start[s].insert(r.start, anchor);
                self.by_end[s].insert(r.end, anchor);
            }
        }

        /// Removes what [`Runs::add`] added for tile `node`.
        fn remove(&mut self, scene: &SceneData, node: u32) {
            let anchor = scene.nodes[node as usize].anchor;
            for (s, r) in scene.nodes[node as usize].building_spans.iter().enumerate() {
                if r.is_empty() {
                    continue;
                }
                self.by_start[s].remove(&r.start);
                self.by_end[s].remove(&r.end);
                self.ranges -= 1;
                self.joins -= u32::from(self.by_end[s].get(&r.start) == Some(&anchor));
                self.joins -= u32::from(self.by_start[s].get(&r.end) == Some(&anchor));
            }
        }
    }

    /// Draws of the cut so far: one per tile drawn as merged blocks, and the
    /// exact merged building draws.
    struct Draws {
        block_tiles: u32,
        runs: Runs,
    }

    impl Draws {
        fn total(&self) -> u32 {
            self.block_tiles + self.runs.draws()
        }

        fn add(&mut self, scene: &SceneData, node: u32, rep: Rep) {
            if rep == Rep::Buildings {
                self.runs.add(scene, node);
            } else {
                self.block_tiles += 1;
            }
        }

        fn remove(&mut self, scene: &SceneData, node: u32, rep: Rep) {
            if rep == Rep::Buildings {
                self.runs.remove(scene, node);
            } else {
                self.block_tiles -= 1;
            }
        }
    }

    struct Ctx<'a> {
        scene: &'a SceneData,
        view: &'a View,
        lod: &'a LodParams,
        prev: Option<&'a Selection>,
    }

    impl Ctx<'_> {
        fn prev_level(&self, node: u32) -> u8 {
            self.prev
                .and_then(|p| p.levels.get(node as usize).copied())
                .unwrap_or(NONE)
        }

        fn prev_coarsest(&self, node: u32) -> u8 {
            self.prev
                .and_then(|p| p.coarsest.get(node as usize).copied())
                .unwrap_or(NONE)
        }

        /// Finest level wanted at scale `px` (pixels per cell), with hysteresis
        /// against the previous frame's level at this tile.
        fn wanted(&self, px: f64, prev: u8) -> Rep {
            let keep = 1.0 - self.lod.hysteresis;
            let t = |rep: Rep, threshold: f64| {
                if prev != NONE && prev >= rep as u8 {
                    threshold * keep
                } else {
                    threshold
                }
            };
            if px >= t(Rep::Buildings, self.lod.building_px_per_cell) {
                Rep::Buildings
            } else if px >= t(Rep::Modules, self.lod.module_px_per_cell) {
                Rep::Modules
            } else if px >= t(Rep::Districts, self.lod.district_px_per_cell) {
                Rep::Districts
            } else {
                Rep::Regions
            }
        }

        /// Priority of a tile: its size on screen at its nearest point, raised
        /// by the hysteresis factor if it was refined last frame.
        fn priority(&self, node: u32, rep: Rep) -> u64 {
            let b = &self.scene.nodes[node as usize].bounds;
            let (near, _) = self.view.distance_range(b);
            let side = f64::from(self.scene.tree.nodes[node as usize].rect.w);
            let mut p = side * self.view.px_per_cell(near);
            let prev = self.prev_level(node);
            if prev != NONE && prev > rep as u8 {
                p *= 1.0 + self.lod.hysteresis;
            }
            // Positive finite floats order like their bit patterns.
            if p.is_finite() && p > 0.0 {
                p.to_bits()
            } else if p > 0.0 {
                f64::MAX.to_bits()
            } else {
                0
            }
        }
    }

    /// Picks the tiles to draw and their level of detail for one frame.
    ///
    /// Starts from merged region blocks of the whole visible city (district
    /// blocks when the city has no regions) and refines
    /// the tile that is largest on screen first: a tile that wants more detail
    /// everywhere moves one level finer, one that wants it only in part splits
    /// into its visible children, and a partly visible tile at module level or
    /// finer splits to drop what is out of view. A step is taken only if both
    /// caps still hold afterwards; otherwise the coarser form stays. A tile at
    /// building level costs one draw per shape it holds, except where its range
    /// of a shape joins a neighbour's into one draw; merged block tiles cost one
    /// draw each. Pure and deterministic: the same inputs give the same
    /// selection.
    ///
    /// `previous` is the last frame's selection, for hysteresis.
    ///
    /// Limit: the coarsest form is one merged block per region part (district
    /// part without regions), so if those alone exceed `caps.instances`,
    /// nothing but the ground is drawn and `stats.capped` is set. The 1,000,000
    /// building synthetic city has 206 districts and no regions.
    #[must_use]
    pub fn select(
        scene: &SceneData,
        view: &View,
        caps: Caps,
        lod: &LodParams,
        previous: Option<&Selection>,
    ) -> Selection {
        let ctx = Ctx {
            scene,
            view,
            lod,
            prev: previous,
        };
        let tree = &scene.tree;
        let n_nodes = tree.nodes.len();
        // Level of each tile in the cut, or NONE.
        let mut rep_of: Vec<u8> = vec![NONE; n_nodes];
        let mut stats = SelectionStats::default();
        let reserved = RESERVED_DRAWS + u32::from(scene.has_regions());
        let draw_budget = caps.draw_calls.saturating_sub(reserved);

        let count = |node: u32, rep: Rep| scene.span(node, rep).len();
        let mut instances: u32 = 0;
        let mut tiles: u32 = 0;
        let mut draws = Draws {
            block_tiles: 0,
            runs: Runs::default(),
        };
        let mut queue: Queue = BinaryHeap::new();

        let root_vis = view.classify(&scene.nodes[0].bounds);
        stats.visited = 1;
        let start = scene.coarsest_rep();
        if root_vis != Visibility::Outside {
            let c = count(0, start);
            if c <= caps.instances && draw_budget >= 1 {
                rep_of[0] = start as u8;
                instances = c;
                tiles = 1;
                draws.add(scene, 0, start);
                queue.push((ctx.priority(0, start), Reverse(0)));
            } else {
                stats.capped = true;
            }
        }

        let mut kids: Vec<u32> = Vec::with_capacity(4);
        while let Some((_, Reverse(node))) = queue.pop() {
            let rep = Rep::ALL[usize::from(rep_of[node as usize])];
            let tn = &tree.nodes[node as usize];
            let sn = &scene.nodes[node as usize];
            let (near, far) = view.distance_range(&sn.bounds);
            let prev = ctx.prev_level(node);
            let want_near = ctx.wanted(view.px_per_cell(near), prev);
            // Moving the whole tile finer keeps the hysteresis bonus only if all
            // of it was at least that fine last frame.
            let want_far = ctx.wanted(view.px_per_cell(far), ctx.prev_coarsest(node));
            let vis = view.classify(&sn.bounds);

            enum Step {
                Finer(Rep),
                Split,
            }
            let finer = rep.finer().filter(|&f| scene.allows(node, f));
            let step = if want_near > rep {
                match finer {
                    Some(f) if tn.is_leaf() || want_far > rep => Some(Step::Finer(f)),
                    _ if !tn.is_leaf() => Some(Step::Split),
                    _ => None,
                }
            } else if !tn.is_leaf() && vis == Visibility::Partial && rep >= Rep::Modules {
                Some(Step::Split)
            } else {
                None
            };

            // A tile that cannot afford the finer level as a whole splits, so
            // its nearer children can still get it.
            let mut split = matches!(step, Some(Step::Split));
            if let Some(Step::Finer(f)) = step {
                let after = instances - count(node, rep) + count(node, f);
                draws.remove(scene, node, rep);
                draws.add(scene, node, f);
                if after <= caps.instances && draws.total() <= draw_budget {
                    instances = after;
                    rep_of[node as usize] = f as u8;
                    queue.push((ctx.priority(node, f), Reverse(node)));
                } else {
                    draws.remove(scene, node, f);
                    draws.add(scene, node, rep);
                    if tn.is_leaf() {
                        stats.capped = true;
                    } else {
                        split = true;
                    }
                }
            }
            if split {
                kids.clear();
                let mut added = 0u32;
                for c in tn.children().start..tn.children().end {
                    stats.visited += 1;
                    if view.classify(&scene.nodes[c as usize].bounds) != Visibility::Outside {
                        kids.push(c);
                        added += count(c, rep);
                    }
                }
                let after = instances - count(node, rep) + added;
                let after_tiles = tiles - 1 + kids.len() as u32;
                draws.remove(scene, node, rep);
                for &c in &kids {
                    draws.add(scene, c, rep);
                }
                if after <= caps.instances && draws.total() <= draw_budget {
                    instances = after;
                    tiles = after_tiles;
                    rep_of[node as usize] = NONE;
                    for &c in &kids {
                        rep_of[c as usize] = rep as u8;
                        queue.push((ctx.priority(c, rep), Reverse(c)));
                    }
                } else {
                    for &c in &kids {
                        draws.remove(scene, c, rep);
                    }
                    draws.add(scene, node, rep);
                    stats.capped = true;
                }
            }
        }

        let planned = draws.runs.draws();
        let sel = finish(scene, caps, rep_of, instances, tiles, stats);
        debug_assert_eq!(
            sel.stats.draws_by_shape.iter().sum::<u32>(),
            planned,
            "building draws counted exactly"
        );
        debug_assert!(sel.batches.len() as u32 <= draws.total());
        sel
    }

    /// Turns the cut into merged batches, plates and the level map.
    fn finish(
        scene: &SceneData,
        caps: Caps,
        rep_of: Vec<u8>,
        instances: u32,
        tiles: u32,
        mut stats: SelectionStats,
    ) -> Selection {
        let tree = &scene.tree;
        let mut cut: Vec<(u32, Rep)> = Vec::with_capacity(tiles as usize);
        for (i, &r) in rep_of.iter().enumerate() {
            if r != NONE {
                cut.push((i as u32, Rep::ALL[r as usize]));
            }
        }

        // Batches: per shape array and per block level, sort ranges by start,
        // merge touching ranges that share an anchor.
        let mut batches = Vec::new();
        let kinds = Shape::ALL.map(BatchKind::Buildings).into_iter().chain([
            BatchKind::ModuleBlocks,
            BatchKind::DistrictBlocks,
            BatchKind::RegionBlocks,
        ]);
        for kind in kinds {
            let (rep, range): (Rep, &dyn Fn(u32) -> Span) = match kind {
                BatchKind::Buildings(shape) => {
                    (Rep::Buildings, &move |n| scene.shape_span(n, shape))
                }
                BatchKind::ModuleBlocks => (Rep::Modules, &|n| scene.span(n, Rep::Modules)),
                BatchKind::RegionBlocks => (Rep::Regions, &|n| scene.span(n, Rep::Regions)),
                _ => (Rep::Districts, &|n| scene.span(n, Rep::Districts)),
            };
            let mut runs: Vec<(Span, u32)> = cut
                .iter()
                .filter(|c| c.1 == rep)
                .map(|&(n, _)| (range(n), scene.nodes[n as usize].anchor))
                .filter(|(s, _)| !s.is_empty())
                .collect();
            runs.sort_unstable_by_key(|(s, _)| s.start);
            let mut current: Option<(Span, u32)> = None;
            for (s, anchor) in runs {
                match &mut current {
                    Some((cs, ca)) if *ca == anchor && cs.end == s.start => cs.end = s.end,
                    _ => {
                        if let Some((cs, ca)) = current.take() {
                            batches.push(batch(scene, kind, cs, ca));
                        }
                        current = Some((s, anchor));
                    }
                }
            }
            if let Some((cs, ca)) = current {
                batches.push(batch(scene, kind, cs, ca));
            }
        }

        // Plates: every district plate in one draw. Module plates for the
        // modules that have buildings in a tile drawn at building level (module
        // blocks already cover their own ground), as runs of the Morton-ordered
        // plate array. The runs use the draws left over after the batches, at
        // least the one reserved; when there are too many, the smallest gaps
        // between runs are filled in.
        let mut plates = Vec::new();
        if !cut.is_empty() && !scene.region_plates.is_empty() {
            plates.push(SceneBatch {
                kind: BatchKind::RegionPlates,
                origin: [0.0; 3],
                range: Span::new(0, scene.region_plates.len() as u32),
            });
        }
        if !cut.is_empty() && !scene.district_plates.is_empty() {
            plates.push(SceneBatch {
                kind: BatchKind::DistrictPlates,
                origin: [0.0; 3],
                range: Span::new(0, scene.district_plates.len() as u32),
            });
        }
        let mut wanted: Vec<u32> = Vec::new();
        for &(n, r) in &cut {
            if r == Rep::Buildings {
                let blocks = scene.nodes[n as usize].module_blocks;
                wanted.extend_from_slice(&scene.module_block_plates[blocks.range()]);
            }
        }
        wanted.sort_unstable();
        wanted.dedup();
        let mut runs: Vec<Span> = Vec::new();
        for &p in &wanted {
            match runs.last_mut() {
                Some(r) if r.end == p => r.end = p + 1,
                _ => runs.push(Span::new(p, p + 1)),
            }
        }
        let used = 1 + plates.len() as u32 + batches.len() as u32;
        let room = caps.draw_calls.saturating_sub(used).max(1) as usize;
        if runs.len() > room {
            // Keep the `room - 1` widest gaps open; fill in the rest.
            let mut gaps: Vec<(u32, usize)> = runs
                .windows(2)
                .enumerate()
                .map(|(i, w)| (w[1].start - w[0].end, i))
                .collect();
            gaps.sort_unstable_by_key(|&(g, i)| (std::cmp::Reverse(g), i));
            let mut open: Vec<usize> = gaps[..room - 1].iter().map(|&(_, i)| i).collect();
            open.sort_unstable();
            let mut merged = Vec::with_capacity(room);
            let mut start = 0;
            for &i in &open {
                merged.push(Span::new(runs[start].start, runs[i].end));
                start = i + 1;
            }
            merged.push(Span::new(runs[start].start, runs[runs.len() - 1].end));
            runs = merged;
        }
        for range in runs {
            plates.push(SceneBatch {
                kind: BatchKind::ModulePlates,
                origin: [0.0; 3],
                range,
            });
        }

        // Finest level at or below each tile: walk the cut, then raise ancestors.
        let mut levels = vec![NONE; tree.nodes.len()];
        for &(n, r) in &cut {
            let mut i = n;
            let r = r as u8;
            loop {
                let l = &mut levels[i as usize];
                if *l != NONE && *l >= r {
                    break;
                }
                *l = r;
                let p = tree.nodes[i as usize].parent;
                if p == atlas_layout::NO_NODE {
                    break;
                }
                i = p;
            }
        }
        // Tiles under a drawn tile take its level: they were shown at it.
        // Parents come before children in node order.
        let mut cover = rep_of.clone();
        for i in 1..tree.nodes.len() {
            if cover[i] == NONE {
                cover[i] = cover[tree.nodes[i].parent as usize];
            }
            if levels[i] == NONE {
                levels[i] = cover[i];
            }
        }
        // Coarsest level at or below each tile: children before parents.
        let mut coarsest = cover;
        for i in (1..tree.nodes.len()).rev() {
            let c = coarsest[i];
            if c != NONE {
                let p = &mut coarsest[tree.nodes[i].parent as usize];
                if *p == NONE || c < *p {
                    *p = c;
                }
            }
        }

        for &(n, r) in &cut {
            let c = scene.span(n, r).len();
            match r {
                Rep::Buildings => stats.buildings += c,
                Rep::Modules => stats.module_blocks += c,
                Rep::Districts => stats.district_blocks += c,
                Rep::Regions => stats.region_blocks += c,
            }
        }
        debug_assert_eq!(
            stats.buildings + stats.module_blocks + stats.district_blocks + stats.region_blocks,
            instances
        );
        for b in &batches {
            if let BatchKind::Buildings(shape) = b.kind {
                stats.draws_by_shape[shape.index()] += 1;
            }
        }
        stats.instances = instances;
        stats.tiles = tiles;
        stats.plate_instances = plates.iter().map(|p| p.range.len()).sum();
        stats.draw_calls = 1 + plates.len() as u32 + batches.len() as u32;

        Selection {
            batches,
            plates,
            cut,
            stats,
            levels,
            coarsest,
        }
    }

    fn batch(scene: &SceneData, kind: BatchKind, range: Span, anchor: u32) -> SceneBatch {
        SceneBatch {
            kind,
            origin: scene.anchor_origin(anchor),
            range,
        }
    }
}
