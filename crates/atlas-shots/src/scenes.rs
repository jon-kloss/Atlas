//! The named scenes and how they are drawn.
//!
//! A scene is a seeded synthetic city, a theme, an optional lens, a camera
//! and whether labels are on. To add one, add an entry to [`SCENES`] and
//! regenerate the references (see the crate README).

use std::sync::Arc;

use atlas_layout::{Bucket, Container, Rect};
use atlas_render::synthetic::{LEAF_CELLS, SyntheticScene, synthetic_floors, synthetic_source};
use atlas_render::{
    MapCamera, MapFrameStats, MapRenderer, ModeSwitch, PhysicalSize, RenderError, RenderQuality,
    RenderTarget, Renderer, RendererOptions, TextAlign, TextAnchor, TextItem, ThemeId,
};
use atlas_scene::{
    LensColour, LensId, LensInput, SceneMsg, SceneSource, SceneStage, SceneWorker, Shape,
    WorkerConfig, ZoomLevel, synthetic_input, synthetic_unit_count,
};
use glam::{DVec2, DVec3};

use crate::image::Image;

/// Width and height of every scene, physical pixels.
pub const SIZE: (u32, u32) = (640, 360);

/// Seed of every synthetic city in the suite.
pub const SEED: u64 = 0x5EED;

/// The city a scene draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum City {
    /// The synthetic demo city, 100,000 buildings.
    Demo,
    /// A small city, 300 buildings.
    Small,
    /// 1,000,000 buildings, its 318 districts grouped into regions by
    /// where they lie, as the survey groups more than 24 units: from far
    /// away the map draws region blocks. The synthetic generator makes no
    /// regions, so they are added here.
    Million,
}

impl City {
    #[must_use]
    pub const fn buildings(self) -> u32 {
        match self {
            City::Demo => 100_000,
            City::Small => 300,
            City::Million => 1_000_000,
        }
    }

    /// The scene source for this city.
    #[must_use]
    pub fn source(self) -> SceneSource {
        let (mut source, _) = synthetic_source(self.buildings(), SEED);
        if self != City::Million {
            return source;
        }
        // Districts reordered so that each region's districts are
        // contiguous, as `Container::first_child` needs: by the cell of a
        // 6 by 6 grid over the city that holds each district's centre. Each
        // occupied cell is one region.
        let old = &source.city;
        const GRID: u64 = 6;
        let (w, h) = (u64::from(old.extent.0), u64::from(old.extent.1));
        let cell = |d: &Container| {
            let r = d.rect;
            let gx = (u64::from(r.col) * 2 + u64::from(r.w)) * GRID / (2 * w).max(1);
            let gy = (u64::from(r.row) * 2 + u64::from(r.h)) * GRID / (2 * h).max(1);
            (gy.min(GRID - 1), gx.min(GRID - 1))
        };
        let mut order: Vec<usize> = (0..old.districts.len()).collect();
        order.sort_by_key(|&d| (cell(&old.districts[d]), d));
        let mut new_index = vec![0u32; order.len()];
        for (new, &d) in order.iter().enumerate() {
            new_index[d] = new as u32;
        }
        let mut city = (**old).clone();
        city.districts = order.iter().map(|&d| old.districts[d]).collect();
        for m in &mut city.modules {
            m.parent = new_index[m.parent as usize];
        }
        let mut start = 0;
        while start < city.districts.len() {
            let key = cell(&city.districts[start]);
            let end = (start..city.districts.len())
                .find(|&d| cell(&city.districts[d]) != key)
                .unwrap_or(city.districts.len());
            let region = city.regions.len() as u32;
            let (mut c0, mut r0, mut c1, mut r1) = (u32::MAX, u32::MAX, 0, 0);
            for d in &mut city.districts[start..end] {
                d.parent = region;
                c0 = c0.min(d.rect.col);
                r0 = r0.min(d.rect.row);
                c1 = c1.max(d.rect.col + d.rect.w);
                r1 = r1.max(d.rect.row + d.rect.h);
            }
            city.regions.push(Container {
                rect: Rect {
                    col: c0,
                    row: r0,
                    w: c1 - c0,
                    h: r1 - r0,
                },
                parent: atlas_layout::NONE,
                first_child: start as u32,
                child_count: (end - start) as u32,
            });
            start = end;
        }
        source.files = synthetic_input(&city, SEED).into();
        source.unit_count = synthetic_unit_count(&city);
        source.city = Arc::new(city);
        source
    }
}

/// Where the camera is, relative to the city.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    /// The whole city fitted to the frame, looking down at an angle.
    Whole,
    /// A district-sized area at an angle.
    District,
    /// Street level among buildings.
    Street,
    /// The whole city as the flat 2D map (#115): orthographic, straight
    /// down, buildings flattened.
    Flat,
    /// Close to one tall tower near the middle of the city: the Symbols
    /// zoom level, where facades show floors (#107).
    Building,
}

/// One named, fixed picture of the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene {
    /// File name without extension; unique, lower case, dashes.
    pub name: &'static str,
    /// One line for the gallery.
    pub title: &'static str,
    pub city: City,
    pub theme: ThemeId,
    /// `None` draws the city's own heights and unit colours.
    pub lens: Option<LensId>,
    pub view: View,
    pub labels: bool,
    /// Sanity check: at least this share of the frame is not bare ground.
    pub min_cover: f64,
}

/// Every scene, in gallery order. At most a dozen to start (#203); each
/// reference is a committed PNG.
pub const SCENES: &[Scene] = &[
    Scene {
        name: "night-whole",
        title: "Demo city, whole, Night, own colours, labels",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Whole,
        labels: true,
        min_cover: 0.15,
    },
    Scene {
        name: "night-district",
        title: "Demo city, district, Night, own colours",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::District,
        labels: false,
        min_cover: 0.3,
    },
    Scene {
        name: "night-street",
        title: "Demo city, street level, Night, own colours",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Street,
        labels: false,
        min_cover: 0.3,
    },
    Scene {
        name: "night-building",
        title: "Demo city, one tower close up (Symbols level, facade floors), Night",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Building,
        labels: false,
        min_cover: 0.2,
    },
    Scene {
        name: "blueprint-2d-whole",
        title: "Demo city, whole, the flat 2D map, Blueprint, labels",
        city: City::Demo,
        theme: ThemeId::Blueprint,
        lens: None,
        view: View::Flat,
        labels: true,
        min_cover: 0.15,
    },
    Scene {
        name: "blueprint-district",
        title: "Demo city, district, Blueprint, own colours",
        city: City::Demo,
        theme: ThemeId::Blueprint,
        lens: None,
        view: View::District,
        labels: false,
        min_cover: 0.3,
    },
    Scene {
        name: "blueprint-street",
        title: "Demo city, street level, Blueprint, own colours",
        city: City::Demo,
        theme: ThemeId::Blueprint,
        lens: None,
        view: View::Street,
        labels: false,
        min_cover: 0.3,
    },
    Scene {
        name: "blueprint-building",
        title: "Demo city, one tower close up (Symbols level, facade floors), Blueprint",
        city: City::Demo,
        theme: ThemeId::Blueprint,
        lens: None,
        view: View::Building,
        labels: false,
        min_cover: 0.2,
    },
    Scene {
        name: "night-size-district",
        title: "Demo city, district, Night, Size lens",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: Some(LensId::Size),
        view: View::District,
        labels: false,
        min_cover: 0.3,
    },
    Scene {
        name: "night-structure-district",
        title: "Demo city, district, Night, Structure lens, labels",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: Some(LensId::Structure),
        view: View::District,
        labels: true,
        min_cover: 0.3,
    },
    Scene {
        name: "million-whole",
        title: "1,000,000 buildings in regions, whole, Night, labels: region blocks",
        city: City::Million,
        theme: ThemeId::Night,
        lens: None,
        view: View::Whole,
        labels: true,
        min_cover: 0.02,
    },
    Scene {
        name: "small-whole",
        title: "Small city (300 buildings), whole, Night, labels",
        city: City::Small,
        theme: ThemeId::Night,
        lens: None,
        view: View::Whole,
        labels: true,
        min_cover: 0.15,
    },
];

/// The quality every scene is drawn at, fixed so the references do not
/// follow the renderer's default: HDR with 4x MSAA (#113).
pub const QUALITY: RenderQuality = RenderQuality::HIGH;

/// Opens an offscreen renderer at [`SIZE`] asking for [`QUALITY`]; the
/// renderer reduces it to what the device can do, which [`crate::run`]
/// treats as a failure on the reference adapter. `Ok(None)` when the machine has
/// no usable adapter and `ATLAS_REQUIRE_ADAPTER` is not `1`.
///
/// # Errors
/// No adapter while `ATLAS_REQUIRE_ADAPTER=1`, or the renderer failed.
pub fn open_renderer() -> Result<Option<Renderer>, String> {
    match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(SIZE.0, SIZE.1),
        RendererOptions {
            quality: QUALITY,
            ..RendererOptions::default()
        },
    ) {
        Ok(r) => Ok(Some(r)),
        Err(e @ (RenderError::NoAdapter(_) | RenderError::RequestDevice(_))) => {
            if std::env::var("ATLAS_REQUIRE_ADAPTER").as_deref() == Ok("1") {
                Err(format!(
                    "ATLAS_REQUIRE_ADAPTER=1 but no usable adapter: {e}"
                ))
            } else {
                Ok(None)
            }
        }
        Err(e) => Err(format!("renderer failed to start: {e}")),
    }
}

/// A drawn scene.
pub struct Shot {
    pub scene: Scene,
    pub image: Image,
    /// The last frame's statistics.
    pub stats: MapFrameStats,
    pub zoom: Option<ZoomLevel>,
}

const DIST_WHOLE: f64 = 0.8;
const DIST_STREET: f64 = 40.0;
/// Camera distance over the tower's plot side in the Building view.
const DIST_BUILDING: f64 = 1.2;

/// The widest tower within 60 cells of `near`, the lower of equals but at
/// least 4 cells tall: its ground centre and plot side in cells.
fn tower_near(source: &SceneSource, near: DVec2) -> (DVec2, f64) {
    let city = &source.city;
    let mut best: Option<((u8, std::cmp::Reverse<u32>), usize)> = None;
    for (i, b) in city.buildings.iter().enumerate() {
        if source.files[i].shape != Shape::Tower {
            continue;
        }
        let side = f64::from(Bucket(b.bucket).side());
        let p = DVec2::new(
            f64::from(b.col) + side / 2.0,
            -(f64::from(b.row) + side / 2.0),
        );
        if p.distance(near) > 60.0 || b.height < 4.0 {
            continue;
        }
        let key = (b.bucket, std::cmp::Reverse(b.height as u32));
        if best.is_none_or(|(k, _)| key > k) {
            best = Some((key, i));
        }
    }
    let (_, i) = best.expect("a tower near the middle of the city");
    let b = &city.buildings[i];
    let side = f64::from(Bucket(b.bucket).side());
    (
        DVec2::new(
            f64::from(b.col) + side / 2.0,
            -(f64::from(b.row) + side / 2.0),
        ),
        side,
    )
}

impl Shot {
    /// What the last frame drew, in one line.
    #[must_use]
    pub fn drawn(&self) -> String {
        let r = &self.stats.render;
        let s = &self.stats.selection;
        format!(
            "zoom level {}; {} instances ({} buildings, {} module, {} district and {} region blocks), \
             {} plates, {} draw calls, {} glyphs",
            self.zoom.map_or("none", ZoomLevel::name),
            r.instances,
            s.buildings,
            s.module_blocks,
            s.district_blocks,
            s.region_blocks,
            r.plate_instances,
            r.draw_calls,
            r.glyphs
        )
    }
}

/// The camera for `view` over `source`'s city.
#[must_use]
pub fn camera(view: View, source: &SceneSource) -> MapCamera {
    let extent = source.city.extent;
    let (w, h) = (f64::from(extent.0), f64::from(extent.1));
    let centre = DVec2::new(w * 0.5, -h * 0.5);
    let mut c = MapCamera::default();
    c.set_viewport(SIZE.0, SIZE.1);
    match view {
        View::Whole | View::Flat => {
            c.tilt = 0.5;
            c.fit(DVec2::new(0.0, -h), DVec2::new(w, 0.0));
            // `fit` leaves room for any heading; this one is fixed.
            c.distance *= DIST_WHOLE;
        }
        View::District => {
            c.target = centre + DVec2::new(w * 0.1, h * 0.05);
            c.distance = w.max(h) * 0.25;
            c.heading = 0.7;
            c.tilt = 0.9;
        }
        View::Street => {
            c.target = centre - DVec2::new(w * 0.15, 0.0);
            c.distance = DIST_STREET;
            c.heading = 2.1;
            c.tilt = 1.15;
        }
        View::Building => {
            let (centre, side) = tower_near(source, centre - DVec2::new(w * 0.1, 0.0));
            c.target = centre;
            c.distance = side * DIST_BUILDING;
            c.heading = 0.6;
            c.tilt = 1.1;
        }
    }
    c
}

/// Names of the `n` largest districts, pinned to their centres.
fn labels(city: &atlas_layout::City, n: usize) -> Vec<TextItem> {
    let mut districts: Vec<(usize, &atlas_layout::Container)> =
        city.districts.iter().enumerate().collect();
    districts.sort_by_key(|(i, d)| (std::cmp::Reverse(d.rect.area()), *i));
    districts
        .iter()
        .take(n)
        .map(|(i, d)| {
            let r = d.rect;
            let centre = DVec3::new(
                f64::from(r.col) + f64::from(r.w) / 2.0,
                -(f64::from(r.row) + f64::from(r.h) / 2.0),
                0.0,
            );
            TextItem {
                align: TextAlign::Center,
                ..TextItem::new(format!("district {i}"), TextAnchor::World(centre), 16.0)
            }
        })
        .collect()
}

/// Frames drawn before the one kept, a second apart: long enough for the
/// zoom level's minimum stay and any cross-fade to settle.
const WARM_FRAMES: u32 = 4;
const FRAME_STEP_MS: f64 = 1000.0;

/// Draws `scenes` one by one on `renderer`, each from a fresh map so no
/// scene depends on the one before. Cities are built once per kind.
///
/// # Errors
/// A scene batch was refused, a frame was skipped or the read-back failed.
pub fn shoot(mut renderer: Renderer, scenes: &[Scene]) -> Result<(Vec<Shot>, Renderer), String> {
    let mut shots = Vec::with_capacity(scenes.len());
    let mut sources: Vec<(City, SceneSource)> = Vec::new();
    for &scene in scenes {
        eprintln!("atlas-shots: drawing {}", scene.name);
        let source = match sources.iter().position(|(c, _)| *c == scene.city) {
            Some(i) => sources[i].1.clone(),
            None => {
                let source = scene.city.source();
                sources.push((scene.city, source.clone()));
                source
            }
        };
        let theme = scene.theme.theme();
        // A fresh worker per scene, built with the scene's lens and theme
        // ramps: no scene depends on the one before.
        let mut worker = SceneWorker::new(WorkerConfig {
            leaf_cells: LEAF_CELLS,
            ramps: theme.ramps(),
        });
        let lens = scene.lens.map(|id| LensInput {
            id,
            height: source.city.buildings.iter().map(|b| b.height).collect(),
            colour: match id {
                LensId::Size => LensColour::Height,
                LensId::Structure => {
                    LensColour::Category(source.files.iter().map(|f| f.unit).collect())
                }
            },
        });
        let batches = worker.handle(
            SceneMsg::Build {
                input_version: 1,
                source: source.clone(),
                lens,
                upto: SceneStage::Measured,
            },
            0,
        );
        // Stand-in symbols as the viewer uses, so facades show floors at
        // the Symbols zoom level (#107).
        let mut built = SyntheticScene {
            worker,
            source: source.clone(),
            batches,
            extent: source.city.extent,
            generate_ms: 0.0,
            build_ms: 0.0,
        };
        let floors = synthetic_floors(&mut built, SEED);
        let batches = built.batches.into_iter().chain(floors);
        renderer.set_theme(&theme);
        renderer.draw_text(&if scene.labels {
            labels(&source.city, 24)
        } else {
            Vec::new()
        });
        let mut map = MapRenderer::new(renderer);
        map.animations_mut().set_reduced_motion(true);
        for b in batches {
            map.apply(&b, 0.0)
                .map_err(|e| format!("{}: batch refused: {e}", scene.name))?;
        }
        let mut cam = camera(scene.view, &source);
        if scene.view == View::Flat {
            let tilt = cam.tilt;
            ModeSwitch::start_in_2d(&mut cam, map.animations_mut(), tilt);
        }
        let mut stats = MapFrameStats::default();
        for i in 0..=WARM_FRAMES {
            stats = map.frame(&cam, f64::from(i) * FRAME_STEP_MS);
            if let Some(skip) = stats.render.skipped {
                return Err(format!("{}: frame skipped: {skip:?}", scene.name));
            }
        }
        let zoom = map.zoom_level();
        let rgba = map
            .renderer()
            .read_pixels()
            .map_err(|e| format!("{}: read-back failed: {e}", scene.name))?;
        shots.push(Shot {
            scene,
            image: Image::from_rgba(SIZE.0, SIZE.1, &rgba),
            stats,
            zoom,
        });
        renderer = map.into_renderer();
    }
    Ok((shots, renderer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_file_safe() {
        assert!(!SCENES.is_empty() && SCENES.len() <= 12, "a dozen at most");
        for (i, s) in SCENES.iter().enumerate() {
            assert!(
                s.name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{}",
                s.name
            );
            assert!(SCENES[..i].iter().all(|t| t.name != s.name), "{}", s.name);
        }
    }

    #[test]
    fn size_is_within_the_reference_limit() {
        assert!(SIZE.0 <= 960 && SIZE.1 <= 540);
    }

    #[test]
    fn every_theme_view_and_lens_is_covered() {
        for t in [ThemeId::Night, ThemeId::Blueprint] {
            assert!(SCENES.iter().any(|s| s.theme == t), "{t:?}");
        }
        for v in [
            View::Whole,
            View::Flat,
            View::District,
            View::Street,
            View::Building,
        ] {
            assert!(SCENES.iter().any(|s| s.view == v), "{v:?}");
        }
        for l in LensId::ALL {
            assert!(SCENES.iter().any(|s| s.lens == Some(l)), "{l:?}");
        }
        for c in [City::Demo, City::Small, City::Million] {
            assert!(SCENES.iter().any(|s| s.city == c), "{c:?}");
        }
        assert!(SCENES.iter().any(|s| s.labels));
    }
}
