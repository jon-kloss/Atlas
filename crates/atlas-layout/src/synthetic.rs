//! A seeded, deterministic synthetic city on the SDD 4.3 grid.
//!
//! It exists to feed the renderer gate (stories #7 and #8) with a city shaped
//! like a real one: districts hold modules hold files, each file on a square
//! plot of whole cells, laid out by the first-survey rules.
//!
//! Everything that decides placement (counts, buckets, packing) uses integer
//! arithmetic, or floating point limited to `+ - * /` (which IEEE 754 fixes
//! exactly), so plots are identical on every system. Only heights use `ln` and
//! `powf`, which may differ in the last bit between platforms.
//!
//! Simplifications for the synthetic city, which the real survey will not
//! share: children are packed in generation order (there are no commit times
//! to sort by) and districts have no roles to order by.

use crate::grid::{BUCKET_COUNT, Bucket, Rect};
use crate::pack::{pack_city, pack_container};

/// Spread of a count that is log-normal in shape: `median * exp(sigma * z)`,
/// `z` roughly standard normal, rounded, clamped to `1..=max`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CountDist {
    pub median: u32,
    /// Standard deviation of the natural log of the count.
    pub sigma: f32,
    pub max: u32,
}

/// Parameters of the synthetic city. Put `describe()` in every report.
///
/// The defaults were measured on 2026-12-11 from `torvalds/linux` v7.3
/// (commit c03c1a14507d, 96,051 files read from a depth-1 checkout) by walking
/// the tree. Chromium 159.0.8154.58 was measured from a tree-only listing
/// (515,298 files) for directory fan-out only; it agrees closely. Measured:
///
/// | Quantity | linux | chromium |
/// | --- | --- | --- |
/// | files per directory that holds files: median | 6 | 4 |
/// | same, ln-sigma | 1.19 | 1.27 |
/// | same, max | 1,521 | 3,282 |
/// | directories-with-files per top-level folder: median | 47 | 29.5 |
/// | same, ln-sigma | 2.40 | 2.37 |
/// | same, max | 2,428 | 16,712 |
///
/// Bucket mix in linux (percent of text files, buckets 0 to 7): 17.4, 13.2,
/// 15.8, 16.4, 15.0, 11.2, 6.7, 4.3. Lines are non-blank lines; comments are
/// not removed (a cheap count), so the real mix sits slightly lower.
///
/// A module is a directory that holds files, a district is a top-level folder.
/// The defaults use the linux numbers.
#[derive(Clone, Debug)]
pub struct SyntheticParams {
    pub seed: u64,
    pub buildings: u32,
    /// Relative weight of each bucket 0 to 7. Only the ratios matter.
    pub bucket_weights: [f32; BUCKET_COUNT],
    pub files_per_module: CountDist,
    pub modules_per_district: CountDist,
    /// Pareto tail index of the "reach" value that drives height. Smaller is
    /// heavier: a few landmarks, many low buildings.
    pub reach_tail: f32,
}

impl Default for SyntheticParams {
    fn default() -> Self {
        SyntheticParams {
            seed: 0xA71A_5000_0000_0001,
            buildings: 1_000_000,
            bucket_weights: [17.4, 13.2, 15.8, 16.4, 15.0, 11.2, 6.7, 4.3],
            files_per_module: CountDist {
                median: 6,
                sigma: 1.19,
                max: 1_521,
            },
            modules_per_district: CountDist {
                median: 47,
                sigma: 2.4,
                max: 2_428,
            },
            reach_tail: 1.5,
        }
    }
}

impl SyntheticParams {
    /// Every parameter as a (name, value) pair, for benchmark reports.
    pub fn describe(&self) -> Vec<(String, String)> {
        let dist = |d: &CountDist| format!("median {}, sigma {}, max {}", d.median, d.sigma, d.max);
        vec![
            ("seed".into(), format!("{:#018x}", self.seed)),
            ("buildings".into(), self.buildings.to_string()),
            (
                "bucket_weights".into(),
                format!("{:?}", self.bucket_weights),
            ),
            ("files_per_module".into(), dist(&self.files_per_module)),
            (
                "modules_per_district".into(),
                dist(&self.modules_per_district),
            ),
            ("reach_tail".into(), self.reach_tail.to_string()),
        ]
    }
}

/// A district or a module. `rect` includes the one-cell border (SDD 4.3 step
/// 4); the contents live in `rect.inner()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Container {
    pub rect: Rect,
    /// Index of the parent district for a module; `u32::MAX` for a district.
    pub parent: u32,
    /// Index of the first child: a module for a district, a building for a module.
    pub first_child: u32,
    pub child_count: u32,
}

/// One file. `col` and `row` are the plot's top-left cell in absolute city
/// cells; the plot is `Bucket(bucket).side()` cells square.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Building {
    pub col: u32,
    pub row: u32,
    pub bucket: u8,
    pub module: u32,
    /// Height in cell units, 1 to 40 (SDD 4.1).
    pub height: f32,
}

#[derive(Clone, Debug)]
pub struct SyntheticCity {
    /// East-west and north-south size of the city in cells.
    pub extent: (u32, u32),
    pub districts: Vec<Container>,
    pub modules: Vec<Container>,
    pub buildings: Vec<Building>,
}

/// SplitMix64. Fixed algorithm, so the stream is the same everywhere.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n`. The modulo bias is below 2^-40 for the ranges used.
    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// Uniform in `[0, 1)` with 53 bits.
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / 9_007_199_254_740_992.0
    }

    /// Approximately standard normal: the sum of 12 uniforms minus 6. Only
    /// `+`, `-`, `*`, `/`, so it is exact on every IEEE 754 system.
    fn normal(&mut self) -> f64 {
        let mut s = 0.0;
        for _ in 0..12 {
            s += (self.next_u64() >> 32) as f64 / 4_294_967_296.0;
        }
        s - 6.0
    }
}

/// `exp(x)` from basic operations only, so it is the same on every system
/// (`f64::exp` is allowed to differ in the last bit).
fn det_exp(x: f64) -> f64 {
    const HALVINGS: u32 = 10;
    let y = x / f64::from(1u32 << HALVINGS);
    let mut term = 1.0;
    let mut sum = 1.0;
    for n in 1..=12u32 {
        term = term * y / f64::from(n);
        sum += term;
    }
    for _ in 0..HALVINGS {
        sum *= sum;
    }
    sum
}

impl CountDist {
    fn draw(&self, rng: &mut Rng) -> u32 {
        let max = self.max.max(1);
        let x = f64::from(self.median.max(1)) * det_exp(f64::from(self.sigma) * rng.normal());
        // Round half up without `round()`; clamp before converting.
        let x = x + 0.5;
        if x >= f64::from(max) {
            max
        } else {
            (x as u32).clamp(1, max)
        }
    }
}

/// Cumulative integer weights for drawing a bucket.
fn bucket_cdf(weights: &[f32; BUCKET_COUNT]) -> [u64; BUCKET_COUNT] {
    let mut cdf = [0u64; BUCKET_COUNT];
    let mut total = 0u64;
    for (i, &w) in weights.iter().enumerate() {
        // Basic multiply and truncating cast: deterministic. Negative and NaN
        // weights become 0; huge and infinite ones are capped so the sum
        // cannot overflow.
        let w = if w > 0.0 { w.min(1.0e6) } else { 0.0 };
        total += (w * 1000.0) as u64;
        cdf[i] = total;
    }
    if total == 0 {
        // No usable weights: every file is bucket 0.
        cdf = [1; BUCKET_COUNT];
    }
    cdf
}

fn draw_bucket(rng: &mut Rng, cdf: &[u64; BUCKET_COUNT]) -> u8 {
    let total = cdf[BUCKET_COUNT - 1];
    let r = rng.below(total);
    cdf.iter().position(|&c| r < c).unwrap_or(BUCKET_COUNT - 1) as u8
}

/// Generate the city. Same parameters always give the same plots.
pub fn generate(params: &SyntheticParams) -> SyntheticCity {
    let mut rng = Rng(params.seed);
    let cdf = bucket_cdf(&params.bucket_weights);

    let mut districts: Vec<Container> = Vec::new();
    let mut modules: Vec<Container> = Vec::new();
    let mut buildings: Vec<Building> = Vec::with_capacity(params.buildings as usize);
    // Positions are relative to the parent's contents until the end.
    let mut remaining = params.buildings;

    while remaining > 0 {
        let first_module = modules.len() as u32;
        let district = districts.len() as u32;
        let module_target = params.modules_per_district.draw(&mut rng);
        let mut module_sizes: Vec<(u32, u32)> = Vec::new();

        for _ in 0..module_target {
            if remaining == 0 {
                break;
            }
            let count = params.files_per_module.draw(&mut rng).min(remaining);
            remaining -= count;
            let module = modules.len() as u32;
            let first_building = buildings.len() as u32;

            let mut sizes = Vec::with_capacity(count as usize);
            for _ in 0..count {
                let bucket = draw_bucket(&mut rng, &cdf);
                let side = Bucket(bucket).side();
                sizes.push((side, side));
                buildings.push(Building {
                    col: 0,
                    row: 0,
                    bucket,
                    module,
                    height: 1.0,
                });
            }
            let packed = pack_container(&sizes);
            for (b, &(c, r)) in buildings[first_building as usize..]
                .iter_mut()
                .zip(&packed.positions)
            {
                b.col = c;
                b.row = r;
            }
            // Step 4: the module is one cell larger on every side.
            let rect = Rect {
                col: 0,
                row: 0,
                w: packed.width + 2,
                h: packed.height + 2,
            };
            module_sizes.push((rect.w, rect.h));
            modules.push(Container {
                rect,
                parent: district,
                first_child: first_building,
                child_count: count,
            });
        }

        let packed = pack_container(&module_sizes);
        for (m, &(c, r)) in modules[first_module as usize..]
            .iter_mut()
            .zip(&packed.positions)
        {
            m.rect.col = c;
            m.rect.row = r;
        }
        districts.push(Container {
            rect: Rect {
                col: 0,
                row: 0,
                w: packed.width + 2,
                h: packed.height + 2,
            },
            parent: u32::MAX,
            first_child: first_module,
            child_count: module_sizes.len() as u32,
        });
    }

    // The city: districts packed with the quarter-turned rule.
    let sizes: Vec<(u32, u32)> = districts.iter().map(|d| (d.rect.w, d.rect.h)).collect();
    let city = pack_city(&sizes);
    for (d, &(c, r)) in districts.iter_mut().zip(&city.positions) {
        d.rect.col = c;
        d.rect.row = r;
    }

    // Make every position absolute, top down.
    for d in &districts {
        let origin = d.rect.inner();
        let first = d.first_child as usize;
        for m in &mut modules[first..first + d.child_count as usize] {
            m.rect.col += origin.col;
            m.rect.row += origin.row;
        }
    }
    for m in &modules {
        let origin = m.rect.inner();
        let first = m.first_child as usize;
        for b in &mut buildings[first..first + m.child_count as usize] {
            b.col += origin.col;
            b.row += origin.row;
        }
    }

    assign_heights(&mut buildings, params);

    SyntheticCity {
        extent: (city.width, city.height),
        districts,
        modules,
        buildings,
    }
}

/// Draw a heavy-tailed reach per building, then apply SDD 4.1:
/// `1 + 39 * ln(1 + v) / ln(1 + p99)`, capped at 40.
fn assign_heights(buildings: &mut [Building], params: &SyntheticParams) {
    if buildings.is_empty() {
        return;
    }
    // A separate stream, so changing the height model never moves a plot.
    let mut rng = Rng(params.seed ^ 0x005E_ED0F_4E16_47A1);
    let tail = f64::from(params.reach_tail.max(0.1));
    let reach: Vec<f64> = buildings
        .iter()
        .map(|_| {
            // Pareto shifted to start at 0: mostly small values, a long tail.
            let u = 1.0 - rng.unit();
            u.powf(-1.0 / tail) - 1.0
        })
        .collect();
    let mut sorted = reach.clone();
    sorted.sort_by(f64::total_cmp);
    // Nearest rank. In a city under 100 buildings this is the tallest one, so
    // a tiny city is scaled to its own landmark; that is intended.
    let p99 = sorted[((sorted.len() - 1) * 99) / 100];
    let denom = (1.0 + p99).ln();
    for (b, &v) in buildings.iter_mut().zip(&reach) {
        let h = if denom > 0.0 {
            1.0 + 39.0 * (1.0 + v).ln() / denom
        } else {
            1.0
        };
        b.height = h.clamp(1.0, 40.0) as f32;
    }
}
