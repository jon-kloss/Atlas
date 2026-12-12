//! Lenses: per-file values turned into the height and colour of every
//! building and merged block (SDD 4.1 "Height", 4.4, 9).
//!
//! M1 ships [`LensId::Structure`] (colour = unit, height = reach) and
//! [`LensId::Size`] (colour and height = lines of code). The caller gives one
//! value per file in [`LensValues`]; [`build_lens_set`] returns a
//! [`LensSet`] laid out like [`SceneData`], which the renderer writes into
//! one of the two per-instance slots and blends on the GPU.
//!
//! Everything here is pure and deterministic in colour. Heights use `ln`,
//! which may differ in the last bit between platforms: they are display data
//! and never reach the lock file, so compare them with a tolerance.

use crate::data::{
    DISTRICT_COLOURS, GHOST_BLOCK_RGB, GHOST_HEIGHT, LENS_MAX_HEIGHT, PLOT_INSET, SceneData,
    pack_rgba, shape_height,
};
use crate::input::{SHAPE_COUNT, SceneInput, Shape};

/// Lenses shipped in M1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LensId {
    /// Colour = unit, height = reach.
    Structure,
    /// Colour and height = non-blank, non-comment lines of code.
    Size,
}

impl LensId {
    pub const ALL: [LensId; 2] = [LensId::Structure, LensId::Size];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            LensId::Structure => "Structure",
            LensId::Size => "Size",
        }
    }
}

/// What colours a file.
#[derive(Clone, Copy, Debug)]
pub enum ColourSource<'a> {
    /// A category index per file (the unit): Okabe-Ito, 60% saturation from
    /// the ninth on.
    Category(&'a [u32]),
    /// A value per file on a one-hue ramp, log scale to the 99th percentile.
    Sequential(&'a [f32]),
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
}

impl ThemeRamps {
    /// Night: dark to bright, ending on "Depends on" `#5CC8FF`.
    pub const NIGHT: ThemeRamps = ThemeRamps {
        low: [0x10, 0x28, 0x3A],
        high: [0x5C, 0xC8, 0xFF],
    };
    /// Blueprint: light to dark ink, ending on "Depends on" `#0072B2`.
    pub const BLUEPRINT: ThemeRamps = ThemeRamps {
        low: [0xD6, 0xE8, 0xF5],
        high: [0x00, 0x72, 0xB2],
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

/// Height and colour of everything the renderer draws, in the order of
/// [`SceneData`]: `buildings` like [`SceneData::buildings`], the block
/// vectors like [`SceneData::module_blocks`], [`SceneData::district_blocks`]
/// and [`SceneData::region_blocks`]. Colour is packed sRGB, alpha 255.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LensSet {
    pub buildings: [Vec<(f32, u32)>; SHAPE_COUNT],
    pub module_blocks: Vec<(f32, u32)>,
    pub district_blocks: Vec<(f32, u32)>,
    pub region_blocks: Vec<(f32, u32)>,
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

fn ramp_table(r: ThemeRamps) -> [u32; RAMP_STEPS] {
    let (lo, hi) = (r.low.map(to_linear), r.high.map(to_linear));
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
    let expected = input.files.len();
    let colour_len = match values.colour {
        ColourSource::Category(c) => c.len(),
        ColourSource::Sequential(c) => c.len(),
    };
    for got in [values.height.len(), colour_len] {
        if got != expected {
            return Err(LensError::LengthMismatch { expected, got });
        }
    }
    Ok(())
}

/// Lens-independent grouping of files into merged blocks, built once per
/// [`SceneData`]. It lets [`build_lens_set`] aggregate in file order (no random
/// reads) and fold leaf blocks into their parents, instead of walking every
/// tile's buildings again for every lens.
#[derive(Clone, Debug)]
pub struct LensPlan {
    /// Per file: its module block and district block in the deepest tiles
    /// (indices into [`SceneData::module_blocks`] and `district_blocks`).
    file_module_block: Vec<u32>,
    file_district_block: Vec<u32>,
    /// Per file: its region block in the deepest tiles; empty when the city
    /// has no regions.
    file_region_block: Vec<u32>,
    /// Per file: its weight in a block, the area of its inset footprint;
    /// 0 for ghosts, which are left out of block height and colour.
    weight: Vec<f32>,
    /// Per block: the block of the same module (district) one level up, or
    /// [`NO_BLOCK`] at the root. A parent's index is always below its
    /// children's.
    module_parent: Vec<u32>,
    district_parent: Vec<u32>,
    region_parent: Vec<u32>,
}

const NO_BLOCK: u32 = u32::MAX;

impl LensPlan {
    /// Groups the files of `data`, which must have been built from `input`.
    #[must_use]
    pub fn new(input: &SceneInput<'_>, data: &SceneData) -> LensPlan {
        let city = input.city;
        let tree = &data.tree;
        let n_files = input.files.len();
        let mut plan = LensPlan {
            file_module_block: vec![NO_BLOCK; n_files],
            file_district_block: vec![NO_BLOCK; n_files],
            weight: vec![0.0; n_files],
            module_parent: vec![NO_BLOCK; data.module_blocks.len()],
            district_parent: vec![NO_BLOCK; data.district_blocks.len()],
            file_region_block: Vec::new(),
            region_parent: vec![NO_BLOCK; data.region_blocks.len()],
        };
        let has_regions = !city.regions.is_empty();
        if has_regions {
            plan.file_region_block = vec![NO_BLOCK; n_files];
        }
        let n_region_keys = if has_regions {
            city.regions.len() + city.districts.len()
        } else {
            0
        };
        let mut r_stamp = vec![u32::MAX; n_region_keys];
        let mut r_slot = vec![0u32; n_region_keys];
        let mut r_of_block: Vec<u32> = Vec::with_capacity(data.region_blocks.len());
        let mut r_start = Vec::with_capacity(tree.nodes.len() + 1);
        // Block order is `SceneData::build`'s: node by node, a node's
        // modules (districts) in the order its buildings first name them.
        let mut m_stamp = vec![u32::MAX; city.modules.len()];
        let mut m_slot = vec![0u32; city.modules.len()];
        let mut d_stamp = vec![u32::MAX; city.districts.len()];
        let mut d_slot = vec![0u32; city.districts.len()];
        // Per block, the module (district) it belongs to, and the first
        // block of each node.
        let mut m_of_block: Vec<u32> = Vec::with_capacity(data.module_blocks.len());
        let mut d_of_block: Vec<u32> = Vec::with_capacity(data.district_blocks.len());
        let mut m_start = Vec::with_capacity(tree.nodes.len() + 1);
        let mut d_start = Vec::with_capacity(tree.nodes.len() + 1);
        for (i, node) in tree.nodes.iter().enumerate() {
            m_start.push(m_of_block.len() as u32);
            d_start.push(d_of_block.len() as u32);
            r_start.push(r_of_block.len() as u32);
            for pos in node.buildings.range() {
                let file = tree.building_order[pos] as usize;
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
                        plan.file_region_block[file] = r_slot[r];
                    }
                }
                if node.is_leaf() {
                    plan.file_module_block[file] = m_slot[m];
                    plan.file_district_block[file] = d_slot[d];
                }
            }
        }
        m_start.push(m_of_block.len() as u32);
        d_start.push(d_of_block.len() as u32);
        r_start.push(r_of_block.len() as u32);
        assert_eq!(r_of_block.len(), data.region_blocks.len());
        assert_eq!(m_of_block.len(), data.module_blocks.len());
        assert_eq!(d_of_block.len(), data.district_blocks.len());

        // Parents: for each inner node, index its blocks by module, then
        // point each child block at the one of its module.
        let link = |of_block: &[u32], start: &[u32], parent: &mut [u32], slot: &mut [u32]| {
            for (p, node) in tree.nodes.iter().enumerate() {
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
        // A district block's key is the district, but `link` reads `of_block`
        // as the key of the block: districts already are.
        link(&d_of_block, &d_start, &mut plan.district_parent, &mut slot);
        let mut slot = vec![0u32; n_region_keys];
        link(&r_of_block, &r_start, &mut plan.region_parent, &mut slot);

        for (f, b) in city.buildings.iter().enumerate() {
            if input.files[f].shape != Shape::Ghost {
                let side = f32::from(b.bucket) + 1.0;
                plan.weight[f] = (side * (1.0 - 2.0 * PLOT_INSET)).powi(2);
            }
        }
        plan
    }
}

/// Per-block sums, in `f64` so a root block over a million files stays exact
/// to the last colour step.
#[derive(Clone, Copy, Default)]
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

/// Aggregates per-file height and colour into the blocks of one kind.
fn aggregate(
    plan: &LensPlan,
    file_block: &[u32],
    parent: &[u32],
    heights: &[f32],
    colours: &[u32],
) -> Vec<(f32, u32)> {
    let mut sums = vec![Sums::default(); parent.len()];
    for f in 0..file_block.len() {
        let w = f64::from(plan.weight[f]);
        if w > 0.0 {
            let s = &mut sums[file_block[f] as usize];
            let c = unpack(colours[f]);
            s.area += w;
            s.height += w * f64::from(heights[f]);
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
    sums.iter().map(Sums::finish).collect()
}

/// Builds the height and colour of every building and merged block of
/// `data` (built from `input`, and `plan` from both) under a lens. Merged
/// blocks take the area-weighted mean of their buildings, ghosts left out, as
/// [`SceneData::build`] does.
///
/// # Errors
/// [`LensError::LengthMismatch`] when an input array is not one per file.
pub fn build_lens_set(
    input: &SceneInput<'_>,
    plan: &LensPlan,
    data: &SceneData,
    values: &LensValues<'_>,
    ramps: ThemeRamps,
) -> Result<LensSet, LensError> {
    check(input, values)?;
    if plan.weight.len() != input.files.len() {
        return Err(LensError::LengthMismatch {
            expected: input.files.len(),
            got: plan.weight.len(),
        });
    }
    for (expected, got) in [
        (data.module_blocks.len(), plan.module_parent.len()),
        (data.district_blocks.len(), plan.district_parent.len()),
        (data.region_blocks.len(), plan.region_parent.len()),
    ] {
        if expected != got {
            return Err(LensError::LengthMismatch { expected, got });
        }
    }
    let p = p99(&metric_values(input, values.height));
    let denom_h = clean(p).ln_1p();
    let t_of = |v: f32, denom: f32| {
        let v = clean(v);
        if v <= 0.0 || denom <= 0.0 {
            0.0
        } else {
            (v.ln_1p() / denom).min(1.0)
        }
    };
    let height_of =
        |t: f32, shape: Shape| shape_height(shape, MIN_HEIGHT + (MAX_HEIGHT - MIN_HEIGHT) * t);
    let lut_of =
        |table: &[u32; RAMP_STEPS], t: f32| table[(t * (RAMP_STEPS - 1) as f32).round() as usize];

    let n = input.files.len();
    let mut heights = Vec::with_capacity(n);
    let mut colours = Vec::with_capacity(n);
    match values.colour {
        ColourSource::Category(units) => {
            let table = category_table();
            for (f, (&v, &u)) in input.files.iter().zip(values.height.iter().zip(units)) {
                heights.push(height_of(t_of(v, denom_h), f.shape));
                colours.push(table[category_index(u)]);
            }
        }
        ColourSource::Sequential(c) => {
            let table = ramp_table(ramps);
            if std::ptr::eq(c, values.height) {
                // Size: one value drives both, one logarithm per file.
                for (f, &v) in input.files.iter().zip(values.height) {
                    let t = t_of(v, denom_h);
                    heights.push(height_of(t, f.shape));
                    colours.push(lut_of(&table, t));
                }
            } else {
                let denom_c = p99(&metric_values(input, c)).ln_1p();
                for (f, (&v, &cv)) in input.files.iter().zip(values.height.iter().zip(c)) {
                    heights.push(height_of(t_of(v, denom_h), f.shape));
                    colours.push(lut_of(&table, t_of(cv, denom_c)));
                }
            }
        }
    }

    let buildings = std::array::from_fn(|s| {
        data.buildings[s]
            .iter()
            .map(|r| (heights[r.file as usize], colours[r.file as usize]))
            .collect()
    });
    Ok(LensSet {
        buildings,
        module_blocks: aggregate(
            plan,
            &plan.file_module_block,
            &plan.module_parent,
            &heights,
            &colours,
        ),
        district_blocks: aggregate(
            plan,
            &plan.file_district_block,
            &plan.district_parent,
            &heights,
            &colours,
        ),
        region_blocks: aggregate(
            plan,
            &plan.file_region_block,
            &plan.region_parent,
            &heights,
            &colours,
        ),
    })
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
    let h = metric_values(input, values.height);
    let (min, max) = h.iter().fold((f32::INFINITY, 0.0f32), |(lo, hi), &v| {
        (lo.min(v), hi.max(v))
    });
    let min = if h.is_empty() { 0.0 } else { min };
    // Both M1 lenses colour by a sequential value only as lines of code.
    let colour_unit = match lens {
        LensId::Size | LensId::Structure => "lines",
    };
    let colour = match values.colour {
        ColourSource::Category(_) => LegendScale::Categories {
            units: input.unit_count,
        },
        ColourSource::Sequential(c) => {
            let v = metric_values(input, c);
            let (lo, hi) = v.iter().fold((f32::INFINITY, 0.0f32), |(lo, hi), &x| {
                (lo.min(x), hi.max(x))
            });
            LegendScale::Sequential {
                unit: colour_unit,
                min: if v.is_empty() { 0.0 } else { lo },
                p99: p99(&v),
                max: hi,
                low: ramps.low,
                high: ramps.high,
            }
        }
    };
    let (height_unit, note) = match lens {
        LensId::Structure => (
            "files that depend on it",
            Some(
                "Height needs connections between files, which arrive later: every tower is one unit tall for now.",
            ),
        ),
        LensId::Size => ("lines", None),
    };
    Ok(Legend {
        name: lens.name(),
        colour,
        height_unit,
        min,
        max,
        p99: p99(&h),
        note,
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
        let night = ramp_table(ThemeRamps::NIGHT);
        assert_eq!(night[0], pack(ThemeRamps::NIGHT.low));
        assert_eq!(night[255], pack(ThemeRamps::NIGHT.high));
        assert!(night.windows(2).all(|w| lum(w[0]) <= lum(w[1])));
        let blue = ramp_table(ThemeRamps::BLUEPRINT);
        assert_eq!(blue[255], pack(ThemeRamps::BLUEPRINT.high));
        assert!(blue.windows(2).all(|w| lum(w[0]) >= lum(w[1])));
    }
}
