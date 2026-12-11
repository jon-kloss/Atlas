//! Glue between `atlas-scene` and the renderer, shared by the viewer and the
//! GPU cap test: upload the scene's arrays once, turn each frame's selection
//! into renderer batches, and describe a `MapCamera` as a scene `View`.

#![allow(dead_code)]

use std::time::{Duration, Instant};

use atlas_layout::{SyntheticParams, TileTree, generate};
use atlas_render::{
    BlockInstance, BlockRole, BufferId, BuildingBatch, BuildingInstance, MapCamera, Renderer,
    pack_rgba,
};
use atlas_scene::{BatchKind, BlockRecord, SceneData, Selection, View};
use glam::DVec3;

/// Leaf tile side used by the viewer and the tests, in cells.
pub const LEAF_CELLS: u32 = 64;

/// A generated city with its scene data and how long each step took.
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
    let tree = TileTree::build(
        city.extent,
        &city.buildings,
        &city.modules,
        &city.districts,
        LEAF_CELLS,
    );
    let tree_time = t.elapsed();
    let t = Instant::now();
    let scene = SceneData::build(&city, tree);
    BuiltScene {
        scene,
        extent: city.extent,
        generate,
        tree: tree_time,
        data: t.elapsed(),
    }
}

/// The scene's arrays on the GPU.
pub struct SceneGpu {
    buildings: BufferId,
    module_blocks: BufferId,
    district_blocks: BufferId,
    district_plates: BufferId,
    module_plates: BufferId,
}

/// Lens set b: a height ramp from deep blue (low) to orange (tall), so the
/// lens blend has something to show.
fn heat(height: f32) -> u32 {
    let t = (height / 40.0).clamp(0.0, 1.0);
    let mix = |a: f32, b: f32| (a + (b - a) * t) as u8;
    pack_rgba(mix(30.0, 255.0), mix(60.0, 140.0), mix(160.0, 20.0), 255)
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
        })
        .collect()
}

impl SceneGpu {
    /// Uploads every array once. Lens set b colours by height.
    pub fn upload(renderer: &mut Renderer, scene: &SceneData) -> SceneGpu {
        let buildings: Vec<BuildingInstance> = scene
            .buildings
            .iter()
            .map(|b| BuildingInstance {
                local_xy: b.local_xy,
                footprint: b.footprint,
                height_a: b.height,
                height_b: b.height,
                color_a: b.color,
                color_b: heat(b.height),
                flags: 0,
            })
            .collect();
        SceneGpu {
            buildings: renderer.upload_instances(&buildings),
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
                BatchKind::Buildings => self.buildings,
                BatchKind::ModuleBlocks => self.module_blocks,
                BatchKind::DistrictBlocks => self.district_blocks,
                BatchKind::DistrictPlates => self.district_plates,
                BatchKind::ModulePlates => self.module_plates,
            };
            out.push(BuildingBatch {
                buffer,
                origin: DVec3::from_array(b.origin),
                instances: b.range.start..b.range.end,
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
