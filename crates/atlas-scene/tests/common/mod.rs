//! Shared test helpers: the 1,000,000-building city, a map camera with the
//! renderer's conventions, and a seeded random stream.
#![allow(dead_code)]

pub mod m0;

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use atlas_layout::{City, Container, Rect, SyntheticParams, generate};
use atlas_scene::{
    BuildingRecord, SceneData, SceneInput, Shape, TOP_CHUNK, View, ViewProjection, synthetic_input,
    synthetic_unit_count,
};
use glam::dcamera::rh::{proj::directx as proj64, view as view64};
use glam::{DVec2, DVec3};

pub const LEAF_CELLS: u32 = 64;

pub struct Built {
    pub scene: SceneData,
    pub extent: (u32, u32),
    pub tree_time: Duration,
    pub scene_time: Duration,
}

pub fn build(buildings: u32, seed: u64) -> Built {
    let city = generate(&SyntheticParams {
        buildings,
        seed,
        ..SyntheticParams::default()
    });
    // The tile tree is part of the scene build since #102.
    let tree_time = Duration::ZERO;
    let files = synthetic_input(&city, seed);
    let t = Instant::now();
    let scene = SceneData::build(
        &SceneInput::new(&city, &files, synthetic_unit_count(&city)),
        LEAF_CELLS,
    );
    Built {
        scene,
        extent: city.extent,
        tree_time,
        scene_time: t.elapsed(),
    }
}

/// The default 1,000,000-building city, built once per test binary.
pub fn million() -> &'static Built {
    static CITY: OnceLock<Built> = OnceLock::new();
    CITY.get_or_init(|| build(1_000_000, SyntheticParams::default().seed))
}

/// Same conventions as `atlas_render::MapCamera`: target on the ground,
/// heading clockwise from north, tilt from straight down, reversed infinite
/// depth, wgpu clip space.
#[derive(Clone, Copy, Debug)]
pub struct Cam {
    pub target: DVec2,
    pub distance: f64,
    pub heading: f64,
    pub tilt: f64,
    pub fov_y: f64,
    pub viewport: DVec2,
}

impl Cam {
    pub fn new(target: DVec2, distance: f64, heading: f64, tilt: f64) -> Cam {
        Cam {
            target,
            distance,
            heading,
            tilt,
            fov_y: 45f64.to_radians(),
            viewport: DVec2::new(2560.0, 1440.0),
        }
    }

    pub fn view(&self) -> View {
        let h = DVec3::new(self.heading.sin(), self.heading.cos(), 0.0);
        let (st, ct) = self.tilt.sin_cos();
        let forward = h * st - DVec3::Z * ct;
        let up = h * ct + DVec3::Z * st;
        let eye = self.target.extend(0.0) - forward * self.distance;
        let near = (self.distance * 0.01).max(0.05);
        let m = proj64::perspective_infinite_reverse(
            self.fov_y,
            self.viewport.x / self.viewport.y,
            near,
        ) * view64::look_to_mat4(eye, forward, up);
        View::from_view_proj(
            m.to_cols_array_2d(),
            eye.to_array(),
            self.viewport.y,
            self.fov_y,
            ViewProjection::Perspective,
        )
    }

    /// The same camera as the 2D map draws it (`Projection::TopDown` in
    /// atlas-render): straight down, orthographic, the perspective scale at
    /// the target, the eye 256 cells up, heights -256 to 256 in view.
    pub fn view_2d(&self) -> View {
        let h = DVec3::new(self.heading.sin(), self.heading.cos(), 0.0);
        let eye = self.target.extend(256.0);
        let hh = self.distance * (self.fov_y * 0.5).tan();
        let hw = hh * self.viewport.x / self.viewport.y;
        let m = proj64::orthographic(-hw, hw, -hh, hh, 512.0, 0.0)
            * view64::look_to_mat4(eye, -DVec3::Z, h);
        View::from_view_proj(
            m.to_cols_array_2d(),
            eye.to_array(),
            self.viewport.y,
            self.fov_y,
            ViewProjection::Orthographic,
        )
    }
}

/// City centre in world cells (x east, y north = minus row).
pub fn centre(extent: (u32, u32)) -> DVec2 {
    DVec2::new(f64::from(extent.0) * 0.5, -f64::from(extent.1) * 0.5)
}

/// SplitMix64.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / 9_007_199_254_740_992.0
    }

    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    /// Log-uniform in `lo..hi`.
    pub fn log_range(&mut self, lo: f64, hi: f64) -> f64 {
        (lo.ln() + (hi.ln() - lo.ln()) * self.unit()).exp()
    }
}

/// Random and adversarial poses over a city of `extent` cells.
pub fn poses(extent: (u32, u32), count: usize, seed: u64) -> Vec<(&'static str, Cam)> {
    let mut rng = Rng(seed);
    let (w, h) = (f64::from(extent.0), f64::from(extent.1));
    let size = w.max(h);
    let max_tilt = 70f64.to_radians();
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let heading = rng.range(0.0, std::f64::consts::TAU);
        let inside = DVec2::new(rng.range(0.0, w), -rng.range(0.0, h));
        let pose = match i % 7 {
            0 => {
                let mut c = Cam::new(centre(extent), size * rng.range(0.6, 1.6), heading, 0.0);
                c.tilt = rng.range(0.0, max_tilt);
                ("whole city", c)
            }
            1 => (
                "street level",
                Cam::new(
                    inside,
                    rng.log_range(1.0, 60.0),
                    heading,
                    rng.range(0.0, max_tilt),
                ),
            ),
            2 => (
                "grazing",
                Cam::new(
                    inside,
                    rng.log_range(1.0, size),
                    heading,
                    rng.range(max_tilt - 0.15, max_tilt),
                ),
            ),
            3 => {
                let corner = DVec2::new(
                    if rng.unit() < 0.5 { 0.0 } else { w },
                    if rng.unit() < 0.5 { 0.0 } else { -h },
                );
                (
                    "city corner",
                    Cam::new(
                        corner,
                        rng.log_range(1.0, size),
                        heading,
                        rng.range(0.0, max_tilt),
                    ),
                )
            }
            4 => {
                let angle = rng.range(0.0, std::f64::consts::TAU);
                let r = size * rng.range(1.5, 20.0);
                let t = centre(extent) + DVec2::new(angle.cos(), angle.sin()) * r;
                (
                    "far outside",
                    Cam::new(
                        t,
                        rng.log_range(1.0, size * 4.0),
                        heading,
                        rng.range(0.0, max_tilt),
                    ),
                )
            }
            5 => (
                "extreme zoom",
                Cam::new(
                    inside,
                    if rng.unit() < 0.5 { 1.0 } else { 1.0e7 },
                    heading,
                    rng.range(0.0, max_tilt),
                ),
            ),
            _ => (
                "anywhere",
                Cam::new(
                    inside,
                    rng.log_range(1.0, size * 2.0),
                    heading,
                    rng.range(0.0, max_tilt),
                ),
            ),
        };
        out.push(pose);
    }
    out
}

/// Files of a tile in tile order: its own range of its chunk, or, above the
/// anchor depth, those of every anchor tile under it in tile order.
pub fn tile_files(s: &SceneData, node: u32) -> Vec<u32> {
    let n = &s.nodes[node as usize];
    if n.chunk != TOP_CHUNK {
        let c = &s.chunks[n.chunk as usize];
        return c.ids[s.tiles[node as usize].buildings.range()]
            .iter()
            .map(|&id| s.file_of(id).expect("a file's id"))
            .collect();
    }
    let mut out = Vec::new();
    for c in s.tiles[node as usize].children().range() {
        out.extend(tile_files(s, c as u32));
    }
    out
}

/// Every building record of every chunk, with its chunk index and shape.
pub fn records(s: &SceneData) -> impl Iterator<Item = (usize, Shape, &BuildingRecord)> {
    s.chunks.iter().enumerate().flat_map(|(c, ch)| {
        Shape::ALL
            .into_iter()
            .flat_map(move |sh| ch.buildings[sh.index()].iter().map(move |r| (c, sh, r)))
    })
}

/// A synthetic city of 40 units (districts), grouped into 5 regions of 8 as
/// the survey groups more than 24 units by top-level folder.
pub fn regions_city() -> City {
    let mut p = SyntheticParams {
        buildings: 4_570,
        seed: 40,
        ..SyntheticParams::default()
    };
    p.modules_per_district.median = 8;
    p.modules_per_district.sigma = 0.5;
    p.modules_per_district.max = 40;
    let mut city = generate(&p);
    assert_eq!(city.districts.len(), 40);
    let per = 8;
    for r in 0..city.districts.len().div_ceil(per) {
        let ds = r * per..((r + 1) * per).min(city.districts.len());
        let (mut c0, mut r0, mut c1, mut r1) = (u32::MAX, u32::MAX, 0, 0);
        for d in ds.clone() {
            let rect = city.districts[d].rect;
            city.districts[d].parent = r as u32;
            c0 = c0.min(rect.col);
            r0 = r0.min(rect.row);
            c1 = c1.max(rect.col + rect.w);
            r1 = r1.max(rect.row + rect.h);
        }
        city.regions.push(Container {
            rect: Rect {
                col: c0,
                row: r0,
                w: c1 - c0,
                h: r1 - r0,
            },
            parent: u32::MAX,
            first_child: ds.start as u32,
            child_count: ds.len() as u32,
        });
    }
    city
}
