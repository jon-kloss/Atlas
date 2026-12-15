//! Prebuilt instance data for every tile at four levels of detail, with
//! buildings in one array per shape, split into chunks by anchor tile
//! (#102, SDD 18.5, 19).
//!
//! The tile quadtree (SDD 18.5) is cut at the anchor depth. Each anchor tile
//! with buildings is a [`SceneChunk`]: its subtree, its building order, and
//! its own instance arrays (seven shape arrays and three merged-block
//! arrays). The few tiles above the anchor depth (the "top") draw merged
//! blocks only; their blocks are folded from the chunks' anchor tiles. An
//! update rebuilds only the chunks it touches and shares the others by
//! `Arc` ([`SceneData::rebuild`]); one draw never spans two anchors, so it
//! never spans two chunks.
//!
//! Chunk subtrees are built with [`TileTree::build`] on the anchor's own
//! buildings, so each has the shape of the same subtree of one tree over the
//! whole city, minus tiles that hold no building (those draw nothing).

use std::sync::Arc;

use atlas_layout::{Building, City, Container, NO_NODE, Rect, Span, TileNode, TileTree};

use crate::ids::BuildingIds;
use crate::input::{SHAPE_COUNT, SceneInput, Shape};
use crate::paged::Paged;
use crate::pick::{self, PickKind, PickNodes};
use crate::view::Aabb;

/// Buildings are drawn inset from each plot edge by this fraction of the plot
/// side (SDD 4.3). Same value as the renderer's `PLOT_INSET`.
pub const PLOT_INSET: f32 = 0.12;

/// Instance positions are stored relative to an anchor tile at least this
/// many cells wide, so they stay small for 32-bit floats while neighbouring
/// tiles under one anchor can still be drawn in one call. Each anchor tile is
/// one chunk.
pub const ANCHOR_CELLS: u32 = 1024;

/// The chunk id of the arrays that belong to no anchor: the merged blocks of
/// the tiles above the anchor depth, and the plates. Also
/// [`SceneNode::chunk`] of a tile above the anchor depth.
pub const TOP_CHUNK: u32 = u32::MAX;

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

/// One building, positioned relative to its chunk's anchor. Same fields as
/// the renderer's building instance with a single lens set: `local_xy` is
/// the plot's south-west corner, `footprint` the plot side; the renderer
/// insets.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BuildingRecord {
    pub local_xy: [f32; 2],
    pub footprint: f32,
    pub height: f32,
    /// Packed sRGB, red in the lowest byte.
    pub color: u32,
    /// The file's stable building id ([`SceneData::ids`], #234): its pick
    /// id. [`SceneData::file_of`] gives its index in
    /// [`atlas_layout::City::buildings`] (and in [`SceneInput::files`]).
    pub id: u32,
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
    /// for ([`crate::pick`], #109).
    pub pick: u32,
}

/// Per-tile data, parallel to [`SceneData::tiles`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneNode {
    /// Everything this tile draws at any level: plots and full height.
    /// Heights are the worst case over every lens ([`LENS_MAX_HEIGHT`] for
    /// shapes a lens raises), so the bounds stay valid whichever lens set is
    /// active and need no update when it changes.
    pub bounds: Aabb,
    /// The tile whose north-west corner is the origin of this tile's local
    /// positions: itself above and at the anchor depth, else its chunk's
    /// anchor tile.
    pub anchor: u32,
    /// Index in [`SceneData::chunks`] of the chunk this tile belongs to, or
    /// [`TOP_CHUNK`] for a tile above the anchor depth. Every range below is
    /// in that chunk's arrays (the top's for [`TOP_CHUNK`]).
    pub chunk: u32,
    /// Range of the region blocks; empty when the city has no regions.
    pub region_blocks: Span,
    /// Range of the district blocks.
    pub district_blocks: Span,
    /// Range of the module blocks.
    pub module_blocks: Span,
    /// Range of each shape's array in [`SceneChunk::buildings`]; empty
    /// above the anchor depth. Empty ranges sit where the shape's next
    /// building would, so ranges of neighbouring tiles always touch.
    pub building_spans: [Span; SHAPE_COUNT],
}

/// Accumulates one merged block. Ghosts widen the block to their plot but
/// are left out of its height and colour (SDD 21: left out of metrics).
///
/// The extremes are kept as exact world values (`f64`: an integer cell plus
/// an `f32` inset), so a block is placed exactly the same whichever anchor it
/// is finished against.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Merge {
    min: [f64; 2],
    max: [f64; 2],
    area: f32,
    height_area: f32,
    rgb_area: [f32; 3],
}

impl Merge {
    fn new() -> Self {
        Merge {
            min: [f64::INFINITY; 2],
            max: [f64::NEG_INFINITY; 2],
            area: 0.0,
            height_area: 0.0,
            rgb_area: [0.0; 3],
        }
    }

    /// Adds a building whose inset footprint is `min..max` (world, exact)
    /// and `local_area` (computed from its anchor-local corners).
    fn add(
        &mut self,
        min: [f64; 2],
        max: [f64; 2],
        local_area: f32,
        height: f32,
        rgb: [u8; 3],
        weighed: bool,
    ) {
        for i in 0..2 {
            self.min[i] = self.min[i].min(min[i]);
            self.max[i] = self.max[i].max(max[i]);
        }
        if !weighed {
            return;
        }
        let a = local_area;
        self.area += a;
        self.height_area += height * a;
        for i in 0..3 {
            self.rgb_area[i] += f32::from(rgb[i]) * a;
        }
    }

    /// Adds another block's buildings.
    fn absorb(&mut self, o: &Merge) {
        for i in 0..2 {
            self.min[i] = self.min[i].min(o.min[i]);
            self.max[i] = self.max[i].max(o.max[i]);
        }
        self.area += o.area;
        self.height_area += o.height_area;
        for i in 0..3 {
            self.rgb_area[i] += o.rgb_area[i];
        }
    }

    /// Area-weighted mean height and colour over the bounding box, relative
    /// to the anchor corner `origin` (world). A block of ghosts only is a
    /// flat grey outline.
    fn finish(&self, origin: [f64; 2], pick: u32) -> BlockRecord {
        let lo = [
            (self.min[0] - origin[0]) as f32,
            (self.min[1] - origin[1]) as f32,
        ];
        let hi = [
            (self.max[0] - origin[0]) as f32,
            (self.max[1] - origin[1]) as f32,
        ];
        let size = [hi[0] - lo[0], hi[1] - lo[1]];
        if self.area <= 0.0 {
            let c = GHOST_BLOCK_RGB;
            return BlockRecord {
                local_xy: lo,
                size,
                height: GHOST_HEIGHT,
                color: pack_rgba(c[0], c[1], c[2], 255),
                pick,
            };
        }
        let a = self.area;
        let c = self
            .rgb_area
            .map(|v| (v / a).round().clamp(0.0, 255.0) as u8);
        BlockRecord {
            local_xy: lo,
            size,
            height: self.height_area / a,
            color: pack_rgba(c[0], c[1], c[2], 255),
            pick,
        }
    }
}

/// The merged blocks of a chunk's anchor tile before they are finished, by
/// key (module, district, region key), in block order: what the tiles above
/// fold.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RootMerges {
    pub modules: Vec<(u32, Merge)>,
    pub districts: Vec<(u32, Merge)>,
    pub regions: Vec<(u32, Merge)>,
}

/// One anchor tile's subtree and its instance arrays.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneChunk {
    /// Morton code of the anchor tile among the tiles at the anchor depth:
    /// stable while the root square and the anchor depth are. The chunk id
    /// of its arrays ([`crate::ArrayId::chunk`]).
    pub key: u32,
    /// The anchor tile's square, in city cells.
    pub rect: Rect,
    /// The subtree, level by level, Morton order within a level; tile 0 is
    /// the anchor. Rectangles in city cells; `parent` and `first_child` are
    /// chunk-local; `buildings` ranges are of `ids`; `modules` and
    /// `districts` are empty.
    pub tiles: Vec<TileNode>,
    /// Per tile: bounds, block and shape ranges (in this chunk's arrays).
    /// `anchor` and `chunk` are set when the chunk joins a [`SceneData`].
    pub nodes: Vec<SceneNode>,
    /// Stable building ids ([`SceneData::ids`]) in tile order.
    pub ids: Vec<u32>,
    /// One array per [`Shape`] (indexed by [`Shape::index`]), each in tile
    /// order, relative to the anchor.
    pub buildings: [Vec<BuildingRecord>; SHAPE_COUNT],
    /// Merged module blocks of every tile, tile by tile, relative to the
    /// anchor.
    pub module_blocks: Vec<BlockRecord>,
    /// For each merged module block, its module's index.
    pub module_block_modules: Vec<u32>,
    pub district_blocks: Vec<BlockRecord>,
    /// Empty when the city has no regions.
    pub region_blocks: Vec<BlockRecord>,
    /// The anchor tile's blocks before finishing.
    pub root: RootMerges,
    /// Modules with buildings in more than one leaf of this chunk, and the
    /// leaves each has here: `(module, leaves)`.
    pub leaf_parts: Vec<(u32, u32)>,
}

/// The merged blocks of the tiles above the anchor depth, tile by tile in
/// tile order, each relative to its own tile. Paged, so an update that
/// changes a few blocks copies only their pages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TopBlocks {
    pub module_blocks: Paged<BlockRecord>,
    /// Per module block, its module.
    pub module_keys: Arc<[u32]>,
    pub district_blocks: Paged<BlockRecord>,
    /// Per district block, its district.
    pub district_keys: Arc<[u32]>,
    pub region_blocks: Paged<BlockRecord>,
    /// Per region block, its region key.
    pub region_keys: Arc<[u32]>,
    /// The blocks before finishing, per kind (module, district, region).
    pub merges: [Paged<Merge>; 3],
    /// Per kind, the first block of each tile above the anchor depth (one
    /// more entry at the end).
    pub tile_starts: [Arc<[u32]>; 3],
}

impl TopBlocks {
    fn records_mut(&mut self, kind: usize) -> &mut Paged<BlockRecord> {
        match kind {
            0 => &mut self.module_blocks,
            1 => &mut self.district_blocks,
            _ => &mut self.region_blocks,
        }
    }

    /// The blocks of one kind (0 module, 1 district, 2 region).
    #[must_use]
    pub fn records(&self, kind: usize) -> &Paged<BlockRecord> {
        match kind {
            0 => &self.module_blocks,
            1 => &self.district_blocks,
            _ => &self.region_blocks,
        }
    }

    /// The top tile that holds block `b` of `kind`.
    fn tile_of(&self, kind: usize, b: usize) -> usize {
        self.tile_starts[kind].partition_point(|&s| s as usize <= b) - 1
    }

    fn keys(&self, kind: usize) -> &[u32] {
        match kind {
            0 => &self.module_keys,
            1 => &self.district_keys,
            _ => &self.region_keys,
        }
    }
}

/// Marks "no block".
pub const NO_BLOCK: u32 = u32::MAX;

/// How the blocks above the anchor depth fold from the chunks' anchor
/// tiles, per kind (module, district, region). A top block folds the blocks
/// of the same key in its tile's children.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TopLinks {
    /// Per top block, the start of its children in `children`; one more
    /// entry at the end.
    pub start: [Vec<u32>; 3],
    /// Child blocks as `(chunk index or TOP_CHUNK, block)`, in descending
    /// tile order (the last child first).
    pub children: [Vec<(u32, u32)>; 3],
    /// Per top block, the top block it folds into, or [`NO_BLOCK`].
    pub parent: [Vec<u32>; 3],
    /// Per chunk index, the top block each of its anchor tile's blocks
    /// folds into, or [`NO_BLOCK`].
    pub root_parent: [Vec<Vec<u32>>; 3],
}

impl TopLinks {
    fn new(
        city: &City,
        chunks: &[Arc<SceneChunk>],
        tiles: &[TileNode],
        nodes: &[SceneNode],
        top: &TopBlocks,
        n_top: usize,
    ) -> TopLinks {
        let spaces = [
            city.modules.len(),
            city.districts.len(),
            if city.regions.is_empty() {
                0
            } else {
                city.regions.len() + city.districts.len()
            },
        ];
        let mut out = TopLinks::default();
        for kind in 0..3 {
            let span = |n: &SceneNode| match kind {
                0 => n.module_blocks,
                1 => n.district_blocks,
                _ => n.region_blocks,
            };
            let keys = top.keys(kind);
            let n_blocks = keys.len();
            let mut slot = vec![0u32; spaces[kind]];
            let mut stamp = vec![u32::MAX; spaces[kind]];
            let mut lists: Vec<Vec<(u32, u32)>> = vec![Vec::new(); n_blocks];
            let mut parent = vec![NO_BLOCK; n_blocks];
            let mut root_parent: Vec<Vec<u32>> = chunks
                .iter()
                .map(|c| vec![NO_BLOCK; root_list(&c.root, kind).len()])
                .collect();
            for i in 0..n_top {
                let own = span(&nodes[i]);
                for b in own.start..own.end {
                    let k = keys[b as usize] as usize;
                    slot[k] = b;
                    stamp[k] = i as u32;
                }
                for c in tiles[i].children().range().rev() {
                    let node = &nodes[c];
                    if node.chunk == TOP_CHUNK {
                        let cs = span(node);
                        for b in cs.start..cs.end {
                            let k = keys[b as usize] as usize;
                            if stamp[k] == i as u32 {
                                lists[slot[k] as usize].push((TOP_CHUNK, b));
                                parent[b as usize] = slot[k];
                            }
                        }
                    } else {
                        let ci = node.chunk as usize;
                        for (b, (k, _)) in root_list(&chunks[ci].root, kind).iter().enumerate() {
                            let k = *k as usize;
                            if stamp[k] == i as u32 {
                                lists[slot[k] as usize].push((node.chunk, b as u32));
                                root_parent[ci][b] = slot[k];
                            }
                        }
                    }
                }
            }
            out.start[kind].reserve(n_blocks + 1);
            for l in lists {
                out.start[kind].push(out.children[kind].len() as u32);
                out.children[kind].extend(l);
            }
            out.start[kind].push(out.children[kind].len() as u32);
            out.parent[kind] = parent;
            out.root_parent[kind] = root_parent;
        }
        out
    }
}

/// The anchor tile's blocks of one kind.
fn root_list(r: &RootMerges, kind: usize) -> &[(u32, Merge)] {
    match kind {
        0 => &r.modules,
        1 => &r.districts,
        _ => &r.regions,
    }
}

fn keys_of(list: &[(u32, Merge)]) -> impl Iterator<Item = u32> + '_ {
    list.iter().map(|&(k, _)| k)
}

/// Where a tile sorts in one tree over the whole city: by depth, then
/// Morton order within a level.
fn order_of(t: &TileNode) -> u64 {
    let side = t.rect.w.max(1);
    (u64::from(t.depth) << 32) | u64::from(morton(t.rect.col / side, t.rect.row / side))
}

/// Puts `tiles` and `nodes` in one tree's order: by depth, then Morton
/// order within a level, as one tree over the whole city stores them.
/// Children stay contiguous and parents come first; tiles above the anchor
/// depth stay first and in their order.
fn tree_order(tiles: &mut Vec<TileNode>, nodes: &mut Vec<SceneNode>) {
    let n = tiles.len();
    let mut perm: Vec<u32> = (0..n as u32).collect();
    perm.sort_unstable_by_key(|&i| order_of(&tiles[i as usize]));
    if perm.iter().enumerate().all(|(i, &p)| i as u32 == p) {
        return;
    }
    let mut new_of = vec![0u32; n];
    for (new, &old) in perm.iter().enumerate() {
        new_of[old as usize] = new as u32;
    }
    let remap = |i: u32| {
        if i == NO_NODE {
            NO_NODE
        } else {
            new_of[i as usize]
        }
    };
    let t: Vec<TileNode> = perm
        .iter()
        .map(|&o| {
            let t = tiles[o as usize];
            TileNode {
                parent: remap(t.parent),
                first_child: if t.child_count == 0 {
                    0
                } else {
                    remap(t.first_child)
                },
                ..t
            }
        })
        .collect();
    let s: Vec<SceneNode> = perm
        .iter()
        .map(|&o| {
            let n = nodes[o as usize];
            SceneNode {
                anchor: remap(n.anchor),
                ..n
            }
        })
        .collect();
    *tiles = t;
    *nodes = s;
}

/// Tiles above the anchor depth come first in a scene's tiles.
fn top_count(data: &SceneData) -> usize {
    data.nodes
        .iter()
        .take_while(|n| n.chunk == TOP_CHUNK)
        .count()
}

/// Folds every top tile's blocks from its children, deepest first, and
/// records each tile's block ranges in `nodes`.
fn fold_top(
    city: &City,
    chunks: &[Arc<SceneChunk>],
    tiles: &[TileNode],
    nodes: &mut [SceneNode],
    n_top: usize,
) -> TopBlocks {
    let has_regions = !city.regions.is_empty();
    let mut merges: Vec<RootMerges> = vec![RootMerges::default(); n_top];
    let mut fm = Folder::new(city.modules.len());
    let mut fd = Folder::new(city.districts.len());
    let mut fr = Folder::new(if has_regions {
        city.regions.len() + city.districts.len()
    } else {
        0
    });
    for i in (0..n_top).rev() {
        let kids = tiles[i].children().range();
        let child = |c: usize| -> &RootMerges {
            if c < n_top {
                &merges[c]
            } else {
                &chunks[c - n_top].root
            }
        };
        let lists = |f: fn(&RootMerges) -> &Vec<(u32, Merge)>| -> Vec<&[(u32, Merge)]> {
            kids.clone().map(|c| f(child(c)).as_slice()).collect()
        };
        let tile = i as u32;
        let m = RootMerges {
            modules: fm.fold(tile, &lists(|r| &r.modules)),
            districts: fd.fold(tile, &lists(|r| &r.districts)),
            regions: if has_regions {
                fr.fold(tile, &lists(|r| &r.regions))
            } else {
                Vec::new()
            },
        };
        merges[i] = m;
    }
    let mut top = TopBlocks::default();
    let mut keys: [Vec<u32>; 3] = Default::default();
    let mut starts: [Vec<u32>; 3] = Default::default();
    for (i, m) in merges.iter().enumerate() {
        let r = tiles[i].rect;
        let origin = world_xy(r.col, r.row);
        let mut put = |kind: usize, list: &[(u32, Merge)]| {
            let start = top.merges[kind].len() as u32;
            starts[kind].push(start);
            for &(k, m) in list {
                top.records_mut(kind)
                    .push(m.finish(origin, block_word(kind, k, city.regions.len())));
                keys[kind].push(k);
                top.merges[kind].push(m);
            }
            Span::new(start, top.merges[kind].len() as u32)
        };
        nodes[i].module_blocks = put(0, &m.modules);
        nodes[i].district_blocks = put(1, &m.districts);
        nodes[i].region_blocks = put(2, &m.regions);
    }
    for kind in 0..3 {
        starts[kind].push(top.merges[kind].len() as u32);
    }
    let [mk, dk, rk] = keys;
    top.module_keys = mk.into();
    top.district_keys = dk.into();
    top.region_keys = rk.into();
    top.tile_starts = starts.map(Into::into);
    top
}

/// The top of `prev` with only the blocks above a changed anchor-tile block
/// folded again: `chunks` are `prev`'s with some rebuilt, each anchor tile
/// holding the same keys in the same order, so `prev.links` still hold.
/// Gives exactly what [`fold_top`] gives.
fn refold(prev: &SceneData, chunks: &[Arc<SceneChunk>], tiles: &[TileNode]) -> TopBlocks {
    let mut top = prev.top.clone();
    let links = &prev.links;
    for kind in 0..3 {
        let n = top.merges[kind].len();
        if n == 0 {
            continue;
        }
        let mut marked = vec![false; n];
        let mut any = false;
        for (ci, (new, old)) in chunks.iter().zip(&prev.chunks).enumerate() {
            if Arc::ptr_eq(new, old) {
                continue;
            }
            let (nl, ol) = (root_list(&new.root, kind), root_list(&old.root, kind));
            for (b, ((_, nm), (_, om))) in nl.iter().zip(ol).enumerate() {
                if nm == om {
                    continue;
                }
                let mut p = links.root_parent[kind][ci][b];
                while p != NO_BLOCK && !marked[p as usize] {
                    marked[p as usize] = true;
                    any = true;
                    p = links.parent[kind][p as usize];
                }
            }
        }
        if !any {
            continue;
        }
        // Children have higher indices: fold deepest first, each block's
        // children in tile order, as `fold_top` does.
        for b in (0..n).rev() {
            if !marked[b] {
                continue;
            }
            let kids = &links.children[kind]
                [links.start[kind][b] as usize..links.start[kind][b + 1] as usize];
            let mut m: Option<Merge> = None;
            for &(src, i) in kids.iter().rev() {
                let c = if src == TOP_CHUNK {
                    top.merges[kind][i as usize]
                } else {
                    root_list(&chunks[src as usize].root, kind)[i as usize].1
                };
                match &mut m {
                    None => m = Some(c),
                    Some(x) => x.absorb(&c),
                }
            }
            let m = m.expect("a top block has children");
            top.merges[kind].set(b, m);
            let r = tiles[top.tile_of(kind, b)].rect;
            let word = block_word(kind, top.keys(kind)[b], prev.region_plates.len());
            top.records_mut(kind)
                .set(b, m.finish(world_xy(r.col, r.row), word));
        }
    }
    top
}

/// Instance data for the whole city.
#[derive(Clone, Debug)]
pub struct SceneData {
    /// Side of a leaf tile in cells, a power of two.
    pub leaf_cells: u32,
    /// Side of the root tile in cells, a power of two.
    pub root_cells: u32,
    pub leaf_depth: u8,
    /// Depth of the anchor tiles. Building ranges are only drawn from tiles
    /// at this depth or deeper, so one draw never spans two anchors.
    pub anchor_depth: u8,
    /// Every tile, level by level and in Morton order within a level, as one
    /// tree over the whole city stores them: tiles above the anchor depth
    /// first, the anchor tiles in chunk order. Parents come before children
    /// and children are contiguous. `buildings` is chunk-local at and below the
    /// anchor depth; above it only its length (the tile's building count)
    /// means anything. Tile 0 is the root.
    pub tiles: Vec<TileNode>,
    /// Per tile, parallel to `tiles`.
    pub nodes: Vec<SceneNode>,
    /// One per anchor tile with buildings, by key.
    pub chunks: Vec<Arc<SceneChunk>>,
    /// Blocks of the tiles above the anchor depth.
    pub top: TopBlocks,
    /// How the top's blocks fold from the chunks' anchor tiles; shared
    /// between scenes whose top has the same shape.
    pub links: Arc<TopLinks>,
    /// One plate per region, in region index order, relative to the world
    /// origin; empty when the city has no regions.
    pub region_plates: Vec<BlockRecord>,
    /// One plate per district in `district_order`, relative to the world
    /// origin.
    pub district_plates: Vec<BlockRecord>,
    /// One plate per module in `module_order`, relative to the world origin.
    pub module_plates: Vec<BlockRecord>,
    /// District indices in leaf Morton order of their rectangle's origin.
    pub district_order: Vec<u32>,
    /// Module indices in leaf Morton order of their rectangle's origin.
    pub module_order: Vec<u32>,
    /// Per module, its position in `module_order` (and `module_plates`).
    pub plate_of: Vec<u32>,
    /// How many modules are split over more than one leaf tile.
    pub split_modules: u32,
    /// The node behind every pick word the arrays carry (#109), shared
    /// between snapshots while the city's node ids and `ids` do not change.
    pub pick_nodes: Arc<PickNodes>,
    /// The stable id of every file (#234): building records and pick words
    /// carry it, so removing a file leaves the other chunks as they are.
    pub ids: Arc<BuildingIds>,
    /// The hubs and landmarks, by file index: where their labels go at any
    /// zoom level, buildings drawn or not.
    pub spots: Arc<[Spot]>,
}

/// A hub or landmark file's place in the city (world cells), for labels
/// that must show whatever the zoom level draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// Index in [`atlas_layout::City::buildings`].
    pub file: u32,
    /// World x and y of the plot's centre.
    pub centre: [f64; 2],
    /// Side of the plot in cells.
    pub footprint: f32,
    /// The layout's height of the building, cells.
    pub height: f32,
    /// [`crate::BuildingFlags`] bits: [`crate::BuildingFlags::HUB`] and/or
    /// [`crate::BuildingFlags::LANDMARK`].
    pub flags: u16,
}

/// The [`Spot`]s of `input`, by file index.
fn spots_of(input: &SceneInput<'_>) -> Arc<[Spot]> {
    use crate::input::BuildingFlags as F;
    let mask = F::HUB.0 | F::LANDMARK.0;
    input
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.flags.0 & mask != 0)
        .map(|(i, f)| {
            let b = &input.city.buildings[i];
            let side = b.bucket as u32 + 1;
            let [x, y] = world_xy(b.col, b.row + side);
            Spot {
                file: i as u32,
                centre: [x + f64::from(side) * 0.5, y + f64::from(side) * 0.5],
                footprint: side as f32,
                height: shape_height(f.shape, b.height),
                flags: f.flags.0 & mask,
            }
        })
        .collect()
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

/// The pick word of a merged block of `kind` (0 module, 1 district, 2
/// region) with `key`: a module or district index, or a region key
/// ([`region_key`]: a region, or a district that has none).
fn block_word(kind: usize, key: u32, n_regions: usize) -> u32 {
    match kind {
        0 => pick::word(PickKind::Module, key),
        1 => pick::word(PickKind::District, key),
        _ if (key as usize) < n_regions => pick::word(PickKind::Region, key),
        _ => pick::word(PickKind::District, key - n_regions as u32),
    }
}

fn plate(rect: Rect, inset: f32, z: f32, rgb: [u8; 3], pick: u32) -> BlockRecord {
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

/// Key of the region block a district's buildings go to: its region, or
/// for a district without one (a missing parent), a key of its own past the
/// regions.
pub(crate) fn region_key(city: &City, d: usize) -> usize {
    let r = city.districts[d].parent as usize;
    if r < city.regions.len() {
        r
    } else {
        city.regions.len() + d
    }
}

/// Interleaves the low 16 bits of `x` (even bits) and `y` (odd bits), as the
/// tile tree does.
#[must_use]
pub fn morton(x: u32, y: u32) -> u32 {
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

/// The tile grid of a city: root square, depths and anchor side, as
/// [`TileTree::build`] would size it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub leaf_cells: u32,
    pub root_cells: u32,
    pub leaf_depth: u8,
    pub anchor_depth: u8,
}

impl Grid {
    /// The grid of `city` with leaves of `leaf_cells` (rounded up to a power
    /// of two). The root covers the extent and every plot and container
    /// origin.
    #[must_use]
    pub fn of(city: &City, leaf_cells: u32) -> Grid {
        let leaf_cells = leaf_cells.max(1).next_power_of_two();
        let origins = city
            .buildings
            .iter()
            .map(|b| b.col.max(b.row))
            .chain(
                city.modules
                    .iter()
                    .chain(city.districts.iter())
                    .map(|c| c.rect.col.max(c.rect.row)),
            )
            .max()
            .map_or(0, |m| m.saturating_add(1));
        let longest = city.extent.0.max(city.extent.1).max(origins).max(1);
        let root_cells = longest.next_power_of_two().max(leaf_cells);
        let leaf_depth = (root_cells / leaf_cells).trailing_zeros() as u8;
        assert!(leaf_depth <= 16, "tile tree deeper than 16 levels");
        let ratio = (root_cells / ANCHOR_CELLS).max(1);
        let anchor_depth = (ratio.trailing_zeros() as u8).min(leaf_depth);
        Grid {
            leaf_cells,
            root_cells,
            leaf_depth,
            anchor_depth,
        }
    }

    /// Side of an anchor tile in cells.
    #[must_use]
    pub fn anchor_cells(&self) -> u32 {
        self.root_cells >> self.anchor_depth
    }

    /// Key of the anchor tile that holds cell (`col`, `row`).
    #[must_use]
    pub fn anchor_key(&self, col: u32, row: u32) -> u32 {
        let s = self.anchor_cells().trailing_zeros();
        morton(col >> s, row >> s)
    }

    /// Square of the anchor tile with `key`.
    #[must_use]
    pub fn anchor_rect(&self, key: u32) -> Rect {
        let (mut x, mut y) = (0u32, 0u32);
        for bit in 0..16 {
            x |= ((key >> (2 * bit)) & 1) << bit;
            y |= ((key >> (2 * bit + 1)) & 1) << bit;
        }
        let side = self.anchor_cells();
        Rect {
            col: x * side,
            row: y * side,
            w: side,
            h: side,
        }
    }
}

/// Plates and the orders they are in.
#[derive(Clone)]
struct Plates {
    regions: Vec<BlockRecord>,
    districts: Vec<BlockRecord>,
    modules: Vec<BlockRecord>,
    district_order: Vec<u32>,
    module_order: Vec<u32>,
    plate_of: Vec<u32>,
}

/// Indices `0..rects.len()` sorted by the leaf Morton code of each origin,
/// then by index: the order [`TileTree::build`] gives.
fn leaf_order(rects: &[Container], grid: &Grid) -> Vec<u32> {
    let shift = grid.leaf_cells.trailing_zeros();
    let mut packed: Vec<u64> = rects
        .iter()
        .enumerate()
        .map(|(i, c)| {
            (u64::from(morton(c.rect.col >> shift, c.rect.row >> shift)) << 32) | i as u64
        })
        .collect();
    packed.sort_unstable();
    packed.iter().map(|&p| p as u32).collect()
}

fn plates(city: &City, grid: &Grid) -> Plates {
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
    let district_order = leaf_order(&city.districts, grid);
    let module_order = leaf_order(&city.modules, grid);
    let districts = district_order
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
    let modules = module_order
        .iter()
        .map(|&m| {
            let module = &city.modules[m as usize];
            plate(
                module.rect,
                0.25,
                MODULE_PLATE_Z,
                plate_rgb(module.parent, 0.22),
                pick::word(PickKind::Module, m),
            )
        })
        .collect();
    let mut plate_of = vec![0u32; city.modules.len()];
    for (pos, &m) in module_order.iter().enumerate() {
        plate_of[m as usize] = pos as u32;
    }
    Plates {
        regions,
        districts,
        modules,
        district_order,
        module_order,
        plate_of,
    }
}

/// Files of each anchor among `keys` (sorted), in file order. With `keys`
/// `None`, every anchor that has files.
fn files_by_anchor(city: &City, grid: &Grid, keys: Option<&[u32]>) -> Vec<(u32, Vec<u32>)> {
    let wanted = |k: u32| keys.is_none_or(|ks| ks.binary_search(&k).is_ok());
    let mut by_key: std::collections::BTreeMap<u32, Vec<u32>> = std::collections::BTreeMap::new();
    for (f, b) in city.buildings.iter().enumerate() {
        let k = grid.anchor_key(b.col, b.row);
        if wanted(k) {
            by_key.entry(k).or_default().push(f as u32);
        }
    }
    by_key.into_iter().collect()
}

/// Per-key slot table for building merged blocks tile by tile: `stamp`
/// marks which tile a key's current block belongs to.
struct Slots {
    stamp: Vec<u32>,
    slot: Vec<u32>,
}

impl Slots {
    fn new(n: usize) -> Self {
        Slots {
            stamp: vec![u32::MAX; n],
            slot: vec![0; n],
        }
    }

    /// The block of `key` in tile `tile`, added to `acc` if new.
    fn get(&mut self, key: usize, tile: u32, acc: &mut Vec<(u32, Merge)>) -> usize {
        if self.stamp[key] != tile {
            self.stamp[key] = tile;
            self.slot[key] = acc.len() as u32;
            acc.push((key as u32, Merge::new()));
        }
        self.slot[key] as usize
    }
}

impl SceneChunk {
    /// Builds the chunk of anchor `key` from its `files` (file indices,
    /// ascending), whose building ids `ids` gives.
    #[must_use]
    pub fn build(
        input: &SceneInput<'_>,
        ids: &BuildingIds,
        grid: &Grid,
        key: u32,
        files: Vec<u32>,
    ) -> SceneChunk {
        let city = input.city;
        let rect = grid.anchor_rect(key);
        let side = rect.w;
        let sub = City {
            extent: (side, side),
            buildings: files
                .iter()
                .map(|&f| {
                    let b = city.buildings[f as usize];
                    Building {
                        col: b.col - rect.col,
                        row: b.row - rect.row,
                        ..b
                    }
                })
                .collect(),
            ..City::default()
        };
        let tree = TileTree::build(&sub, grid.leaf_cells);
        debug_assert_eq!(tree.root_cells, side);
        let order: Vec<u32> = tree
            .building_order
            .iter()
            .map(|&l| files[l as usize])
            .collect();
        let tiles: Vec<TileNode> = tree
            .nodes
            .iter()
            .map(|n| TileNode {
                rect: Rect {
                    col: n.rect.col + rect.col,
                    row: n.rect.row + rect.row,
                    ..n.rect
                },
                depth: n.depth + grid.anchor_depth,
                modules: Span::default(),
                districts: Span::default(),
                ..*n
            })
            .collect();
        let n_tiles = tiles.len();
        let files_in = input.files;
        let [ax, ay] = world_xy(rect.col, rect.row);

        // Tile-order positions of each shape's buildings, ascending.
        let mut positions: [Vec<u32>; SHAPE_COUNT] = Default::default();
        for (pos, &f) in order.iter().enumerate() {
            positions[files_in[f as usize].shape.index()].push(pos as u32);
        }
        let mut rank = vec![0u32; order.len()];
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

        // Buildings, relative to the anchor; leaf bounds on the way.
        let mut buildings: [Vec<BuildingRecord>; SHAPE_COUNT] =
            std::array::from_fn(|s| vec![BuildingRecord::default(); positions[s].len()]);
        let mut bounds = vec![Aabb::EMPTY; n_tiles];
        let leaves = tree.levels[usize::from(tree.leaf_depth)];
        for leaf in leaves.start..leaves.end {
            let node = &tiles[leaf as usize];
            let mut bb = Aabb::EMPTY;
            for pos in node.buildings.range() {
                let i = order[pos];
                let b = &city.buildings[i as usize];
                let f = &files_in[i as usize];
                let side = b.bucket as u32 + 1;
                let [x, y] = world_xy(b.col, b.row + side);
                let height = shape_height(f.shape, b.height);
                let rgb = building_colour(f.unit, b.height);
                buildings[f.shape.index()][rank[pos] as usize] = BuildingRecord {
                    local_xy: [(x - ax) as f32, (y - ay) as f32],
                    footprint: side as f32,
                    height,
                    color: pack_rgba(rgb[0], rgb[1], rgb[2], 255),
                    id: ids.id(i),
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
        for depth in (0..tree.leaf_depth).rev() {
            let level = tree.levels[usize::from(depth)];
            for i in level.start..level.end {
                let mut bb = Aabb::EMPTY;
                for c in tiles[i as usize].children().range() {
                    bb = bb.union(&bounds[c]);
                }
                bounds[i as usize] = bb;
            }
        }

        // Merged blocks per tile, tile by tile.
        let has_regions = !city.regions.is_empty();
        let n_region_keys = if has_regions {
            city.regions.len() + city.districts.len()
        } else {
            0
        };
        let mut ms = Slots::new(city.modules.len());
        let mut ds = Slots::new(city.districts.len());
        let mut rs = Slots::new(n_region_keys);
        let (mut m_acc, mut d_acc, mut r_acc) = (Vec::new(), Vec::new(), Vec::new());
        let mut module_blocks = Vec::new();
        let mut module_block_modules = Vec::new();
        let mut district_blocks = Vec::new();
        let mut region_blocks = Vec::new();
        let mut nodes = Vec::with_capacity(n_tiles);
        let mut root = RootMerges::default();
        let mut parts: std::collections::BTreeMap<u32, u32> = std::collections::BTreeMap::new();
        for (i, node) in tiles.iter().enumerate() {
            m_acc.clear();
            d_acc.clear();
            r_acc.clear();
            for pos in node.buildings.range() {
                let file = order[pos] as usize;
                let b = &city.buildings[file];
                let f = &files_in[file];
                let side = b.bucket as u32 + 1;
                let inset = PLOT_INSET * side as f32;
                let [x, y] = world_xy(b.col, b.row + side);
                // Anchor-local corners exactly as they are drawn, and the
                // same corners as exact world values.
                let (lx, ly) = ((x - ax) as f32, (y - ay) as f32);
                let lmin = [lx + inset, ly + inset];
                let lmax = [lx + side as f32 - inset, ly + side as f32 - inset];
                let area = (lmax[0] - lmin[0]) * (lmax[1] - lmin[1]);
                let inset = f64::from(inset);
                let s = f64::from(side);
                let wmin = [x + inset, y + inset];
                let wmax = [x + s - inset, y + s - inset];
                let height = shape_height(f.shape, b.height);
                let rgb = building_colour(f.unit, b.height);
                let weighed = f.shape != Shape::Ghost;
                let m = b.module as usize;
                let before = m_acc.len();
                let k = ms.get(m, i as u32, &mut m_acc);
                if node.is_leaf() && m_acc.len() > before {
                    *parts.entry(m as u32).or_default() += 1;
                }
                m_acc[k].1.add(wmin, wmax, area, height, rgb, weighed);
                let d = city.modules[m].parent as usize;
                let k = ds.get(d, i as u32, &mut d_acc);
                d_acc[k].1.add(wmin, wmax, area, height, rgb, weighed);
                if has_regions {
                    let r = region_key(city, d);
                    let k = rs.get(r, i as u32, &mut r_acc);
                    r_acc[k].1.add(wmin, wmax, area, height, rgb, weighed);
                }
            }
            let m_start = module_blocks.len() as u32;
            let n_regions = city.regions.len();
            module_blocks.extend(
                m_acc
                    .iter()
                    .map(|&(k, m)| m.finish([ax, ay], block_word(0, k, n_regions))),
            );
            module_block_modules.extend(m_acc.iter().map(|&(k, _)| k));
            let d_start = district_blocks.len() as u32;
            district_blocks.extend(
                d_acc
                    .iter()
                    .map(|&(k, m)| m.finish([ax, ay], block_word(1, k, n_regions))),
            );
            let r_start = region_blocks.len() as u32;
            region_blocks.extend(
                r_acc
                    .iter()
                    .map(|&(k, m)| m.finish([ax, ay], block_word(2, k, n_regions))),
            );
            if i == 0 {
                root = RootMerges {
                    modules: m_acc.clone(),
                    districts: d_acc.clone(),
                    regions: r_acc.clone(),
                };
            }
            nodes.push(SceneNode {
                bounds: bounds[i],
                anchor: 0,
                chunk: 0,
                region_blocks: Span::new(r_start, region_blocks.len() as u32),
                district_blocks: Span::new(d_start, district_blocks.len() as u32),
                module_blocks: Span::new(m_start, module_blocks.len() as u32),
                building_spans: spans_of(node.buildings),
            });
        }

        SceneChunk {
            key,
            rect,
            tiles,
            nodes,
            ids: order.iter().map(|&f| ids.id(f)).collect(),
            buildings,
            module_blocks,
            module_block_modules,
            district_blocks,
            region_blocks,
            root,
            leaf_parts: parts.into_iter().collect(),
        }
    }

    /// Buildings over all shape arrays.
    #[must_use]
    pub fn building_count(&self) -> usize {
        self.ids.len()
    }

    fn heap_bytes(&self) -> usize {
        self.tiles.capacity() * size_of::<TileNode>()
            + self.nodes.capacity() * size_of::<SceneNode>()
            + self.ids.capacity() * size_of::<u32>()
            + self
                .buildings
                .iter()
                .map(|b| b.capacity() * size_of::<BuildingRecord>())
                .sum::<usize>()
            + (self.module_blocks.capacity()
                + self.district_blocks.capacity()
                + self.region_blocks.capacity())
                * size_of::<BlockRecord>()
            + self.module_block_modules.capacity() * size_of::<u32>()
            + (self.root.modules.capacity()
                + self.root.districts.capacity()
                + self.root.regions.capacity())
                * size_of::<(u32, Merge)>()
            + self.leaf_parts.capacity() * size_of::<(u32, u32)>()
    }
}

impl SceneData {
    /// The ground stage of `input`: district and module plates over a root
    /// tile that draws nothing else. Built without walking the buildings: it
    /// is what the scene worker shows first (SDD 17.3 "ground and plots
    /// first").
    #[must_use]
    pub fn ground(input: &SceneInput<'_>, leaf_cells: u32) -> SceneData {
        Self::ground_with_ids(
            input,
            Arc::new(BuildingIds::identity(input.files.len())),
            leaf_cells,
        )
    }

    /// [`SceneData::ground`] with the files' building ids `ids`.
    ///
    /// # Panics
    /// When `ids` is not one per file of `input`.
    #[must_use]
    pub fn ground_with_ids(
        input: &SceneInput<'_>,
        ids: Arc<BuildingIds>,
        leaf_cells: u32,
    ) -> SceneData {
        assert_eq!(ids.files(), input.files.len(), "one building id per file");
        let grid = Grid::of(input.city, leaf_cells);
        let plates = plates(input.city, &grid);
        let r = grid.root_cells;
        let root = TileNode {
            rect: Rect {
                col: 0,
                row: 0,
                w: r,
                h: r,
            },
            depth: 0,
            parent: NO_NODE,
            first_child: 0,
            child_count: 0,
            quadrant: 0,
            buildings: Span::default(),
            modules: Span::default(),
            districts: Span::default(),
        };
        let [x0, y1] = world_xy(0, 0);
        let [x1, y0] = world_xy(r, r);
        let node = SceneNode {
            bounds: Aabb {
                min: [x0, y0, 0.0],
                max: [x1, y1, f64::from(MODULE_PLATE_Z)],
            },
            anchor: 0,
            chunk: TOP_CHUNK,
            region_blocks: Span::default(),
            district_blocks: Span::default(),
            module_blocks: Span::default(),
            building_spans: [Span::default(); SHAPE_COUNT],
        };
        SceneData {
            leaf_cells: grid.leaf_cells,
            root_cells: grid.root_cells,
            leaf_depth: grid.leaf_depth,
            anchor_depth: grid.anchor_depth,
            tiles: vec![root],
            nodes: vec![node],
            chunks: Vec::new(),
            top: TopBlocks::default(),
            links: Arc::default(),
            region_plates: plates.regions,
            district_plates: plates.districts,
            module_plates: plates.modules,
            district_order: plates.district_order,
            module_order: plates.module_order,
            plate_of: plates.plate_of,
            split_modules: 0,
            pick_nodes: Arc::new(PickNodes::of(input.city, &ids)),
            ids,
            spots: spots_of(input),
        }
    }

    /// Builds the instance data of `input` with leaves of `leaf_cells`.
    #[must_use]
    pub fn build(input: &SceneInput<'_>, leaf_cells: u32) -> SceneData {
        Self::build_with_ids(
            input,
            Arc::new(BuildingIds::identity(input.files.len())),
            leaf_cells,
        )
    }

    /// [`SceneData::build`] with the files' building ids `ids` (#234): what
    /// an update that followed the ids through changes rebuilds to.
    ///
    /// # Panics
    /// When `ids` is not one per file of `input`.
    #[must_use]
    pub fn build_with_ids(
        input: &SceneInput<'_>,
        ids: Arc<BuildingIds>,
        leaf_cells: u32,
    ) -> SceneData {
        assert_eq!(ids.files(), input.files.len(), "one building id per file");
        let grid = Grid::of(input.city, leaf_cells);
        let chunks = files_by_anchor(input.city, &grid, None)
            .into_iter()
            .map(|(k, files)| Arc::new(SceneChunk::build(input, &ids, &grid, k, files)))
            .collect();
        Self::assemble(
            input.city,
            grid,
            chunks,
            plates(input.city, &grid),
            ids,
            spots_of(input),
            None,
        )
    }

    /// The grid of this scene.
    #[must_use]
    pub fn grid(&self) -> Grid {
        Grid {
            leaf_cells: self.leaf_cells,
            root_cells: self.root_cells,
            leaf_depth: self.leaf_depth,
            anchor_depth: self.anchor_depth,
        }
    }

    /// The scene of `input` (the same city after a change), rebuilding only
    /// the chunks in `dirty` (keys, any order) and sharing the others with
    /// `self`. With `containers` false the plates are shared too (the
    /// containers did not change). Returns `None` when the grid changed (the
    /// city outgrew its root square): then build from scratch.
    ///
    /// `dirty` must name every anchor whose files changed in place, kind,
    /// unit, flags, height or index, before or after the change; the result
    /// is then exactly [`SceneData::build`] of `input`. `self` must have
    /// been built with the ids of a fresh build ([`BuildingIds::identity`]).
    ///
    /// # Panics
    /// When `self`'s ids are not a fresh build's.
    #[must_use]
    pub fn rebuild(
        &self,
        input: &SceneInput<'_>,
        dirty: &[u32],
        containers: bool,
    ) -> Option<SceneData> {
        assert!(
            self.ids.is_identity(),
            "rebuild needs a fresh build's ids; use rebuild_with"
        );
        let ids = Arc::new(BuildingIds::identity(input.files.len()));
        self.rebuild_with(input, &ids, dirty, containers, None)
    }

    /// [`SceneData::rebuild`] with the building ids `ids` of the new files
    /// (one per file of `input`) and a hint. `dirty` must name every anchor
    /// that holds, before or after the change, a file whose id is new or
    /// freed, or whose place, kind, unit, flags or height changed; the
    /// result is then exactly [`SceneData::build_with_ids`] of `input` and
    /// `ids`. `changed`, when given, lists the ids of every such file
    /// (ascending): the files of the rebuilt chunks are then found from the
    /// old chunks and `changed` instead of a walk over every file.
    ///
    /// # Panics
    /// When `ids` is not one per file of `input`.
    #[must_use]
    pub fn rebuild_with(
        &self,
        input: &SceneInput<'_>,
        ids: &Arc<BuildingIds>,
        dirty: &[u32],
        containers: bool,
        changed: Option<&[u32]>,
    ) -> Option<SceneData> {
        self.rebuild_known(input, ids, dirty, containers, changed, false)
    }

    /// [`SceneData::rebuild_with`]; `same_files` says the caller knows that
    /// `ids` is `self`'s and the city's [`City::building_nodes`] did not
    /// change, so the file node table is shared without a compare.
    pub(crate) fn rebuild_known(
        &self,
        input: &SceneInput<'_>,
        ids: &Arc<BuildingIds>,
        dirty: &[u32],
        containers: bool,
        changed: Option<&[u32]>,
        same_files: bool,
    ) -> Option<SceneData> {
        assert_eq!(ids.files(), input.files.len(), "one building id per file");
        let grid = Grid::of(input.city, self.leaf_cells);
        if grid != self.grid() {
            return None;
        }
        let mut dirty = dirty.to_vec();
        dirty.sort_unstable();
        dirty.dedup();
        let fresh = match changed {
            Some(changed) => self.files_after(input.city, ids, &grid, &dirty, changed),
            None => files_by_anchor(input.city, &grid, Some(&dirty)),
        };
        let mut chunks: Vec<Arc<SceneChunk>> = Vec::with_capacity(self.chunks.len() + 1);
        let mut old = self.chunks.iter().peekable();
        let mut new = fresh.into_iter().peekable();
        loop {
            let ok = old.peek().map(|c| c.key);
            let nk = new.peek().map(|(k, _)| *k);
            match (ok, nk) {
                (None, None) => break,
                (Some(o), n) if n.is_none_or(|n| o < n) => {
                    let c = old.next().expect("peeked");
                    if dirty.binary_search(&o).is_err() {
                        chunks.push(Arc::clone(c));
                    }
                }
                (o, Some(n)) => {
                    if o == Some(n) {
                        old.next();
                    }
                    let (k, files) = new.next().expect("peeked");
                    chunks.push(Arc::new(SceneChunk::build(input, ids, &grid, k, files)));
                }
                _ => unreachable!(),
            }
        }
        let plates = if containers {
            plates(input.city, &grid)
        } else {
            Plates {
                regions: self.region_plates.clone(),
                districts: self.district_plates.clone(),
                modules: self.module_plates.clone(),
                district_order: self.district_order.clone(),
                module_order: self.module_order.clone(),
                plate_of: self.plate_of.clone(),
            }
        };
        let same_files = same_files && Arc::ptr_eq(ids, &self.ids);
        Some(Self::assemble(
            input.city,
            grid,
            chunks,
            plates,
            Arc::clone(ids),
            spots_of(input),
            Some((self, same_files)),
        ))
    }

    /// The files (new indices, ascending) of each anchor in `dirty`
    /// (sorted) after a change to the files with ids `changed` (ascending):
    /// the old chunk's files that did not change, and the changed files now
    /// there.
    fn files_after(
        &self,
        city: &City,
        ids: &BuildingIds,
        grid: &Grid,
        dirty: &[u32],
        changed: &[u32],
    ) -> Vec<(u32, Vec<u32>)> {
        let mut out = Vec::new();
        for &k in dirty {
            let mut files: Vec<u32> = match self.chunk_index(k) {
                Some(c) => self.chunks[c]
                    .ids
                    .iter()
                    .copied()
                    .filter(|id| changed.binary_search(id).is_err())
                    .filter_map(|id| ids.file(id))
                    .collect(),
                None => Vec::new(),
            };
            files.extend(changed.iter().filter_map(|&id| {
                let f = ids.file(id)?;
                let b = city.buildings.get(f as usize)?;
                (grid.anchor_key(b.col, b.row) == k).then_some(f)
            }));
            files.sort_unstable();
            if !files.is_empty() {
                out.push((k, files));
            }
        }
        out
    }

    /// Joins chunks (sorted by key) under the tiles above the anchor depth.
    fn assemble(
        city: &City,
        grid: Grid,
        chunks: Vec<Arc<SceneChunk>>,
        plates: Plates,
        ids: Arc<BuildingIds>,
        spots: Arc<[Spot]>,
        prev: Option<(&SceneData, bool)>,
    ) -> SceneData {
        // `prev`'s file node table holds when its flag is set.
        let (prev, same_files) = match prev {
            Some((p, same)) => (Some(p), same),
            None => (None, false),
        };
        let anchor = grid.anchor_cells();
        // The tiles above the anchor depth: a tree over one point per chunk
        // with leaves the size of an anchor.
        let pseudo = City {
            extent: (grid.root_cells, grid.root_cells),
            buildings: chunks
                .iter()
                .map(|c| Building {
                    col: c.rect.col,
                    row: c.rect.row,
                    bucket: 0,
                    module: 0,
                    height: 1.0,
                })
                .collect(),
            ..City::default()
        };
        let top_tree = TileTree::build(&pseudo, anchor);
        debug_assert_eq!(top_tree.root_cells, grid.root_cells);
        let leaves = top_tree.levels[usize::from(top_tree.leaf_depth)];
        let n_top = leaves.start as usize;
        let n_chunks = chunks.len();
        // An empty city still has its root: one tile, no chunk.
        let n_top = if n_chunks == 0 { 1 } else { n_top };
        debug_assert!(n_chunks == 0 || (leaves.len() as usize) == n_chunks);

        // Flat index of chunk `c`'s local tile `l`.
        let mut rest_base = Vec::with_capacity(n_chunks);
        let mut next = n_top + n_chunks;
        for c in &chunks {
            rest_base.push(next);
            next += c.tiles.len() - 1;
        }
        let n_tiles = next;
        let flat = |c: usize, l: u32| -> u32 {
            if l == 0 {
                (n_top + c) as u32
            } else {
                (rest_base[c] + l as usize - 1) as u32
            }
        };
        let from_top = |i: u32| -> u32 {
            if (i as usize) < n_top {
                i
            } else {
                flat(i as usize - n_top, 0)
            }
        };

        let mut tiles = Vec::with_capacity(n_tiles);
        let mut nodes = Vec::with_capacity(n_tiles);
        for (i, &t) in top_tree.nodes.iter().take(n_top).enumerate() {
            tiles.push(TileNode {
                parent: if t.parent == NO_NODE {
                    NO_NODE
                } else {
                    from_top(t.parent)
                },
                first_child: if t.child_count == 0 {
                    0
                } else {
                    from_top(t.first_child)
                },
                buildings: Span::default(),
                modules: Span::default(),
                districts: Span::default(),
                ..t
            });
            nodes.push(SceneNode {
                bounds: Aabb::EMPTY,
                anchor: i as u32,
                chunk: TOP_CHUNK,
                region_blocks: Span::default(),
                district_blocks: Span::default(),
                module_blocks: Span::default(),
                building_spans: [Span::default(); SHAPE_COUNT],
            });
        }
        let patch = |c: usize, l: usize, chunk: &SceneChunk| -> (TileNode, SceneNode) {
            let t = chunk.tiles[l];
            let parent = if l > 0 {
                flat(c, t.parent)
            } else if n_top == 0 {
                NO_NODE
            } else {
                from_top(top_tree.nodes[n_top + c].parent)
            };
            let tile = TileNode {
                parent,
                first_child: if t.child_count == 0 {
                    0
                } else {
                    flat(c, t.first_child)
                },
                ..t
            };
            let node = SceneNode {
                anchor: flat(c, 0),
                chunk: c as u32,
                ..chunk.nodes[l]
            };
            (tile, node)
        };
        for (c, chunk) in chunks.iter().enumerate() {
            let (t, n) = patch(c, 0, chunk);
            tiles.push(t);
            nodes.push(n);
        }
        for (c, chunk) in chunks.iter().enumerate() {
            for l in 1..chunk.tiles.len() {
                let (t, n) = patch(c, l, chunk);
                tiles.push(t);
                nodes.push(n);
            }
        }
        if n_chunks == 0 {
            // The root of an empty city: a leaf with nothing.
            tiles[0].child_count = 0;
            tiles[0].first_child = 0;
        }

        tree_order(&mut tiles, &mut nodes);

        // Top bounds and building counts, deepest first.
        for i in (0..n_top).rev() {
            let mut bb = Aabb::EMPTY;
            let mut count = 0u32;
            for c in tiles[i].children().range() {
                bb = bb.union(&nodes[c].bounds);
                count += tiles[c].buildings.len();
            }
            nodes[i].bounds = bb;
            tiles[i].buildings = Span::new(0, count);
        }

        // Merged blocks of the top, folded from the chunks' anchor tiles:
        // only those above a changed anchor block when the top keeps its
        // shape, else all.
        let same_shape = prev.filter(|p| {
            p.chunks.len() == chunks.len()
                && top_count(p) == n_top
                && p.chunks.iter().zip(&chunks).all(|(a, b)| {
                    Arc::ptr_eq(a, b)
                        || (a.key == b.key
                            && keys_of(&a.root.modules).eq(keys_of(&b.root.modules))
                            && keys_of(&a.root.districts).eq(keys_of(&b.root.districts))
                            && keys_of(&a.root.regions).eq(keys_of(&b.root.regions)))
                })
        });
        let (top, links) = match same_shape {
            Some(p) => {
                for i in 0..n_top {
                    nodes[i].module_blocks = p.nodes[i].module_blocks;
                    nodes[i].district_blocks = p.nodes[i].district_blocks;
                    nodes[i].region_blocks = p.nodes[i].region_blocks;
                }
                let top = refold(p, &chunks, &tiles);
                (top, Arc::clone(&p.links))
            }
            None => {
                let top = fold_top(city, &chunks, &tiles, &mut nodes, n_top);
                let links = Arc::new(TopLinks::new(city, &chunks, &tiles, &nodes, &top, n_top));
                (top, links)
            }
        };

        // Modules over more than one leaf, over all chunks.
        let mut leaves_of = vec![0u32; city.modules.len()];
        for c in &chunks {
            for &(m, n) in &c.leaf_parts {
                if let Some(l) = leaves_of.get_mut(m as usize) {
                    *l += n;
                }
            }
        }
        let split_modules = leaves_of.iter().filter(|&&p| p > 1).count() as u32;
        let pick_nodes = match prev {
            Some(p)
                if same_files
                    && p.pick_nodes.modules == city.module_nodes
                    && p.pick_nodes.districts == city.district_nodes
                    && p.pick_nodes.regions == city.region_nodes =>
            {
                Arc::clone(&p.pick_nodes)
            }
            Some(p)
                if (Arc::ptr_eq(&p.ids, &ids) || p.ids == ids)
                    && p.pick_nodes.is_of(city, &ids) =>
            {
                Arc::clone(&p.pick_nodes)
            }
            _ => Arc::new(PickNodes::of(city, &ids)),
        };

        SceneData {
            leaf_cells: grid.leaf_cells,
            root_cells: grid.root_cells,
            leaf_depth: grid.leaf_depth,
            anchor_depth: grid.anchor_depth,
            tiles,
            nodes,
            chunks,
            top,
            links,
            region_plates: plates.regions,
            district_plates: plates.districts,
            module_plates: plates.modules,
            district_order: plates.district_order,
            module_order: plates.module_order,
            plate_of: plates.plate_of,
            split_modules,
            pick_nodes,
            ids,
            spots,
        }
    }

    /// The index in [`atlas_layout::City::buildings`] of the file with
    /// building id `id` ([`BuildingRecord::id`]), or `None` for an id no
    /// file has.
    #[must_use]
    pub fn file_of(&self, id: u32) -> Option<u32> {
        self.ids.file(id)
    }

    /// Index in [`SceneData::chunks`] of the chunk with `key`.
    #[must_use]
    pub fn chunk_index(&self, key: u32) -> Option<usize> {
        self.chunks.binary_search_by_key(&key, |c| c.key).ok()
    }

    /// Key of the chunk a tile's arrays are in ([`TOP_CHUNK`] above the
    /// anchor depth): the chunk id of its [`crate::ArrayId`]s.
    #[must_use]
    pub fn chunk_key(&self, node: u32) -> u32 {
        match self.nodes[node as usize].chunk {
            TOP_CHUNK => TOP_CHUNK,
            c => self.chunks[c as usize].key,
        }
    }

    /// World origin (x, y, z) of a tile's local positions.
    #[must_use]
    pub fn anchor_origin(&self, node: u32) -> [f64; 3] {
        let a = self.nodes[node as usize].anchor;
        let r = self.tiles[a as usize].rect;
        let [x, y] = world_xy(r.col, r.row);
        [x, y, 0.0]
    }

    /// Range of `shape`'s array in its chunk's [`SceneChunk::buildings`]
    /// that a tile draws at building level; empty above the anchor depth.
    #[must_use]
    pub fn shape_span(&self, node: u32, shape: Shape) -> Span {
        self.nodes[node as usize].building_spans[shape.index()]
    }

    /// Instance range a tile draws at `rep`, in its chunk's arrays. For
    /// [`Rep::Buildings`] it is the tile's range in tile order over all
    /// shapes: its length is the tile's building count (above the anchor
    /// depth only the length means anything); [`SceneData::shape_span`]
    /// gives the ranges of the shape arrays.
    #[must_use]
    pub fn span(&self, node: u32, rep: Rep) -> Span {
        let n = &self.nodes[node as usize];
        match rep {
            Rep::Regions => n.region_blocks,
            Rep::Districts => n.district_blocks,
            Rep::Modules => n.module_blocks,
            Rep::Buildings => self.tiles[node as usize].buildings,
        }
    }

    /// Whether a tile may draw at `rep`. Building ranges above the anchor
    /// depth would span several anchors, so those tiles split instead.
    #[must_use]
    pub fn allows(&self, node: u32, rep: Rep) -> bool {
        rep != Rep::Buildings || self.nodes[node as usize].chunk != TOP_CHUNK
    }

    /// The building records of `shape` in chunk index `chunk`.
    #[must_use]
    pub fn buildings(&self, chunk: u32, shape: Shape) -> &[BuildingRecord] {
        &self.chunks[chunk as usize].buildings[shape.index()]
    }

    /// The module, district or region blocks a tile draws at `rep`.
    #[must_use]
    pub fn tile_blocks(&self, node: u32, rep: Rep) -> Vec<BlockRecord> {
        let n = &self.nodes[node as usize];
        let span = self.span(node, rep).range();
        let kind = match rep {
            Rep::Modules => 0,
            Rep::Districts => 1,
            Rep::Regions => 2,
            Rep::Buildings => return Vec::new(),
        };
        if n.chunk == TOP_CHUNK {
            return self.top.records(kind).range(span).copied().collect();
        }
        let c = &self.chunks[n.chunk as usize];
        let list = match kind {
            0 => &c.module_blocks,
            1 => &c.district_blocks,
            _ => &c.region_blocks,
        };
        list[span].to_vec()
    }

    /// The modules of a tile's module blocks, one per block.
    #[must_use]
    pub fn module_block_modules(&self, node: u32) -> &[u32] {
        let n = &self.nodes[node as usize];
        let list: &[u32] = match n.chunk {
            TOP_CHUNK => &self.top.module_keys,
            c => &self.chunks[c as usize].module_block_modules,
        };
        &list[n.module_blocks.range()]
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

    /// Buildings over all chunks: one per file.
    #[must_use]
    pub fn building_count(&self) -> usize {
        self.chunks.iter().map(|c| c.building_count()).sum()
    }

    /// Merged blocks over the top and every chunk, per kind: (module,
    /// district, region).
    #[must_use]
    pub fn block_counts(&self) -> (usize, usize, usize) {
        let mut n = (
            self.top.module_blocks.len(),
            self.top.district_blocks.len(),
            self.top.region_blocks.len(),
        );
        for c in &self.chunks {
            n.0 += c.module_blocks.len();
            n.1 += c.district_blocks.len();
            n.2 += c.region_blocks.len();
        }
        n
    }

    /// Approximate heap size in bytes.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        self.tiles.capacity() * size_of::<TileNode>()
            + self.nodes.capacity() * size_of::<SceneNode>()
            + self.chunks.iter().map(|c| c.heap_bytes()).sum::<usize>()
            + self.top.merges.iter().map(Paged::len).sum::<usize>() * size_of::<Merge>()
            + (self.top.module_keys.len()
                + self.top.district_keys.len()
                + self.top.region_keys.len()
                + self.top.tile_starts.iter().map(|t| t.len()).sum::<usize>())
                * size_of::<u32>()
            + (0..3)
                .map(|k| {
                    (self.links.start[k].len() + self.links.parent[k].len()) * size_of::<u32>()
                        + self.links.children[k].len() * size_of::<(u32, u32)>()
                        + self.links.root_parent[k]
                            .iter()
                            .map(Vec::len)
                            .sum::<usize>()
                            * size_of::<u32>()
                })
                .sum::<usize>()
            + (self.top.module_blocks.len()
                + self.top.district_blocks.len()
                + self.top.region_blocks.len()
                + self.region_plates.capacity()
                + self.district_plates.capacity()
                + self.module_plates.capacity())
                * size_of::<BlockRecord>()
            + (self.district_order.capacity()
                + self.module_order.capacity()
                + self.plate_of.capacity())
                * size_of::<u32>()
            + self.pick_nodes.heap_bytes()
            + self.ids.heap_bytes()
    }
}

/// Folds children's blocks into parents': one block per key, in order of
/// first appearance (child by child). Keys index `slot` directly.
struct Folder {
    stamp: Vec<u32>,
    slot: Vec<u32>,
}

impl Folder {
    fn new(keys: usize) -> Folder {
        Folder {
            stamp: vec![u32::MAX; keys],
            slot: vec![0; keys],
        }
    }

    fn fold(&mut self, tile: u32, children: &[&[(u32, Merge)]]) -> Vec<(u32, Merge)> {
        let mut out: Vec<(u32, Merge)> = Vec::new();
        for list in children {
            for (k, m) in *list {
                let k = *k as usize;
                if self.stamp[k] == tile {
                    out[self.slot[k] as usize].1.absorb(m);
                } else {
                    self.stamp[k] = tile;
                    self.slot[k] = out.len() as u32;
                    out.push((k as u32, *m));
                }
            }
        }
        out
    }
}
