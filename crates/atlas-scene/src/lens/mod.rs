//! Lenses: per-file values turned into the height and colour of every
//! building and merged block (SDD 4.1 "Height", 4.4, 9).
//!
//! The lenses themselves are rows of one table, [`defs::DEFS`]: a lens is a
//! row with its words and value functions (see [`defs`] for how to add
//! one). This module is the part every lens shares: the caller gives one
//! value per file in [`LensValues`]; [`build_lens_set`] returns a
//! [`LensSet`] laid out like [`SceneData`] (chunk by chunk), which the
//! renderer writes into one of the two per-instance slots and blends on the
//! GPU.
//!
//! Everything here is pure and deterministic in colour. Heights use `ln`,
//! which may differ in the last bit between platforms: they are display data
//! and never reach the lock file, so compare them with a tolerance.

pub mod custom;
pub mod defs;
pub mod git;

use std::sync::Arc;

use crate::paged::Paged;

use crate::data::{
    DISTRICT_COLOURS, GHOST_BLOCK_RGB, GHOST_HEIGHT, LENS_MAX_HEIGHT, NO_BLOCK, PLOT_INSET,
    SceneChunk, SceneData, TOP_CHUNK, TopLinks, pack_rgba, shape_height,
};
use crate::ids::BuildingIds;
use crate::input::{SHAPE_COUNT, SceneInput, Shape};

pub use custom::{CustomRow, CustomValues};
pub use defs::{ColourDef, DEFS, FileMetrics, Hues, LensDef, LensId};
pub use git::{GitValue, GitValues, LensHistory, TimeWindow};

/// The colour of one class of a class scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassColour {
    /// The quiet end of the theme's ramp ([`ThemeRamps::low`]): the class
    /// with nothing to report.
    Quiet,
    /// The same sRGB colour in both themes.
    Fixed([u8; 3]),
}

impl ClassColour {
    /// The sRGB colour under `ramps`.
    #[must_use]
    pub const fn rgb(self, ramps: ThemeRamps) -> [u8; 3] {
        match self {
            ClassColour::Quiet => ramps.low,
            ClassColour::Fixed(c) => c,
        }
    }
}

/// One class of a class scale (Cycles: member or not; Unused: how sure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassDef {
    pub name: &'static str,
    pub colour: ClassColour,
}

/// The most classes one scale has (Owners: eight authors, others and not
/// blamed).
pub const MAX_CLASSES: usize = 10;

/// What colours a file.
#[derive(Clone, Copy, Debug)]
pub enum ColourSource<'a> {
    /// A category index per file (the unit): Okabe-Ito, 60% saturation from
    /// the ninth on.
    Category(&'a [u32]),
    /// A value per file on a one-hue ramp, log scale to the 99th percentile.
    Sequential(&'a [f32]),
    /// A value per file on the two-hue ramp (low good, high bad), log scale
    /// to the 99th percentile.
    TwoHue(&'a [f32]),
    /// A class per file, an index into the classes (at most
    /// [`MAX_CLASSES`]); an index past them takes the first class.
    Classes(&'a [u8], &'static [ClassDef]),
}

/// Per-file inputs of a lens, one entry per file in
/// [`atlas_layout::City::buildings`] order. Negative and non-finite heights
/// and values count as 0.
#[derive(Clone, Copy, Debug)]
pub struct LensValues<'a> {
    pub height: &'a [f32],
    pub colour: ColourSource<'a>,
}

/// Why a lens set could not be built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LensError {
    /// An input array does not have one entry per file.
    LengthMismatch { expected: usize, got: usize },
}

impl std::fmt::Display for LensError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LensError::LengthMismatch { expected, got } => {
                write!(f, "lens input has {got} entries for {expected} files")
            }
        }
    }
}

impl std::error::Error for LensError {}

/// Ends of the sequential colour ramp of a theme (SDD 4.4). The ramp is
/// mixed in linear light and sampled at 256 steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeRamps {
    /// sRGB at value 0.
    pub low: [u8; 3],
    /// sRGB at the 99th percentile and above.
    pub high: [u8; 3],
    /// The theme's ground (SDD 4.4 tokens): what files outside a highlight
    /// set dim toward ([`Lit`]).
    pub ground: [u8; 3],
    /// sRGB of the two-hue ramp at value 0 (the good end).
    pub two_low: [u8; 3],
    /// sRGB of the two-hue ramp at the 99th percentile (the bad end).
    pub two_high: [u8; 3],
}

impl ThemeRamps {
    /// Night: dark to bright, ending on "Depends on" `#5CC8FF`; two hues
    /// from dark blue to Okabe-Ito orange.
    pub const NIGHT: ThemeRamps = ThemeRamps {
        low: [0x10, 0x28, 0x3A],
        high: [0x5C, 0xC8, 0xFF],
        ground: [0x07, 0x0B, 0x18],
        two_low: [0x12, 0x40, 0x5A],
        two_high: [0xE6, 0x9F, 0x00],
    };
    /// Blueprint: light to dark ink, ending on "Depends on" `#0072B2`; two
    /// hues from pale blue to Okabe-Ito vermilion.
    pub const BLUEPRINT: ThemeRamps = ThemeRamps {
        low: [0xD6, 0xE8, 0xF5],
        high: [0x00, 0x72, 0xB2],
        ground: [0xF4, 0xF1, 0xEA],
        two_low: [0xCF, 0xE3, 0xEE],
        two_high: [0xD5, 0x5E, 0x00],
    };
}

/// Real scale ends for the interface (SDD 9 "Legend"). Values are over the
/// files that count for metrics (ghosts left out).
#[derive(Clone, Debug, PartialEq)]
pub enum LegendScale {
    /// One colour per unit; `units` is the unit count.
    Categories { units: u32 },
    /// A ramp from `min` to `max`, with its colour ends; the colour reaches
    /// full at `p99`.
    Sequential {
        unit: &'static str,
        min: f32,
        p99: f32,
        max: f32,
        low: [u8; 3],
        high: [u8; 3],
    },
    /// The two-hue ramp, laid out as [`LegendScale::Sequential`].
    TwoHue {
        unit: &'static str,
        min: f32,
        p99: f32,
        max: f32,
        low: [u8; 3],
        high: [u8; 3],
    },
    /// Named classes, in scale order.
    Classes(Vec<LegendClass>),
}

/// One class of a legend: its name, colour and how many files are in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegendClass {
    pub name: &'static str,
    pub colour: ClassColour,
    pub files: u32,
}

/// What the interface shows for a lens.
#[derive(Clone, Debug, PartialEq)]
pub struct Legend {
    pub name: &'static str,
    pub colour: LegendScale,
    /// What height means, in real units.
    pub height_unit: &'static str,
    /// Smallest and largest height value, and the 99th percentile that maps
    /// to the full height of 40.
    pub min: f32,
    pub max: f32,
    pub p99: f32,
    /// A line the interface shows under the legend, when the lens has a
    /// caveat.
    pub note: Option<&'static str>,
}

/// Smallest lens height, at value 0 (SDD 4.1).
const MIN_HEIGHT: f32 = 1.0;
/// Largest lens height, at the 99th percentile and above.
const MAX_HEIGHT: f32 = LENS_MAX_HEIGHT;
/// Saturation kept by colours from the ninth category on (SDD 4.4).
const REUSE_SATURATION: f32 = 0.6;
const RAMP_STEPS: usize = 256;

fn clean(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

/// 99th percentile by nearest rank: the value at rank `ceil(0.99 n)` of the
/// sorted values. 0 for no values. Negative and non-finite values count as 0.
#[must_use]
pub fn p99(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut v: Vec<f32> = values.iter().map(|&x| clean(x)).collect();
    let rank = (v.len() * 99).div_ceil(100).max(1);
    let (_, nth, _) = v.select_nth_unstable_by(rank - 1, f32::total_cmp);
    *nth
}

/// Whether `p` is the [`p99`] of the values of `input`'s files that count
/// for metrics (ghosts left out): one counting pass, no sort or copy, so an
/// update that adds or removes files can keep a lens set's scale when its
/// percentile did not move.
pub(crate) fn p99_is(input: &SceneInput<'_>, values: &[f32], p: f32) -> bool {
    // Counted without branches on the values: they are in no order.
    let (mut n, mut below, mut at) = (0usize, 0usize, 0usize);
    for (f, &x) in input.files.iter().zip(values) {
        let counts = usize::from(f.shape != Shape::Ghost);
        let x = clean(x);
        n += counts;
        below += counts & usize::from(x.total_cmp(&p).is_lt());
        at += counts & usize::from(x.total_cmp(&p).is_eq());
    }
    if n == 0 {
        return p.to_bits() == 0.0f32.to_bits();
    }
    let rank = (n * 99).div_ceil(100).max(1);
    below < rank && rank <= below + at
}

/// Lens height of value `v` given the percentile `p99` (SDD 4.1):
/// `1 + 39 ln(1+v) / ln(1+p99)`, capped at 40; 1 when `v` is 0 or `p99` is 0.
/// Tiles and slabs are flat at half a unit under every lens, and ghosts stay
/// flat outlines.
#[must_use]
pub fn height_for(v: f32, p99: f32, shape: Shape) -> f32 {
    shape_height(shape, lens_height(v, p99))
}

fn lens_height(v: f32, p99: f32) -> f32 {
    let (v, p99) = (clean(v), clean(p99));
    if v <= 0.0 || p99 <= 0.0 {
        return MIN_HEIGHT;
    }
    let t = (v.ln_1p() / p99.ln_1p()).min(1.0);
    (MIN_HEIGHT + (MAX_HEIGHT - MIN_HEIGHT) * t).min(MAX_HEIGHT)
}

fn to_linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(l: f32) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let c = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round() as u8
}

fn pack(rgb: [u8; 3]) -> u32 {
    pack_rgba(rgb[0], rgb[1], rgb[2], 255)
}

/// `rgb` with its saturation scaled to `k`: each linear channel moves toward
/// the colour's luminance (Rec. 709 weights) by `1 - k`.
fn desaturate(rgb: [u8; 3], k: f32) -> [u8; 3] {
    let lin = rgb.map(to_linear);
    let y = 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2];
    lin.map(|c| to_srgb(y + k * (c - y)))
}

/// Saturation a file outside a highlight set keeps (#348; SDD 6.5 says
/// "dim the rest" without a value: an assumption).
pub const DIM_SATURATION: f32 = 0.3;
/// How far a file outside a highlight set moves toward the theme ground, in
/// linear light (#348 assumption, as [`DIM_SATURATION`]).
pub const DIM_TOWARD_GROUND: f32 = 0.75;

/// `rgb` as drawn outside a highlight set (decision 0038): desaturated to
/// [`DIM_SATURATION`], then mixed [`DIM_TOWARD_GROUND`] of the way to the
/// theme's `ground` in linear light. On Night it darkens, on Blueprint it
/// fades toward the paper.
#[must_use]
pub fn dim_colour(rgb: [u8; 3], ground: [u8; 3]) -> [u8; 3] {
    dim_by(rgb, ground, 1.0)
}

/// `rgb` dimmed `k` of the way to [`dim_colour`]: saturation and the move
/// toward the ground both scale with `k` (0 keeps the colour, 1 is the full
/// dim).
fn dim_by(rgb: [u8; 3], ground: [u8; 3], k: f32) -> [u8; 3] {
    // The full dim keeps the exact constant, so its colours do not move.
    let sat = if k >= 1.0 {
        DIM_SATURATION
    } else {
        1.0 - k * (1.0 - DIM_SATURATION)
    };
    let d = desaturate(rgb, sat).map(to_linear);
    let g = ground.map(to_linear);
    let m = k * DIM_TOWARD_GROUND;
    std::array::from_fn(|i| to_srgb(d[i] + m * (g[i] - d[i])))
}

/// Strengths inside a highlight set (#449): blast radius lights direct
/// dependants brightest and each later layer dimmer
/// (`docs/research/usability-ideas.md` 7.2). A member's tier is 0 (its own
/// lens colour) to `HIGHLIGHT_TIERS - 1` (the dimmest that is still lit);
/// a larger tier is drawn as the last.
pub const HIGHLIGHT_TIERS: usize = 4;
/// How much of the full dim ([`dim_colour`]) each tier takes. Every tier
/// stays well short of 1, the look of a file outside the set. Values are an
/// assumption (#449), to be judged on the Mac.
pub const TIER_DIM: [f32; HIGHLIGHT_TIERS] = [0.0, 0.3, 0.5, 0.65];

/// `rgb` as drawn at `tier` of a highlight set ([`TIER_DIM`]); tiers past
/// the last are drawn as the last.
#[must_use]
pub fn tier_colour(rgb: [u8; 3], ground: [u8; 3], tier: usize) -> [u8; 3] {
    let k = TIER_DIM[tier.min(HIGHLIGHT_TIERS - 1)];
    if k == 0.0 {
        rgb
    } else {
        dim_by(rgb, ground, k)
    }
}

fn tier_table(table: &[u32], ground: [u8; 3], tier: usize) -> Vec<u32> {
    table
        .iter()
        .map(|&c| pack(tier_colour(unpack(c), ground, tier)))
        .collect()
}

/// The 16 category colours: the eight Okabe-Ito colours, then the same at
/// 60% saturation.
fn category_table() -> [u32; 16] {
    std::array::from_fn(|i| {
        let base = DISTRICT_COLOURS[i % 8];
        pack(if i < 8 {
            base
        } else {
            desaturate(base, REUSE_SATURATION)
        })
    })
}

/// Index in [`category_table`] of unit `u`: the Okabe-Ito colour for units
/// 0 to 7, the reduced set for every unit from 8 on.
fn category_index(u: u32) -> usize {
    (u % 8) as usize + if u >= 8 { 8 } else { 0 }
}

/// Structure-lens colour of every unit, as `table[category_index(u)]`.
pub(crate) fn unit_colour_table() -> [u32; 16] {
    category_table()
}

/// Index of unit `u` in [`unit_colour_table`].
pub(crate) fn unit_colour_index(u: u32) -> usize {
    category_index(u)
}

fn ramp_table(low: [u8; 3], high: [u8; 3]) -> [u32; RAMP_STEPS] {
    let (lo, hi) = (low.map(to_linear), high.map(to_linear));
    std::array::from_fn(|i| {
        let t = i as f32 / (RAMP_STEPS - 1) as f32;
        pack(std::array::from_fn(|c| {
            to_srgb(lo[c] + t * (hi[c] - lo[c]))
        }))
    })
}

fn unpack(c: u32) -> [u8; 3] {
    let b = c.to_le_bytes();
    [b[0], b[1], b[2]]
}

/// Values of the files that count for metrics: everything but ghosts.
fn metric_values(input: &SceneInput<'_>, v: &[f32]) -> Vec<f32> {
    input
        .files
        .iter()
        .zip(v)
        .filter(|(f, _)| f.shape != Shape::Ghost)
        .map(|(_, &x)| clean(x))
        .collect()
}

fn check(input: &SceneInput<'_>, values: &LensValues<'_>) -> Result<(), LensError> {
    check_lit(input, values, None, None)
}

fn check_lit(
    input: &SceneInput<'_>,
    values: &LensValues<'_>,
    lit: Option<&[bool]>,
    tiers: Option<&[u8]>,
) -> Result<(), LensError> {
    let expected = input.files.len();
    let colour_len = match values.colour {
        ColourSource::Category(c) => c.len(),
        ColourSource::Sequential(c) | ColourSource::TwoHue(c) => c.len(),
        ColourSource::Classes(c, _) => c.len(),
    };
    let lit_len = lit.map_or(expected, <[bool]>::len);
    let tiers_len = tiers.map_or(expected, <[u8]>::len);
    for got in [values.height.len(), colour_len, lit_len, tiers_len] {
        if got != expected {
            return Err(LensError::LengthMismatch { expected, got });
        }
    }
    Ok(())
}

/// Lens-independent grouping of one chunk's files into its merged blocks.
#[derive(Clone, Debug, PartialEq)]
struct ChunkPlan {
    key: u32,
    /// Per position in the chunk's tile order: its module, district and
    /// region block in the deepest tiles (chunk block indices). Regions are
    /// empty when the city has none.
    module_block: Vec<u32>,
    district_block: Vec<u32>,
    region_block: Vec<u32>,
    /// Per position: its weight in a block, the area of its inset
    /// footprint; 0 for ghosts, which are left out of block height and
    /// colour.
    weight: Vec<f32>,
    /// Per block: the block of the same key one tile up, or [`NO_BLOCK`]
    /// at the anchor tile. A parent's index is always below its
    /// children's.
    module_parent: Vec<u32>,
    district_parent: Vec<u32>,
    region_parent: Vec<u32>,
}

impl ChunkPlan {
    fn new(input: &SceneInput<'_>, ids: &BuildingIds, chunk: &SceneChunk) -> ChunkPlan {
        let city = input.city;
        let files = chunk_files(ids, chunk);
        let n = files.len();
        let has_regions = !city.regions.is_empty();
        let mut plan = ChunkPlan {
            key: chunk.key,
            module_block: vec![NO_BLOCK; n],
            district_block: vec![NO_BLOCK; n],
            region_block: if has_regions {
                vec![NO_BLOCK; n]
            } else {
                Vec::new()
            },
            weight: vec![0.0; n],
            module_parent: vec![NO_BLOCK; chunk.module_blocks.len()],
            district_parent: vec![NO_BLOCK; chunk.district_blocks.len()],
            region_parent: vec![NO_BLOCK; chunk.region_blocks.len()],
        };
        let n_region_keys = if has_regions {
            city.regions.len() + city.districts.len()
        } else {
            0
        };
        // Block order is `SceneChunk::build`'s: tile by tile, a tile's keys
        // in the order its buildings first name them.
        let mut m_stamp = vec![u32::MAX; city.modules.len()];
        let mut m_slot = vec![0u32; city.modules.len()];
        let mut d_stamp = vec![u32::MAX; city.districts.len()];
        let mut d_slot = vec![0u32; city.districts.len()];
        let mut r_stamp = vec![u32::MAX; n_region_keys];
        let mut r_slot = vec![0u32; n_region_keys];
        let mut m_of_block: Vec<u32> = Vec::with_capacity(chunk.module_blocks.len());
        let mut d_of_block: Vec<u32> = Vec::with_capacity(chunk.district_blocks.len());
        let mut r_of_block: Vec<u32> = Vec::with_capacity(chunk.region_blocks.len());
        let n_tiles = chunk.tiles.len();
        let (mut m_start, mut d_start, mut r_start) = (
            Vec::with_capacity(n_tiles + 1),
            Vec::with_capacity(n_tiles + 1),
            Vec::with_capacity(n_tiles + 1),
        );
        for (i, node) in chunk.tiles.iter().enumerate() {
            m_start.push(m_of_block.len() as u32);
            d_start.push(d_of_block.len() as u32);
            r_start.push(r_of_block.len() as u32);
            for pos in node.buildings.range() {
                let file = files[pos] as usize;
                let m = city.buildings[file].module as usize;
                if m_stamp[m] != i as u32 {
                    m_stamp[m] = i as u32;
                    m_slot[m] = m_of_block.len() as u32;
                    m_of_block.push(m as u32);
                }
                let d = city.modules[m].parent as usize;
                if d_stamp[d] != i as u32 {
                    d_stamp[d] = i as u32;
                    d_slot[d] = d_of_block.len() as u32;
                    d_of_block.push(d as u32);
                }
                if has_regions {
                    let r = crate::data::region_key(city, d);
                    if r_stamp[r] != i as u32 {
                        r_stamp[r] = i as u32;
                        r_slot[r] = r_of_block.len() as u32;
                        r_of_block.push(r as u32);
                    }
                    if node.is_leaf() {
                        plan.region_block[pos] = r_slot[r];
                    }
                }
                if node.is_leaf() {
                    plan.module_block[pos] = m_slot[m];
                    plan.district_block[pos] = d_slot[d];
                }
            }
        }
        m_start.push(m_of_block.len() as u32);
        d_start.push(d_of_block.len() as u32);
        r_start.push(r_of_block.len() as u32);
        assert_eq!(m_of_block.len(), chunk.module_blocks.len());
        assert_eq!(d_of_block.len(), chunk.district_blocks.len());
        assert_eq!(r_of_block.len(), chunk.region_blocks.len());

        // Parents: for each inner tile, index its blocks by key, then point
        // each child block at the one of its key.
        let link = |of_block: &[u32], start: &[u32], parent: &mut [u32], slot: &mut [u32]| {
            for (p, node) in chunk.tiles.iter().enumerate() {
                if node.is_leaf() {
                    continue;
                }
                for b in start[p]..start[p + 1] {
                    slot[of_block[b as usize] as usize] = b;
                }
                for c in node.children().range() {
                    for b in start[c]..start[c + 1] {
                        parent[b as usize] = slot[of_block[b as usize] as usize];
                    }
                }
            }
        };
        let mut slot = vec![0u32; city.modules.len()];
        link(&m_of_block, &m_start, &mut plan.module_parent, &mut slot);
        let mut slot = vec![0u32; city.districts.len()];
        link(&d_of_block, &d_start, &mut plan.district_parent, &mut slot);
        let mut slot = vec![0u32; n_region_keys];
        link(&r_of_block, &r_start, &mut plan.region_parent, &mut slot);

        for (pos, &f) in files.iter().enumerate() {
            if input.files[f as usize].shape != Shape::Ghost {
                let side = f32::from(city.buildings[f as usize].bucket) + 1.0;
                plan.weight[pos] = (side * (1.0 - 2.0 * PLOT_INSET)).powi(2);
            }
        }
        plan
    }
}

/// Lens-independent grouping of files into merged blocks, built once per
/// [`SceneData`] (and again only for the chunks an update rebuilt). It lets
/// [`build_lens_set`] aggregate without walking every tile's buildings
/// again for every lens; the blocks above the anchor depth fold from the
/// chunks through [`SceneData::links`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LensPlan {
    /// One per chunk of the scene, in its order.
    chunks: Vec<Arc<ChunkPlan>>,
}

impl LensPlan {
    /// Groups the files of `data`, which must have been built from `input`.
    #[must_use]
    pub fn new(input: &SceneInput<'_>, data: &SceneData) -> LensPlan {
        Self::rebuild(&LensPlan::default(), input, data, None)
    }

    /// The plan of `data` (rebuilt from `input` by [`SceneData::rebuild`]),
    /// regrouping only the chunks in `dirty` (keys; `None` for all) and
    /// sharing the others with `self`.
    #[must_use]
    pub fn rebuild(
        &self,
        input: &SceneInput<'_>,
        data: &SceneData,
        dirty: Option<&[u32]>,
    ) -> LensPlan {
        let chunks = data
            .chunks
            .iter()
            .map(|c| {
                let reuse = dirty.is_some_and(|d| !d.contains(&c.key));
                match self.chunks.binary_search_by_key(&c.key, |p| p.key) {
                    Ok(i) if reuse => Arc::clone(&self.chunks[i]),
                    _ => Arc::new(ChunkPlan::new(input, &data.ids, c)),
                }
            })
            .collect();
        LensPlan { chunks }
    }
}

/// Per-block sums, in `f64` so a root block over a million files stays exact
/// to the last colour step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Sums {
    area: f64,
    height: f64,
    rgb: [f64; 3],
}

impl Sums {
    fn add(&mut self, o: &Sums) {
        self.area += o.area;
        self.height += o.height;
        for i in 0..3 {
            self.rgb[i] += o.rgb[i];
        }
    }

    /// Mean height and colour, or a flat grey outline for a block of ghosts.
    fn finish(&self) -> (f32, u32) {
        if self.area <= 0.0 {
            let c = GHOST_BLOCK_RGB;
            return (GHOST_HEIGHT, pack_rgba(c[0], c[1], c[2], 255));
        }
        let c = self
            .rgb
            .map(|v| (v / self.area).round().clamp(0.0, 255.0) as u8);
        (
            (self.height / self.area) as f32,
            pack_rgba(c[0], c[1], c[2], 255),
        )
    }
}

/// Lens values of one chunk, laid out like it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChunkLens {
    pub key: u32,
    pub buildings: [Vec<(f32, u32)>; SHAPE_COUNT],
    pub module_blocks: Vec<(f32, u32)>,
    pub district_blocks: Vec<(f32, u32)>,
    pub region_blocks: Vec<(f32, u32)>,
    /// Sums of every block before finishing, per kind (module, district,
    /// region): the anchor tile's come first and feed the top.
    sums: [Vec<Sums>; 3],
}

/// Lens values of the blocks above the anchor depth, paged like
/// [`crate::TopBlocks`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TopLens {
    pub module_blocks: Paged<(f32, u32)>,
    pub district_blocks: Paged<(f32, u32)>,
    pub region_blocks: Paged<(f32, u32)>,
}

impl TopLens {
    /// The values of one kind (0 module, 1 district, 2 region).
    #[must_use]
    pub fn values(&self, kind: usize) -> &Paged<(f32, u32)> {
        match kind {
            0 => &self.module_blocks,
            1 => &self.district_blocks,
            _ => &self.region_blocks,
        }
    }
}

/// The scale a lens set was built with: a set can be updated chunk by chunk
/// only while it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Scale {
    /// The 99th percentiles of the height values and of separate colour
    /// values (0 when the colour is categorical or the height values).
    p_h: f32,
    p_c: f32,
    /// `ln(1 + p99)` of the height values.
    denom_h: f32,
    /// `ln(1 + p99)` of separate colour values, or NaN-free 0 when the
    /// colour is categorical or the height values.
    denom_c: f32,
    ramps: Option<ThemeRamps>,
    /// Built with a highlight set: the files outside it are dimmed.
    lit: bool,
    /// Built with tiers inside the highlight set (#449).
    tiered: bool,
    /// The kind of colour scale, and the classes of a class scale (by
    /// address): a set of one scale is never reused for another.
    colour: ScaleKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ScaleKind {
    #[default]
    Category,
    Sequential,
    TwoHue,
    Classes(usize),
}

impl ScaleKind {
    fn of(c: &ColourSource<'_>) -> ScaleKind {
        match c {
            ColourSource::Category(_) => ScaleKind::Category,
            ColourSource::Sequential(_) => ScaleKind::Sequential,
            ColourSource::TwoHue(_) => ScaleKind::TwoHue,
            ColourSource::Classes(_, classes) => ScaleKind::Classes(classes.as_ptr() as usize),
        }
    }
}

/// Height and colour of everything the renderer draws, laid out like
/// [`SceneData`]: one [`ChunkLens`] per chunk (its `buildings` like
/// [`SceneChunk::buildings`], its blocks like the chunk's blocks), and the
/// blocks above the anchor depth in `top`. Colour is packed sRGB, alpha
/// 255.
#[derive(Clone, Debug, Default)]
pub struct LensSet {
    pub chunks: Vec<Arc<ChunkLens>>,
    pub top: TopLens,
    scale: Scale,
    /// Sums of the top's blocks before finishing, per kind.
    top_sums: [Paged<Sums>; 3],
    /// The links the top was folded through.
    links: Option<Arc<TopLinks>>,
}

impl PartialEq for LensSet {
    /// Equal values; how they were scaled does not matter.
    fn eq(&self, o: &LensSet) -> bool {
        self.top == o.top
            && self.chunks.len() == o.chunks.len()
            && self.chunks.iter().zip(&o.chunks).all(|(a, b)| a == b)
    }
}

impl LensSet {
    /// The 99th percentiles the set was scaled with: of the height values,
    /// and of separate colour values (0 when the colour is categorical or
    /// follows the height).
    #[must_use]
    pub fn percentiles(&self) -> (f32, f32) {
        (self.scale.p_h, self.scale.p_c)
    }

    /// The values of the chunk with `key`.
    #[must_use]
    pub fn chunk(&self, key: u32) -> Option<&ChunkLens> {
        self.chunks
            .binary_search_by_key(&key, |c| c.key)
            .ok()
            .map(|i| &*self.chunks[i])
    }
}

/// Aggregates per-position height and colour into one chunk's blocks of one
/// kind; returns the sums before finishing.
fn aggregate(
    plan: &ChunkPlan,
    pos_block: &[u32],
    parent: &[u32],
    heights: &[f32],
    colours: &[u32],
) -> Vec<Sums> {
    let mut sums = vec![Sums::default(); parent.len()];
    for p in 0..pos_block.len() {
        let w = f64::from(plan.weight[p]);
        if w > 0.0 {
            let s = &mut sums[pos_block[p] as usize];
            let c = unpack(colours[p]);
            s.area += w;
            s.height += w * f64::from(heights[p]);
            for i in 0..3 {
                s.rgb[i] += w * f64::from(c[i]);
            }
        }
    }
    for b in (0..parent.len()).rev() {
        if parent[b] != NO_BLOCK {
            let s = sums[b];
            sums[parent[b] as usize].add(&s);
        }
    }
    sums
}

/// How to turn a file's values into height and colour.
struct Looks<'a> {
    values: &'a LensValues<'a>,
    denom_h: f32,
    denom_c: f32,
    /// The colour table of the scale: categories, a ramp of
    /// [`RAMP_STEPS`] or classes.
    table: Vec<u32>,
    /// The colour follows the height values (the Size lens).
    same: bool,
    /// The highlight set, one per file: files outside it take the dimmed
    /// table.
    lit: Option<&'a [bool]>,
    dim_table: Vec<u32>,
    /// Each file's tier inside the highlight set (#449), and the tables of
    /// tiers 1 and up (tier 0 takes the plain table).
    tiers: Option<&'a [u8]>,
    tier_tables: [Vec<u32>; HIGHLIGHT_TIERS],
}

fn t_of(v: f32, denom: f32) -> f32 {
    let v = clean(v);
    if v <= 0.0 || denom <= 0.0 {
        0.0
    } else {
        (v.ln_1p() / denom).min(1.0)
    }
}

fn height_of(t: f32, shape: Shape) -> f32 {
    shape_height(shape, MIN_HEIGHT + (MAX_HEIGHT - MIN_HEIGHT) * t)
}

fn lut_of(table: &[u32], t: f32) -> u32 {
    table[(t * (RAMP_STEPS - 1) as f32).round() as usize]
}

impl Looks<'_> {
    fn of(&self, file: usize, shape: Shape) -> (f32, u32) {
        let v = self.values.height[file];
        let dim = self.lit.is_some_and(|m| !m[file]);
        let tier = self
            .tiers
            .map_or(0, |t| usize::from(t[file]).min(HIGHLIGHT_TIERS - 1));
        let table = if dim {
            &self.dim_table
        } else if tier > 0 {
            &self.tier_tables[tier]
        } else {
            &self.table
        };
        let h = t_of(v, self.denom_h);
        let colour = match self.values.colour {
            ColourSource::Category(units) => table[category_index(units[file])],
            ColourSource::Sequential(_) | ColourSource::TwoHue(_) if self.same => lut_of(table, h),
            ColourSource::Sequential(c) | ColourSource::TwoHue(c) => {
                lut_of(table, t_of(c[file], self.denom_c))
            }
            ColourSource::Classes(c, _) => {
                let k = usize::from(c[file]);
                table[if k < table.len() { k } else { 0 }]
            }
        };
        (height_of(h, shape), colour)
    }
}

/// The file indices of a chunk's buildings, in its tile order.
fn chunk_files(ids: &BuildingIds, chunk: &SceneChunk) -> Vec<u32> {
    chunk
        .ids
        .iter()
        .map(|&id| ids.file(id).expect("a chunk's ids belong to files"))
        .collect()
}

fn chunk_lens(
    input: &SceneInput<'_>,
    ids: &BuildingIds,
    plan: &ChunkPlan,
    chunk: &SceneChunk,
    looks: &Looks<'_>,
) -> ChunkLens {
    let n = chunk.ids.len();
    let mut heights = Vec::with_capacity(n);
    let mut colours = Vec::with_capacity(n);
    let mut buildings: [Vec<(f32, u32)>; SHAPE_COUNT] =
        std::array::from_fn(|s| Vec::with_capacity(chunk.buildings[s].len()));
    for &id in &chunk.ids {
        let f = ids.file(id).expect("a chunk's ids belong to files");
        let shape = input.files[f as usize].shape;
        let (h, c) = looks.of(f as usize, shape);
        heights.push(h);
        colours.push(c);
        buildings[shape.index()].push((h, c));
    }
    let m = aggregate(
        plan,
        &plan.module_block,
        &plan.module_parent,
        &heights,
        &colours,
    );
    let d = aggregate(
        plan,
        &plan.district_block,
        &plan.district_parent,
        &heights,
        &colours,
    );
    let r = aggregate(
        plan,
        &plan.region_block,
        &plan.region_parent,
        &heights,
        &colours,
    );
    ChunkLens {
        key: chunk.key,
        buildings,
        module_blocks: m.iter().map(Sums::finish).collect(),
        district_blocks: d.iter().map(Sums::finish).collect(),
        region_blocks: r.iter().map(Sums::finish).collect(),
        sums: [m, d, r],
    }
}

/// Folds the top's blocks from the chunks' anchor tiles, children added in
/// descending tile order. With `prev` built over the same links, only the
/// blocks above an anchor-tile block whose sums changed are folded again.
fn top_lens(
    data: &SceneData,
    chunks: &[Arc<ChunkLens>],
    prev: Option<&LensSet>,
) -> (TopLens, [Paged<Sums>; 3]) {
    let links = &data.links;
    let prev = prev.filter(|p| {
        p.links.as_ref().is_some_and(|l| Arc::ptr_eq(l, links)) && p.chunks.len() == chunks.len()
    });
    let mut values: [Paged<(f32, u32)>; 3] = Default::default();
    let mut all: [Paged<Sums>; 3] = Default::default();
    for kind in 0..3 {
        let n = links.start[kind].len().saturating_sub(1);
        let (mut sums, mut vals, marked) = match prev {
            Some(p) => {
                let mut marked = vec![false; n];
                for (ci, (new, old)) in chunks.iter().zip(&p.chunks).enumerate() {
                    if Arc::ptr_eq(new, old) {
                        continue;
                    }
                    let roots = links.root_parent[kind][ci].len();
                    for b in 0..roots {
                        if new.sums[kind].get(b) == old.sums[kind].get(b) {
                            continue;
                        }
                        let mut q = links.root_parent[kind][ci][b];
                        while q != NO_BLOCK && !marked[q as usize] {
                            marked[q as usize] = true;
                            q = links.parent[kind][q as usize];
                        }
                    }
                }
                (
                    p.top_sums[kind].clone(),
                    p.top.values(kind).clone(),
                    Some(marked),
                )
            }
            None => (
                std::iter::repeat_n(Sums::default(), n).collect(),
                std::iter::repeat_n((0.0, 0), n).collect(),
                None,
            ),
        };
        // Children have higher indices: fold deepest first.
        for b in (0..n).rev() {
            if marked.as_ref().is_some_and(|m| !m[b]) {
                continue;
            }
            let mut s = Sums::default();
            let kids = &links.children[kind]
                [links.start[kind][b] as usize..links.start[kind][b + 1] as usize];
            for &(src, i) in kids {
                let c = if src == TOP_CHUNK {
                    sums[i as usize]
                } else {
                    chunks[src as usize].sums[kind][i as usize]
                };
                s.add(&c);
            }
            sums.set(b, s);
            vals.set(b, s.finish());
        }
        values[kind] = vals;
        all[kind] = sums;
    }
    let [module_blocks, district_blocks, region_blocks] = values;
    (
        TopLens {
            module_blocks,
            district_blocks,
            region_blocks,
        },
        all,
    )
}

/// Builds the height and colour of every building and merged block of
/// `data` (built from `input`, and `plan` from both) under a lens. Merged
/// blocks take the area-weighted mean of their buildings, ghosts left out, as
/// [`SceneData::build`] does.
///
/// # Errors
/// [`LensError::LengthMismatch`] when an input array is not one per file,
/// or the plan is not of `data`.
pub fn build_lens_set(
    input: &SceneInput<'_>,
    plan: &LensPlan,
    data: &SceneData,
    values: &LensValues<'_>,
    ramps: ThemeRamps,
) -> Result<LensSet, LensError> {
    rebuild_lens_set(Reuse::default(), input, plan, data, values, ramps)
}

/// What a lens set may take from an earlier one.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reuse<'a> {
    /// The earlier set: chunks not in `dirty` are taken from it when it was
    /// built with the same scale (the same percentiles and ramps).
    pub prev: Option<&'a LensSet>,
    /// Keys of the chunks whose files or values changed.
    pub dirty: &'a [u32],
    /// The 99th percentiles (height, colour) when the caller knows they did
    /// not change ([`LensSet::percentiles`] of `prev`): saves a pass over
    /// every value.
    pub percentiles: Option<(f32, f32)>,
}

/// Like [`build_lens_set`], reusing what `reuse` allows. With nothing to
/// reuse, builds everything. The result is exactly what [`build_lens_set`]
/// gives when `reuse.dirty` names every chunk whose files or values changed
/// and `reuse.percentiles`, if given, are the percentiles of `values`.
///
/// # Errors
/// As [`build_lens_set`].
pub fn rebuild_lens_set(
    reuse: Reuse<'_>,
    input: &SceneInput<'_>,
    plan: &LensPlan,
    data: &SceneData,
    values: &LensValues<'_>,
    ramps: ThemeRamps,
) -> Result<LensSet, LensError> {
    rebuild_lens_set_lit(reuse, input, plan, data, values, None, ramps)
}

/// Like [`rebuild_lens_set`], with a highlight set (#348, decision 0038):
/// `lit` holds one entry per file, and the files outside it take their
/// lens colour dimmed toward the theme ground ([`dim_colour`]); the files
/// in it keep theirs. Heights are the lens's own. Merged blocks average
/// their buildings as always, so a block glows by the share of its area
/// that is lit. With `reuse`, `dirty` must also name every chunk whose
/// files changed membership, and `prev` is taken only when it was built
/// with a highlight set too (or without, for `None`).
///
/// # Errors
/// As [`build_lens_set`]; also when `lit` is not one per file.
pub fn rebuild_lens_set_lit(
    reuse: Reuse<'_>,
    input: &SceneInput<'_>,
    plan: &LensPlan,
    data: &SceneData,
    values: &LensValues<'_>,
    lit: Option<&[bool]>,
    ramps: ThemeRamps,
) -> Result<LensSet, LensError> {
    rebuild_lens_set_tiered(reuse, input, plan, data, values, lit, None, ramps)
}

/// Like [`rebuild_lens_set_lit`], with strengths inside the highlight set
/// (#449): `tiers` holds one entry per file, and a lit file of tier `t`
/// takes its lens colour dimmed by [`TIER_DIM`]`[t]` ([`tier_colour`]).
/// Files outside the set are dimmed as always; `tiers` without `lit` does
/// nothing. With `reuse`, `prev` is taken only when it was built with tiers
/// too (or without, for `None`), and `dirty` must also name every chunk
/// whose files changed tier.
///
/// # Errors
/// As [`rebuild_lens_set_lit`]; also when `tiers` is not one per file.
#[allow(clippy::too_many_arguments)]
pub fn rebuild_lens_set_tiered(
    reuse: Reuse<'_>,
    input: &SceneInput<'_>,
    plan: &LensPlan,
    data: &SceneData,
    values: &LensValues<'_>,
    lit: Option<&[bool]>,
    tiers: Option<&[u8]>,
    ramps: ThemeRamps,
) -> Result<LensSet, LensError> {
    let tiers = tiers.filter(|_| lit.is_some());
    let Reuse {
        prev,
        dirty,
        percentiles,
    } = reuse;
    check_lit(input, values, lit, tiers)?;
    if plan.chunks.len() != data.chunks.len()
        || plan
            .chunks
            .iter()
            .zip(&data.chunks)
            .any(|(p, c)| p.key != c.key || p.weight.len() != c.ids.len())
    {
        return Err(LensError::LengthMismatch {
            expected: data.chunks.len(),
            got: plan.chunks.len(),
        });
    }
    let (looks, scale) = calibrated(input, values, lit, tiers, ramps, percentiles);
    let prev = prev.filter(|p| p.scale == scale);
    let chunks: Vec<Arc<ChunkLens>> = data
        .chunks
        .iter()
        .zip(&plan.chunks)
        .map(|(c, p)| {
            if let Some(old) = prev.filter(|_| !dirty.contains(&c.key)).and_then(|p| {
                p.chunks
                    .binary_search_by_key(&c.key, |l| l.key)
                    .ok()
                    .map(|i| &p.chunks[i])
            }) {
                Arc::clone(old)
            } else {
                Arc::new(chunk_lens(input, &data.ids, p, c, &looks))
            }
        })
        .collect();
    let (top, top_sums) = top_lens(data, &chunks, prev);
    Ok(LensSet {
        chunks,
        top,
        scale,
        top_sums,
        links: Some(Arc::clone(&data.links)),
    })
}

/// The same calibration and palette for native buildings and the block map.
fn calibrated<'a>(
    input: &SceneInput<'_>,
    values: &'a LensValues<'a>,
    lit: Option<&'a [bool]>,
    tiers: Option<&'a [u8]>,
    ramps: ThemeRamps,
    percentiles: Option<(f32, f32)>,
) -> (Looks<'a>, Scale) {
    let ramp_values = match values.colour {
        ColourSource::Sequential(c) | ColourSource::TwoHue(c) => Some(c),
        ColourSource::Category(_) | ColourSource::Classes(..) => None,
    };
    let same = ramp_values.is_some_and(|c| std::ptr::eq(c, values.height));
    let (p_h, p_c) = percentiles.unwrap_or_else(|| {
        let p_h = p99(&metric_values(input, values.height));
        let p_c = match ramp_values {
            Some(c) if !same => p99(&metric_values(input, c)),
            _ => 0.0,
        };
        (p_h, p_c)
    });
    let denom_h = clean(p_h).ln_1p();
    let denom_c = match ramp_values {
        Some(_) if !same => p_c.ln_1p(),
        _ => 0.0,
    };
    let scale = Scale {
        p_h,
        p_c,
        denom_h,
        denom_c,
        ramps: Some(ramps),
        lit: lit.is_some(),
        tiered: tiers.is_some(),
        colour: ScaleKind::of(&values.colour),
    };
    let table: Vec<u32> = match values.colour {
        ColourSource::Category(_) => category_table().to_vec(),
        ColourSource::Sequential(_) => ramp_table(ramps.low, ramps.high).to_vec(),
        ColourSource::TwoHue(_) => ramp_table(ramps.two_low, ramps.two_high).to_vec(),
        ColourSource::Classes(_, classes) => {
            let t: Vec<u32> = classes
                .iter()
                .take(MAX_CLASSES)
                .map(|c| pack(c.colour.rgb(ramps)))
                .collect();
            if t.is_empty() {
                vec![pack(ramps.low)]
            } else {
                t
            }
        }
    };
    let dim_table = if lit.is_some() {
        table
            .iter()
            .map(|&c| pack(dim_colour(unpack(c), ramps.ground)))
            .collect()
    } else {
        table.clone()
    };
    let tier_tables: [Vec<u32>; HIGHLIGHT_TIERS] = std::array::from_fn(|t| {
        if tiers.is_some() && t > 0 {
            tier_table(&table, ramps.ground, t)
        } else {
            Vec::new()
        }
    });
    let looks = Looks {
        values,
        denom_h,
        denom_c,
        table,
        same,
        lit,
        dim_table,
        tiers,
        tier_tables,
    };
    (looks, scale)
}

/// File-level styles for a block map. Calibrate once over the whole scene,
/// then sample only the buildings the view needs, independent of file rank.
pub struct BlockStyles<'a>(Looks<'a>);

impl<'a> BlockStyles<'a> {
    /// # Errors
    /// Returns a length mismatch if the lens does not cover the scene.
    pub fn new(
        input: &SceneInput<'_>,
        values: &'a LensValues<'a>,
        ramps: ThemeRamps,
    ) -> Result<Self, LensError> {
        check(input, values)?;
        Ok(Self(calibrated(input, values, None, None, ramps, None).0))
    }

    /// Normalised height (0 to 1) and sRGB, by building index. All files
    /// are blocks here, so no slab or tile overrides the metric height.
    #[must_use]
    pub fn get(&self, building: u32) -> Option<(f32, [u8; 3])> {
        let i = building as usize;
        self.0.values.height.get(i)?;
        let (height, colour) = self.0.of(i, Shape::Tower);
        Some((
            (height - MIN_HEIGHT) / (MAX_HEIGHT - MIN_HEIGHT),
            unpack(colour),
        ))
    }
}

/// The legend of a lens: its name, colour scale and height meaning with real
/// units, over the files that count for metrics.
///
/// # Errors
/// [`LensError::LengthMismatch`] when an input array is not one per file.
pub fn legend(
    lens: LensId,
    input: &SceneInput<'_>,
    values: &LensValues<'_>,
    ramps: ThemeRamps,
) -> Result<Legend, LensError> {
    check(input, values)?;
    let def = lens.def();
    let range = |v: &[f32]| {
        let (lo, hi) = v.iter().fold((f32::INFINITY, 0.0f32), |(lo, hi), &x| {
            (lo.min(x), hi.max(x))
        });
        (if v.is_empty() { 0.0 } else { lo }, hi)
    };
    let h = metric_values(input, values.height);
    let (min, max) = range(&h);
    let colour_unit = match def.colour {
        ColourDef::Height { unit } | ColourDef::Ramp { unit, .. } => unit,
        ColourDef::Units | ColourDef::Classes { .. } => "",
    };
    let colour = match values.colour {
        ColourSource::Category(_) => LegendScale::Categories {
            units: input.unit_count,
        },
        ColourSource::Sequential(c) => {
            let v = metric_values(input, c);
            let (lo, hi) = range(&v);
            LegendScale::Sequential {
                unit: colour_unit,
                min: lo,
                p99: p99(&v),
                max: hi,
                low: ramps.low,
                high: ramps.high,
            }
        }
        ColourSource::TwoHue(c) => {
            let v = metric_values(input, c);
            let (lo, hi) = range(&v);
            LegendScale::TwoHue {
                unit: colour_unit,
                min: lo,
                p99: p99(&v),
                max: hi,
                low: ramps.two_low,
                high: ramps.two_high,
            }
        }
        ColourSource::Classes(c, classes) => {
            let classes = &classes[..classes.len().min(MAX_CLASSES)];
            let mut files = vec![0u32; classes.len()];
            for (f, &k) in input.files.iter().zip(c) {
                if f.shape != Shape::Ghost && !files.is_empty() {
                    let k = usize::from(k);
                    let k = if k < files.len() { k } else { 0 };
                    files[k] += 1;
                }
            }
            LegendScale::Classes(
                classes
                    .iter()
                    .zip(files)
                    .map(|(c, files)| LegendClass {
                        name: c.name,
                        colour: c.colour,
                        files,
                    })
                    .collect(),
            )
        }
    };
    Ok(Legend {
        name: def.name,
        colour,
        height_unit: def.height_unit,
        min,
        max,
        p99: p99(&h),
        note: def.note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_table() {
        let p = 1000.0;
        let t = |v: f32| height_for(v, p, Shape::Tower);
        assert_eq!(t(0.0), 1.0);
        assert!((t(p) - 40.0).abs() < 1e-4);
        assert_eq!(t(p * 10.0), 40.0);
        // 1 + 39 ln(1+31.6)/ln(1001) ≈ 20.5 at the geometric middle.
        let mid = (p + 1.0).sqrt() - 1.0;
        assert!((t(mid) - 20.5).abs() < 1e-3, "{}", t(mid));
        let mut last = 0.0;
        for k in 0..=100 {
            let h = t(p * k as f32 / 100.0);
            assert!(h >= last);
            last = h;
        }
    }

    #[test]
    fn flat_shapes_ignore_the_lens() {
        for v in [0.0, 5.0, 1e9] {
            assert_eq!(height_for(v, 100.0, Shape::Tile), 0.5);
            assert_eq!(height_for(v, 100.0, Shape::Slab), 0.5);
        }
    }

    #[test]
    fn zero_percentile_does_not_divide_by_zero() {
        for v in [0.0, 1.0, 1e6] {
            let h = height_for(v, 0.0, Shape::Tower);
            assert_eq!(h, 1.0);
        }
        assert_eq!(height_for(f32::NAN, 10.0, Shape::Tower), 1.0);
        assert_eq!(height_for(-3.0, 10.0, Shape::Tower), 1.0);
        assert_eq!(height_for(3.0, f32::NAN, Shape::Tower), 1.0);
    }

    #[test]
    fn percentile_cases() {
        assert_eq!(p99(&[]), 0.0);
        assert_eq!(p99(&[7.0]), 7.0);
        assert_eq!(p99(&[5.0; 10]), 5.0);
        let v: Vec<f32> = (1..=100).map(|x| x as f32).collect();
        assert_eq!(p99(&v), 99.0);
        let mut shuffled = v.clone();
        shuffled.reverse();
        assert_eq!(p99(&shuffled), 99.0);
        let v: Vec<f32> = (1..=101).map(|x| x as f32).collect();
        assert_eq!(p99(&v), 100.0); // ceil(0.99 * 101) = 100
        assert_eq!(p99(&[1.0, f32::NAN, -4.0]), 1.0);
        // Ties at the top.
        assert_eq!(p99(&[1.0, 9.0, 9.0, 9.0]), 9.0);
    }

    #[test]
    fn category_indices() {
        for (u, want) in [(0, 0), (7, 7), (8, 8), (15, 15), (16, 8), (u32::MAX, 15)] {
            assert_eq!(category_index(u), want, "unit {u}");
        }
    }

    #[test]
    fn palette_values() {
        let t = category_table();
        let hex = [
            0xE69F00u32,
            0x56B4E9,
            0x009E73,
            0xF0E442,
            0x0072B2,
            0xD55E00,
            0xCC79A7,
            0x9AA3B2,
        ];
        for (i, h) in hex.iter().enumerate() {
            let want = pack_rgba((h >> 16) as u8, (h >> 8) as u8, *h as u8, 255);
            assert_eq!(t[i], want, "colour {i}");
            assert_ne!(t[i + 8], t[i], "variant {i} must differ");
        }
        // Same hue direction, less saturated: spread of channels shrinks.
        for i in 0..8 {
            let (a, b) = (unpack(t[i]), unpack(t[i + 8]));
            let spread = |c: [u8; 3]| c.iter().max().unwrap() - c.iter().min().unwrap();
            assert!(spread(b) < spread(a), "variant {i}");
        }
        // A grey stays grey.
        assert_eq!(desaturate([0x80, 0x80, 0x80], 0.6), [0x80, 0x80, 0x80]);
    }

    #[test]
    fn ramps_run_the_right_way() {
        let lum = |c: u32| {
            let [r, g, b] = unpack(c);
            0.2126 * to_linear(r) + 0.7152 * to_linear(g) + 0.0722 * to_linear(b)
        };
        let r = ThemeRamps::NIGHT;
        let night = ramp_table(r.low, r.high);
        assert_eq!(night[0], pack(ThemeRamps::NIGHT.low));
        assert_eq!(night[255], pack(ThemeRamps::NIGHT.high));
        assert!(night.windows(2).all(|w| lum(w[0]) <= lum(w[1])));
        let r = ThemeRamps::BLUEPRINT;
        let blue = ramp_table(r.low, r.high);
        assert_eq!(blue[255], pack(ThemeRamps::BLUEPRINT.high));
        assert!(blue.windows(2).all(|w| lum(w[0]) >= lum(w[1])));
        // The two-hue ramps run the same way as the one-hue ones, so their
        // order reads without colour too.
        // Channels move in opposite directions, so rounding to 8 bits can
        // step back by a hair: within 0.002 of luminance.
        let r = ThemeRamps::NIGHT;
        let two = ramp_table(r.two_low, r.two_high);
        assert!(two.windows(2).all(|w| lum(w[0]) <= lum(w[1]) + 0.002));
        assert!(lum(two[0]) + 0.2 < lum(two[255]));
        let r = ThemeRamps::BLUEPRINT;
        let two = ramp_table(r.two_low, r.two_high);
        assert!(two.windows(2).all(|w| lum(w[0]) + 0.002 >= lum(w[1])));
        assert!(lum(two[0]) > lum(two[255]) + 0.2);
    }
}
