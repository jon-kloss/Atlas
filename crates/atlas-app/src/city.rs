//! The large synthetic city for `--buildings N` and `--bench input`: the
//! seeded city from `atlas-layout`, its tile tree and level-of-detail
//! selection from `atlas-scene`, chosen again every frame on the main thread.
//! Input latency is measured while this runs (#12), because a busy main
//! thread is the honest case.

use atlas_layout::{SyntheticParams, TileTree, generate};
use atlas_render::{
    BlockInstance, BlockRole, BufferId, BuildingBatch, BuildingInstance, MapCamera, Renderer,
};
use atlas_scene::{
    BatchKind, BlockRecord, Caps, LodParams, SHAPE_COUNT, SceneData, SceneInput, Selection, Shape,
    View, select, synthetic_input, synthetic_unit_count,
};
use glam::{DVec2, DVec3};

/// Leaf tile side in cells, as in the renderer's viewer and the frame bench.
pub const LEAF_CELLS: u32 = 64;

/// The city's arrays, built once at start-up.
pub struct CityData {
    pub scene: SceneData,
    pub min: DVec2,
    pub max: DVec2,
}

/// Generates the city, its synthetic kind mix and its scene data.
/// Deterministic for a seed.
#[must_use]
pub fn build_city(buildings: u32, seed: u64) -> CityData {
    let city = generate(&SyntheticParams {
        buildings,
        seed,
        ..SyntheticParams::default()
    });
    let tree = TileTree::build(&city, LEAF_CELLS);
    let extent = city.extent;
    let files = synthetic_input(&city, seed);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    CityData {
        scene: SceneData::build(&input, tree),
        min: DVec2::ZERO,
        max: DVec2::new(f64::from(extent.0), f64::from(extent.1)),
    }
}

/// The city on the GPU plus last frame's selection.
pub struct CityGpu {
    data: CityData,
    /// One building buffer per shape.
    buildings: [BufferId; SHAPE_COUNT],
    module_blocks: BufferId,
    district_blocks: BufferId,
    district_plates: BufferId,
    module_plates: BufferId,
    previous: Option<Selection>,
}

fn blocks(records: &[BlockRecord]) -> Vec<BlockInstance> {
    records
        .iter()
        .map(|b| BlockInstance {
            local_xy: b.local_xy,
            size: b.size,
            height_a: b.height,
            height_b: b.height,
            color_a: b.color,
            color_b: b.color,
            id: 0,
        })
        .collect()
}

impl CityGpu {
    pub fn upload(renderer: &mut Renderer, data: CityData) -> Self {
        let buildings = data.scene.buildings.each_ref().map(|records| {
            let instances: Vec<BuildingInstance> = records
                .iter()
                .map(|b| BuildingInstance {
                    local_xy: b.local_xy,
                    footprint: b.footprint,
                    height_a: b.height,
                    height_b: b.height,
                    color_a: b.color,
                    color_b: b.color,
                    flags: BuildingInstance::flags_for(
                        Shape::from_u8(b.shape).unwrap_or(Shape::Tower),
                        (b.flags & 0xFF) as u8,
                    ),
                    strip: 0,
                    id: b.file + 1,
                })
                .collect();
            renderer.upload_instances(&instances)
        });
        let s = &data.scene;
        Self {
            buildings,
            module_blocks: renderer.upload_blocks(&blocks(&s.module_blocks), BlockRole::Merged),
            district_blocks: renderer.upload_blocks(&blocks(&s.district_blocks), BlockRole::Merged),
            district_plates: renderer.upload_blocks(&blocks(&s.district_plates), BlockRole::Plate),
            module_plates: renderer.upload_blocks(&blocks(&s.module_plates), BlockRole::Plate),
            previous: None,
            data,
        }
    }

    #[must_use]
    pub fn bounds(&self) -> (DVec2, DVec2) {
        (self.data.min, self.data.max)
    }

    /// Selects what `camera` sees and writes the renderer batches.
    pub fn batches(&mut self, camera: &MapCamera, out: &mut Vec<BuildingBatch>) {
        let view = View::from_view_proj(
            camera.view_proj_f64().to_cols_array_2d(),
            camera.eye().to_array(),
            camera.viewport.y,
            camera.fov_y,
        );
        let sel = select(
            &self.data.scene,
            &view,
            Caps::default(),
            &LodParams::default(),
            self.previous.as_ref(),
        );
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
        self.previous = Some(sel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_city_has_bounds_and_buildings() {
        let c = build_city(2_000, 1);
        assert_eq!(c.scene.building_count(), 2_000);
        assert!(c.max.x > 0.0 && c.max.y > 0.0);
    }
}
