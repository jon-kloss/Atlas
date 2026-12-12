//! Glue between `atlas-scene` and the renderer, shared by the viewer and the
//! GPU cap test: upload the scene's arrays once, turn each frame's selection
//! into renderer batches, and describe a `MapCamera` as a scene `View`.

#![allow(dead_code)]

use std::time::{Duration, Instant};

use atlas_layout::{SyntheticParams, TileTree, generate};
use atlas_render::{
    BlockInstance, BlockRole, BufferId, BuildingBatch, BuildingInstance, FrameCap, MapCamera,
    Renderer, pack_rgba,
};
use atlas_scene::{
    BatchKind, BlockRecord, BuildingRecord, SHAPE_COUNT, SceneData, SceneInput, Selection, Shape,
    View, synthetic_input, synthetic_unit_count,
};
use glam::{DVec2, DVec3};

/// Leaf tile side used by the viewer and the tests, in cells.
pub const LEAF_CELLS: u32 = 64;

/// A generated city with the synthetic kind mix, its scene data and how
/// long each step took (`data` includes drawing the kinds).
pub struct BuiltScene {
    pub scene: SceneData,
    pub extent: (u32, u32),
    pub generate: Duration,
    pub tree: Duration,
    pub data: Duration,
}

pub fn build_scene(buildings: u32, seed: u64) -> BuiltScene {
    let t = Instant::now();
    let city = generate(&SyntheticParams {
        buildings,
        seed,
        ..SyntheticParams::default()
    });
    let generate = t.elapsed();
    let t = Instant::now();
    let tree = TileTree::build(&city, LEAF_CELLS);
    let tree_time = t.elapsed();
    let t = Instant::now();
    let scene = scene_of(&city, seed, tree);
    BuiltScene {
        scene,
        extent: city.extent,
        generate,
        tree: tree_time,
        data: t.elapsed(),
    }
}

/// Scene data of a synthetic city with the synthetic kind mix drawn from
/// `seed`.
pub fn scene_of(city: &atlas_layout::City, seed: u64, tree: TileTree) -> SceneData {
    let files = synthetic_input(city, seed);
    SceneData::build(
        &SceneInput::new(city, &files, synthetic_unit_count(city)),
        tree,
    )
}

/// Bytes of every instance array of a scene on the GPU: 40 per building
/// record, 36 per block or plate. Leaves out the one placeholder record the
/// renderer uploads for each empty array.
pub fn instance_bytes(scene: &SceneData) -> u64 {
    let blocks = scene.module_blocks.len()
        + scene.district_blocks.len()
        + scene.district_plates.len()
        + scene.module_plates.len();
    (scene.building_count() * size_of::<BuildingInstance>() + blocks * size_of::<BlockInstance>())
        as u64
}

/// The scene's arrays on the GPU: one building buffer per shape.
pub struct SceneGpu {
    buildings: [BufferId; SHAPE_COUNT],
    module_blocks: BufferId,
    district_blocks: BufferId,
    district_plates: BufferId,
    module_plates: BufferId,
}

/// Lens set b: a height ramp from deep blue (low) to orange (tall), so the
/// lens blend has something to show. Heights have a heavy tail (most
/// buildings are a few cells tall), so the ramp is logarithmic: a linear one
/// leaves nearly every building the same deep blue.
pub fn heat(height: f32) -> u32 {
    let t = ((1.0 + height.max(0.0)).ln() / 401f32.ln()).clamp(0.0, 1.0);
    let mix = |a: f32, b: f32| (a + (b - a) * t) as u8;
    pack_rgba(mix(30.0, 255.0), mix(60.0, 140.0), mix(160.0, 20.0), 255)
}

/// The renderer's flags word of a scene record: its shape (also given by the
/// array it is in) and its badge bits.
pub fn building_flags(b: &BuildingRecord) -> u32 {
    let shape = Shape::from_u8(b.shape).unwrap_or(Shape::Tower);
    BuildingInstance::flags_for(shape, (b.flags & 0xFF) as u8)
}

fn blocks(records: &[BlockRecord], plates: bool) -> Vec<BlockInstance> {
    records
        .iter()
        .map(|b| BlockInstance {
            local_xy: b.local_xy,
            size: b.size,
            height_a: b.height,
            height_b: b.height,
            color_a: b.color,
            color_b: if plates { b.color } else { heat(b.height) },
            // Pick ids for blocks and plates come with picking (#109).
            id: 0,
        })
        .collect()
}

impl SceneGpu {
    /// Uploads every array once. Lens set b colours by height. The pick id
    /// is the file index plus one (0 is "nothing"); floor strips come with #107.
    pub fn upload(renderer: &mut Renderer, scene: &SceneData) -> SceneGpu {
        let buildings = scene.buildings.each_ref().map(|records| {
            let instances: Vec<BuildingInstance> = records
                .iter()
                .map(|b| BuildingInstance {
                    local_xy: b.local_xy,
                    footprint: b.footprint,
                    height_a: b.height,
                    height_b: b.height,
                    color_a: b.color,
                    color_b: heat(b.height),
                    flags: building_flags(b),
                    strip: 0,
                    id: b.file + 1,
                })
                .collect();
            renderer.upload_instances(&instances)
        });
        SceneGpu {
            buildings,
            module_blocks: renderer
                .upload_blocks(&blocks(&scene.module_blocks, false), BlockRole::Merged),
            district_blocks: renderer
                .upload_blocks(&blocks(&scene.district_blocks, false), BlockRole::Merged),
            district_plates: renderer
                .upload_blocks(&blocks(&scene.district_plates, true), BlockRole::Plate),
            module_plates: renderer
                .upload_blocks(&blocks(&scene.module_plates, true), BlockRole::Plate),
        }
    }

    /// Renderer batches for a selection: plates first, then blocks and
    /// buildings.
    pub fn batches(&self, sel: &Selection, out: &mut Vec<BuildingBatch>) {
        out.clear();
        for b in sel.plates.iter().chain(&sel.batches) {
            let buffer = match b.kind {
                BatchKind::Buildings(shape) => self.buildings[shape.index()],
                BatchKind::ModuleBlocks => self.module_blocks,
                BatchKind::DistrictBlocks => self.district_blocks,
                BatchKind::DistrictPlates => self.district_plates,
                BatchKind::ModulePlates => self.module_plates,
            };
            out.push(BuildingBatch {
                buffer,
                origin: DVec3::from_array(b.origin),
                instances: b.range.start..b.range.end,
                shape: match b.kind {
                    BatchKind::Buildings(shape) => shape,
                    _ => Shape::Tower,
                },
            });
        }
    }
}

/// What the camera sees, for selection.
pub fn view_of(camera: &MapCamera) -> View {
    View::from_view_proj(
        camera.view_proj_f64().to_cols_array_2d(),
        camera.eye().to_array(),
        camera.viewport.y,
        camera.fov_y,
    )
}

/// Nearest the viewer lets the eye get to its target, in cells: street level,
/// with buildings in view rather than the inside of a block or plate.
pub const MIN_VIEW_DISTANCE: f64 = 12.0;
/// Farthest the eye may get, as a multiple of the distance that fits the
/// whole city, so the city never shrinks to a speck.
pub const MAX_FIT_MULTIPLE: f64 = 2.0;

/// Zoom limits for one city: street level to a little beyond a full fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomLimits {
    pub min: f64,
    pub max: f64,
}

impl ZoomLimits {
    /// Limits for the ground rectangle `min..max`, seen through `camera`'s
    /// field of view and viewport.
    pub fn for_city(camera: &MapCamera, min: DVec2, max: DVec2) -> ZoomLimits {
        let mut fitted = *camera;
        fitted.fit(min, max);
        ZoomLimits {
            // A tiny city fits closer than street level: never force the eye
            // out beyond the fit.
            min: MIN_VIEW_DISTANCE.min(fitted.distance),
            max: fitted.distance * MAX_FIT_MULTIPLE,
        }
    }

    pub fn apply(&self, camera: &mut MapCamera) {
        camera.distance = camera.distance.clamp(self.min, self.max);
    }

    /// `MapCamera::zoom_about` with the scale limited first, so the point
    /// under the cursor stays fixed and the map never drifts at a limit.
    pub fn zoom_about(&self, camera: &mut MapCamera, screen: DVec2, scale: f64) {
        if !scale.is_finite() || camera.distance <= 0.0 {
            return;
        }
        let target = (camera.distance * scale).clamp(self.min, self.max);
        camera.zoom_about(screen, target / camera.distance);
    }
}

/// Command line of the viewer.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerArgs {
    pub buildings: u32,
    pub seed: u64,
    pub no_vsync: bool,
    /// Frame-rate cap (SDD 17.5), `--frame-cap 30|60|display`.
    pub frame_cap: FrameCap,
    /// Lens switches cut in one frame (SDD 17.4), `--reduced-motion`.
    pub reduced_motion: bool,
}

/// The most buildings any bench or viewer flag accepts. A larger city would
/// exhaust memory before the first frame (#46).
pub const MAX_BUILDINGS: u32 = 100_000_000;

pub const USAGE: &str = "usage: viewer [--buildings N] [--seed S] [--no-vsync] \
     [--frame-cap 30|60|display] [--reduced-motion]\n  \
     N: whole number, 1 to 100000000 (default 1000000)\n  \
     S: whole number, decimal or 0x hex (default: the generator's seed)\n  \
     --frame-cap: frames per second at most (default display: the display's rate)";

fn number(flag: &str, value: Option<&String>) -> Result<u64, String> {
    let v = value
        .ok_or_else(|| format!("{flag} needs a number"))?
        .replace('_', "");
    match v.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => v.parse(),
    }
    .map_err(|_| format!("{flag} needs a whole number, got {v:?}"))
}

/// Parses the arguments after the program name. Unknown or malformed
/// arguments are errors, never panics.
pub fn parse_args(args: &[String]) -> Result<ViewerArgs, String> {
    let mut out = ViewerArgs {
        buildings: 1_000_000,
        seed: SyntheticParams::default().seed,
        no_vsync: false,
        frame_cap: FrameCap::Display,
        reduced_motion: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--buildings" => {
                let n = number(a, it.next())?;
                out.buildings = u32::try_from(n)
                    .ok()
                    .filter(|&n| (1..=MAX_BUILDINGS).contains(&n))
                    .ok_or_else(|| format!("--buildings must be 1 to {MAX_BUILDINGS}, got {n}"))?;
            }
            "--seed" => out.seed = number(a, it.next())?,
            "--no-vsync" => out.no_vsync = true,
            "--frame-cap" => {
                let v = it.next().ok_or("--frame-cap needs 30, 60 or display")?;
                out.frame_cap = FrameCap::parse(v)
                    .ok_or_else(|| format!("--frame-cap must be 30, 60 or display, got {v:?}"))?;
            }
            "--reduced-motion" => out.reduced_motion = true,
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(out)
}

// Compiled into `atlas-bench` too (see `suites::frame`), which runs these.
#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<ViewerArgs, String> {
        parse_args(&args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn building_count_has_a_documented_cap() {
        assert_eq!(parse(&["--buildings", "1"]).unwrap().buildings, 1);
        let top = MAX_BUILDINGS.to_string();
        assert_eq!(
            parse(&["--buildings", &top]).unwrap().buildings,
            MAX_BUILDINGS
        );
        for bad in ["0", "100000001", "4294967295", "4294967296"] {
            let e = parse(&["--buildings", bad]).unwrap_err();
            assert!(e.contains("1 to 100000000"), "{bad}: {e}");
        }
        assert!(USAGE.contains("100000000"));
    }
}
