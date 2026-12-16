//! The named scenes and how they are drawn.
//!
//! A scene is a seeded synthetic city, a theme, an optional lens, a camera
//! and whether labels are on. To add one, add an entry to [`SCENES`] and
//! regenerate the references (see the crate README).

use std::sync::Arc;

use atlas_layout::{Bucket, Container, Rect};
use atlas_render::synthetic::{
    LEAF_CELLS, SyntheticScene, synthetic_floors, synthetic_ribbon_table, synthetic_source,
};
use atlas_render::{
    MapCamera, MapFrameStats, MapRenderer, ModeSwitch, PhysicalSize, PickResult, QualityLevel,
    RenderError, RenderQuality, RenderTarget, Renderer, RendererOptions, ThemeId,
};
use atlas_scene::{
    BuildingFlags, LabelStats, LensColour, LensId, LensInput, SceneMsg, SceneSource, SceneStage,
    SceneWorker, Shape, WorkerConfig, ZoomLevel, synthetic_input, synthetic_unit_count,
};
use glam::DVec2;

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
    /// The demo city with ten landmarks and three hubs marked (#557): the
    /// flags the graph gives a real repository, set by a fixed rule here.
    Marked,
}

impl City {
    #[must_use]
    pub const fn buildings(self) -> u32 {
        match self {
            City::Demo => 100_000,
            City::Small => 300,
            City::Marked => 100_000,
            City::Million => 1_000_000,
        }
    }

    /// The scene source for this city.
    #[must_use]
    pub fn source(self) -> SceneSource {
        let (mut source, _) = synthetic_source(self.buildings(), SEED);
        if self == City::Marked {
            mark(&mut source);
            return source;
        }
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

/// Marks ten landmarks and three hubs on `source`'s files by a fixed rule:
/// the tallest towers (three of them within a third of the city's width of
/// the district view's centre, so that view shows some) are landmarks, and
/// the widest towers (two near that centre) are hubs.
fn mark(source: &mut SceneSource) {
    let city = &source.city;
    let (w, h) = (f64::from(city.extent.0), f64::from(city.extent.1));
    let near = DVec2::new(w * 0.6, -h * 0.55);
    let is_near = |b: &atlas_layout::Building| {
        DVec2::new(f64::from(b.col), -f64::from(b.row)).distance(near) < w * 0.12
    };
    let towers = |near_only: bool| -> Vec<usize> {
        (0..city.buildings.len())
            .filter(|&i| {
                source.files[i].shape == Shape::Tower && is_near(&city.buildings[i]) == near_only
            })
            .collect()
    };
    let top = |mut v: Vec<usize>, key: &dyn Fn(usize) -> (u32, u32), n: usize| {
        v.sort_by_key(|&i| (std::cmp::Reverse(key(i)), i));
        v.truncate(n);
        v
    };
    let tall = |i: usize| (city.buildings[i].height as u32, 0);
    let wide = |i: usize| {
        (
            u32::from(city.buildings[i].bucket),
            city.buildings[i].height as u32,
        )
    };
    let mut landmarks = top(towers(true), &tall, 3);
    landmarks.extend(top(towers(false), &tall, 7));
    let mut hubs = top(towers(true), &wide, 2);
    hubs.retain(|i| !landmarks.contains(i));
    hubs.extend(
        top(towers(false), &wide, 3)
            .into_iter()
            .filter(|i| !landmarks.contains(i))
            .take(1),
    );
    let mut files = source.files.to_vec();
    for i in landmarks {
        files[i].flags |= BuildingFlags::LANDMARK;
    }
    for i in hubs {
        files[i].flags |= BuildingFlags::HUB;
    }
    source.files = files.into();
}

/// Where the camera is, relative to the city.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    /// The whole city fitted to the frame, looking down at an angle.
    Whole,
    /// A district-sized area at an angle.
    District,
    /// Closer over the district view's centre, so the district there
    /// fills enough of the frame for the Modules zoom level (#604).
    Modules,
    /// Street level among buildings.
    Street,
    /// The whole city as the flat 2D map (#115): orthographic, straight
    /// down, buildings flattened.
    Flat,
    /// Close to one tall tower near the middle of the city: the Symbols
    /// zoom level, where facades show floors (#107).
    Building,
    /// Over the same tower from further out, so its module's highways show
    /// leaving it (#437).
    Focus,
    /// Frame `n` of the scripted fly-over of 3,600 frames
    /// ([`atlas_scene::camera_path`], #117), 3D.
    Path(u32),
}

/// What a scene shows and when it is drawn (#117). Everything but
/// `Settled` runs with motion on and draws at fixed clock times, so the
/// picture is the same on every run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Moment {
    /// Settled: every fade over, lens cut (reduced motion).
    Settled,
    /// The camera flies from `from` to the scene's view and the frame is
    /// kept `ms` after the move, inside the cross-fade (#112).
    Fade { from: View, ms: f64 },
    /// The 2D switch (#115) asked for at the scene's view, kept `ms` later.
    ModeSwitch { ms: f64 },
    /// The lens switches from Size to Structure, kept `ms` later, inside
    /// the blend.
    LensSwitch { ms: f64 },
    /// A tower selected (#109); the hover highlight is not drawn.
    Highlight,
    /// Settled with a highlight set lit (#348): the files of every fifth
    /// module and every 40th file keep their lens colour, the rest dim;
    /// district labels carry the counts.
    LitSet,
    /// Settled, then with motion on the frame kept at `ms` on the clock, so
    /// ribbon pulses stand at a fixed place (#437).
    Pulses { ms: f64 },
}

/// The ribbons a scene draws (#437), from the seeded synthetic links
/// ([`atlas_render::synthetic::synthetic_ribbon_table`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ribbons {
    None,
    /// The highways of the zoom level's grain at rest: districts at
    /// Systems, modules closer in. Possible edges counted, so solid,
    /// thinner, dashed and dotted highways show side by side.
    Highways,
    /// The focused tower selected and its module's highways with direction
    /// pulses (static arrows with reduced motion).
    Focus,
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
    /// What is shown and when.
    pub moment: Moment,
    /// Ribbons drawn (#437).
    pub ribbons: Ribbons,
    /// Quality rung drawn at (#114): `Full` is the suite's own quality.
    pub rung: QualityLevel,
    /// Sanity check: at least this share of the frame is not bare ground.
    pub min_cover: f64,
}

/// Every scene, in gallery order. At most 32 (#203, #117, #437); each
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "night-dependencies-district",
        title: "Demo city, district, Night, Dependencies lens (synthetic fan-out, mostly 0 with a tail)",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: Some(LensId::Dependencies),
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "blueprint-cycles-district",
        title: "Demo city, district, Blueprint, Cycles lens (synthetic cycles)",
        city: City::Demo,
        theme: ThemeId::Blueprint,
        lens: Some(LensId::Cycles),
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "night-unused-district",
        title: "Demo city, district, Night, Unused lens (synthetic marks)",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: Some(LensId::Unused),
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "night-churn-district",
        title: "Demo city, district, Night, Churn lens (synthetic commits)",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: Some(LensId::Churn),
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "blueprint-owners-district",
        title: "Demo city, district, Blueprint, Owners lens (synthetic owners, no names)",
        city: City::Demo,
        theme: ThemeId::Blueprint,
        lens: Some(LensId::Owners),
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "night-age-district",
        title: "Demo city, district, Night, Age lens (synthetic ages)",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: Some(LensId::Age),
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "blueprint-knowledge-risk-district",
        title: "Demo city, district, Blueprint, Knowledge risk lens (synthetic shares)",
        city: City::Demo,
        theme: ThemeId::Blueprint,
        lens: Some(LensId::KnowledgeRisk),
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "night-complexity-district",
        title: "Demo city, district, Night, Complexity lens (synthetic values)",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: Some(LensId::Complexity),
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "blueprint-language-district",
        title: "Demo city, district, Blueprint, Language lens (synthetic languages)",
        city: City::Demo,
        theme: ThemeId::Blueprint,
        lens: Some(LensId::Language),
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "night-public-api-district",
        title: "Demo city, district, Night, Public API lens (synthetic exports)",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: Some(LensId::PublicApi),
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "night-custom-district",
        title: "Demo city, district, Night, Custom lens (synthetic values and heights from a pattern, as a lens file would give)",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: Some(LensId::Custom),
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.15,
    },
    Scene {
        name: "path-0000",
        title: "Demo city, Night, frame 0 of 3,600 of the scripted fly-over",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Path(0),
        labels: true,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.15,
    },
    Scene {
        name: "path-0600",
        title: "Demo city, Night, frame 600 of 3,600 of the scripted fly-over",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Path(600),
        labels: true,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.15,
    },
    Scene {
        name: "path-1200",
        title: "Demo city, Night, frame 1200 of 3,600 of the scripted fly-over",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Path(1200),
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.2,
    },
    Scene {
        name: "path-1800",
        title: "Demo city, Night, frame 1800 of 3,600 of the scripted fly-over",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Path(1800),
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.2,
    },
    Scene {
        name: "path-2400",
        title: "Demo city, Night, frame 2400 of 3,600 of the scripted fly-over",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Path(2400),
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.15,
    },
    Scene {
        name: "path-3000",
        title: "Demo city, Night, frame 3000 of 3,600 of the scripted fly-over",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Path(3000),
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.15,
    },
    Scene {
        name: "fade-out-early",
        title: "Cross-fade, 40 ms in: street level to district, Night",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::District,
        labels: false,
        moment: Moment::Fade {
            from: View::Street,
            ms: 40.0,
        },
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.2,
    },
    Scene {
        name: "fade-out-mid",
        title: "Cross-fade, 120 ms in: street level to district, Night",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::District,
        labels: false,
        moment: Moment::Fade {
            from: View::Street,
            ms: 120.0,
        },
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.2,
    },
    Scene {
        name: "mode-switch-mid",
        title: "Switching to the 2D map, 150 ms in, Night",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Whole,
        labels: false,
        moment: Moment::ModeSwitch { ms: 150.0 },
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.15,
    },
    Scene {
        name: "lens-switch-mid",
        title: "Lens blend from Size to Structure, 200 ms in, Night",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: Some(LensId::Size),
        view: View::District,
        labels: false,
        moment: Moment::LensSwitch { ms: 200.0 },
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "night-highlight",
        title: "Close-up of towers, one selected, Night",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Building,
        labels: false,
        moment: Moment::Highlight,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.2,
    },
    Scene {
        name: "night-highlight-no-bloom",
        title: "Selected tower, Night, quality rung no-bloom",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Building,
        labels: false,
        moment: Moment::Highlight,
        ribbons: Ribbons::None,
        rung: QualityLevel::NoBloom,
        min_cover: 0.2,
    },
    Scene {
        name: "night-lit-set",
        title: "Highlight set lit, the rest dimmed, labels with counts, Night",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: Some(LensId::Structure),
        view: View::Whole,
        labels: true,
        moment: Moment::LitSet,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.15,
    },
    Scene {
        name: "blueprint-lit-set",
        title: "Highlight set lit, the rest dimmed, district, Blueprint",
        city: City::Demo,
        theme: ThemeId::Blueprint,
        lens: Some(LensId::Structure),
        view: View::District,
        labels: false,
        moment: Moment::LitSet,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "night-district-no-aa",
        title: "District, Night, quality rung no-aa",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::District,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::NoAa,
        min_cover: 0.3,
    },
    Scene {
        name: "night-highways",
        title: "Demo city, whole, Night, district highways: solid, thinner, dashed, dotted",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Whole,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::Highways,
        rung: QualityLevel::Full,
        min_cover: 0.15,
    },
    Scene {
        name: "blueprint-highways-2d",
        title: "Demo city, whole, the flat 2D map, Blueprint, highways over the plates",
        city: City::Demo,
        theme: ThemeId::Blueprint,
        lens: None,
        view: View::Flat,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::Highways,
        rung: QualityLevel::Full,
        min_cover: 0.15,
    },
    Scene {
        name: "night-ribbons-focus",
        title: "Demo city, a focused tower's module highways with direction pulses, Night",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Focus,
        labels: false,
        moment: Moment::Pulses { ms: 400.0 },
        ribbons: Ribbons::Focus,
        rung: QualityLevel::Full,
        min_cover: 0.2,
    },
    Scene {
        name: "night-ribbons-still",
        title: "The same focus with reduced motion: static arrows, Night",
        city: City::Demo,
        theme: ThemeId::Night,
        lens: None,
        view: View::Focus,
        labels: false,
        moment: Moment::Settled,
        ribbons: Ribbons::Focus,
        rung: QualityLevel::Full,
        min_cover: 0.2,
    },
    Scene {
        name: "night-landmarks-whole",
        title: "Marked city, whole (Systems level): ten landmark names and hub marks, Night",
        city: City::Marked,
        theme: ThemeId::Night,
        lens: None,
        view: View::Whole,
        labels: true,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.15,
    },
    Scene {
        name: "night-landmarks-district",
        title: "Marked city, a district (Modules level): landmark names stay beside module names, Night",
        city: City::Marked,
        theme: ThemeId::Night,
        lens: None,
        view: View::Modules,
        labels: true,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
        min_cover: 0.3,
    },
    Scene {
        name: "night-landmarks-highways",
        title: "Marked city, whole (Systems level), district highways under the landmark names and hub marks, Night",
        city: City::Marked,
        theme: ThemeId::Night,
        lens: None,
        view: View::Whole,
        labels: true,
        moment: Moment::Settled,
        ribbons: Ribbons::Highways,
        rung: QualityLevel::Full,
        min_cover: 0.15,
    },
    Scene {
        name: "blueprint-landmarks-whole",
        title: "Marked city, whole (Systems level): landmark names and hub marks, Blueprint",
        city: City::Marked,
        theme: ThemeId::Blueprint,
        lens: None,
        view: View::Whole,
        labels: true,
        moment: Moment::Settled,
        ribbons: Ribbons::None,
        rung: QualityLevel::Full,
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
    /// The last frame's label placement; `cut_off` is set when any frame
    /// drawn for the scene was cut off.
    pub labels: LabelStats,
}

const DIST_WHOLE: f64 = 0.8;
const DIST_STREET: f64 = 40.0;
/// Distance of the Modules view, as a share of the city's longer side.
const DIST_MODULES: f64 = 0.18;
/// Camera distance over the tower's plot side in the Building view.
const DIST_BUILDING: f64 = 1.2;
/// Camera distance over the city's larger side in the Focus view.
const DIST_FOCUS: f64 = 0.6;

/// The widest tower within 60 cells of `near`, the lower of equals but at
/// least 4 cells tall: its ground centre, plot side in cells and file index.
fn tower_near(source: &SceneSource, near: DVec2) -> (DVec2, f64, usize) {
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
        i,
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
             {} plates, {} draw calls, {} glyphs, {} fades, {} of {} label candidates tried",
            self.zoom.map_or("none", ZoomLevel::name),
            r.instances,
            s.buildings,
            s.module_blocks,
            s.district_blocks,
            s.region_blocks,
            r.plate_instances,
            r.draw_calls,
            r.glyphs,
            s.fades,
            self.labels.tried,
            self.labels.candidates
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
        View::Modules => {
            c.target = centre + DVec2::new(w * 0.1, h * 0.05);
            c.distance = w.max(h) * DIST_MODULES;
            c.heading = 0.7;
            c.tilt = 0.9;
        }
        View::Street => {
            c.target = centre - DVec2::new(w * 0.15, 0.0);
            c.distance = DIST_STREET;
            c.heading = 2.1;
            c.tilt = 1.15;
        }
        View::Path(frame) => {
            let p = atlas_scene::pose(extent, frame, atlas_scene::DEFAULT_FRAMES);
            c.target = DVec2::new(p.target[0], p.target[1]);
            c.distance = p.distance;
            c.heading = p.heading;
            c.tilt = p.tilt;
        }
        View::Building => {
            let (centre, side, _) = tower_near(source, building_search_point(source));
            c.target = centre;
            c.distance = side * DIST_BUILDING;
            c.heading = 0.6;
            c.tilt = 1.1;
        }
        View::Focus => {
            let (centre, _, _) = tower_near(source, building_search_point(source));
            c.target = centre;
            c.distance = w.max(h) * DIST_FOCUS;
            c.heading = 0.6;
            c.tilt = 0.75;
        }
    }
    c
}

/// A fan-out shaped like a real repository's (ripgrep: 141 of 231 files at
/// 0, a tail to 25): about 61 in 100 files at 0, the rest rising slowly
/// with few at the top. A fixed hash of the file number, so the shot is
/// deterministic (#564).
fn skewed_fan_out(i: usize) -> f32 {
    let h = (i as u32).wrapping_mul(2_654_435_761) >> 8;
    if h % 100 < 61 {
        return 0.0;
    }
    let t = (h / 100) % 100;
    (1 + t * t / 400) as f32
}

/// The lens `id` over `source`'s files. The synthetic city has no graph:
/// heights are its own, and the graph lenses take values from a fixed
/// pattern of building and module numbers.
fn lens_input(source: &SceneSource, id: LensId) -> LensInput {
    let b = &source.city.buildings;
    let height: Arc<[f32]> = b.iter().map(|b| b.height).collect();
    let (height, colour) = match id {
        LensId::Size => (height, LensColour::Height),
        LensId::Structure => (
            height,
            LensColour::Category(source.files.iter().map(|f| f.unit).collect()),
        ),
        LensId::Dependencies => (
            height,
            LensColour::TwoHue((0..b.len()).map(skewed_fan_out).collect()),
        ),
        LensId::Cycles => {
            let member = |m: u32| m % 4 == 1;
            (
                b.iter()
                    .map(|b| {
                        if member(b.module) {
                            2.0 + (b.module % 7) as f32
                        } else {
                            0.0
                        }
                    })
                    .collect(),
                LensColour::Classes(
                    b.iter().map(|b| u8::from(member(b.module))).collect(),
                    &atlas_scene::lens::defs::CYCLE_CLASSES,
                ),
            )
        }
        // A lens file that names most files: values and heights from a
        // pattern, and every ninth file left out (0).
        LensId::Custom => {
            let named = |i: usize| i % 9 != 4;
            (
                b.iter()
                    .enumerate()
                    .map(|(i, _)| if named(i) { (i % 13) as f32 * 3.0 } else { 0.0 })
                    .collect(),
                LensColour::Sequential(
                    (0..b.len())
                        .map(|i| if named(i) { ((i * 7) % 31) as f32 } else { 0.0 })
                        .collect(),
                ),
            )
        }
        LensId::Unused => {
            let class = |i: usize| match i % 11 {
                0 => 2u8,
                5 => 1,
                _ => 0,
            };
            (
                b.iter()
                    .enumerate()
                    .map(|(i, b)| if class(i) > 0 { b.height } else { 0.0 })
                    .collect(),
                LensColour::Classes(
                    (0..b.len()).map(class).collect(),
                    &atlas_scene::lens::defs::UNUSED_CLASSES,
                ),
            )
        }
        // Git lenses (#558): synthetic commits, ages, owners by module and
        // shares; no real history and no names.
        LensId::Churn => (
            height,
            LensColour::Sequential(
                b.iter()
                    .enumerate()
                    .map(|(i, _)| ((i * 7) % 19) as f32)
                    .collect(),
            ),
        ),
        LensId::Age => (
            height,
            // Most files changed lately, every sixth long settled.
            LensColour::Sequential(
                (0..b.len())
                    .map(|i| if i % 6 == 0 { 900.0 } else { (i % 5) as f32 })
                    .collect(),
            ),
        ),
        LensId::Owners => (
            b.iter().map(|b| 1.0 + (b.module % 6) as f32).collect(),
            LensColour::Classes(
                b.iter().map(|b| (b.module % 10) as u8).collect(),
                &atlas_scene::lens::git::OWNER_CLASSES,
            ),
        ),
        LensId::KnowledgeRisk => (
            height,
            // Most files shared; every fourth written by one person.
            LensColour::TwoHue(
                (0..b.len())
                    .map(|i| if i % 4 == 0 { 100.0 } else { (i % 9) as f32 })
                    .collect(),
            ),
        ),
        LensId::Complexity => (
            b.iter()
                .enumerate()
                .map(|(i, b)| b.height * (0.3 + (i % 5) as f32 * 0.15))
                .collect(),
            LensColour::TwoHue(b.iter().enumerate().map(|(i, _)| (i % 31) as f32).collect()),
        ),
        LensId::Language => (
            height,
            LensColour::Classes(
                b.iter().map(|b| (b.module % 10) as u8).collect(),
                &atlas_scene::lens::defs::LANGUAGE_CLASSES,
            ),
        ),
        LensId::PublicApi => {
            let class = |i: usize| u8::from(i.is_multiple_of(3));
            (
                b.iter()
                    .enumerate()
                    .map(|(i, b)| if class(i) > 0 { b.height } else { 0.0 })
                    .collect(),
                LensColour::Classes(
                    (0..b.len()).map(class).collect(),
                    &atlas_scene::lens::defs::PUBLIC_API_CLASSES,
                ),
            )
        }
    };
    LensInput { id, height, colour }
}

/// The files a [`Moment::LitSet`] lights: those of every fifth module, and
/// every 40th file.
fn lit_set(source: &SceneSource) -> atlas_scene::HighlightSet {
    atlas_scene::HighlightSet::files(
        source
            .city
            .buildings
            .iter()
            .enumerate()
            .filter(|(i, b)| b.module % 5 == 0 || i % 40 == 0)
            .map(|(i, _)| i as u32)
            .collect(),
    )
}

/// Seed of the synthetic links the ribbon scenes draw.
const RIBBON_SEED: u64 = 7;

/// The ribbons `kind` asks for over `source`'s city at `level`: the
/// highways of its grain, or the focused tower's module highways.
fn scene_ribbons(
    source: &SceneSource,
    kind: Ribbons,
    level: Option<ZoomLevel>,
) -> Vec<atlas_scene::ribbons::Ribbon> {
    use atlas_scene::ribbons::{ContainerLevel, ContainerRef, Grain, ViewParams};
    let city = &source.city;
    let params = |grain, cap| ViewParams {
        grain,
        include_possible: true,
        cap,
        ..ViewParams::default()
    };
    match kind {
        Ribbons::None => Vec::new(),
        Ribbons::Highways => {
            let grain = level.and_then(Grain::for_level).unwrap_or(Grain::District);
            synthetic_ribbon_table(city, RIBBON_SEED)
                .view(city, &params(grain, atlas_scene::ribbons::MAX_RIBBONS))
                .ribbons
        }
        Ribbons::Focus => {
            let file = tower_near(source, building_search_point(source)).2;
            let m = ContainerRef::new(ContainerLevel::Module, city.buildings[file].module);
            synthetic_ribbon_table(city, RIBBON_SEED)
                .view(city, &params(Grain::Module, usize::MAX))
                .ribbons
                .into_iter()
                .filter(|r| r.from == m || r.to == m)
                .take(atlas_scene::ribbons::MAX_RIBBONS)
                .collect()
        }
    }
}

/// Where the Building view and the highlight look for their tower.
fn building_search_point(source: &SceneSource) -> DVec2 {
    let (w, h) = (
        f64::from(source.city.extent.0),
        f64::from(source.city.extent.1),
    );
    DVec2::new(w * 0.5, -h * 0.5) - DVec2::new(w * 0.1, 0.0)
}

/// The widest tower near `near` as a pick result.
fn tower_pick(source: &SceneSource, near: DVec2) -> PickResult {
    PickResult::File {
        file: tower_near(source, near).2 as u32,
        node: None,
        floor: None,
    }
}

/// Draws the scene's frames on `map` and returns the camera, the stats of
/// the one kept, and whether label placement was cut off in any frame.
/// Settled scenes run in reduced motion with five frames a second apart;
/// the others run with motion on at fixed clock times.
fn draw_scene(
    map: &mut MapRenderer,
    worker: &mut SceneWorker,
    source: &SceneSource,
    scene: &Scene,
) -> Result<(MapCamera, MapFrameStats, bool), String> {
    let name = scene.name;
    let mut cam = camera(scene.view, source);
    // Labels cut off in any frame drawn, not only the one kept: an earlier
    // frame's labels still fade into it (#286).
    let cut_off = std::cell::Cell::new(false);
    let mut frame = |map: &mut MapRenderer, cam: &MapCamera, ms: f64| {
        let stats = map.frame(cam, ms);
        cut_off.set(cut_off.get() || map.label_stats().cut_off);
        match stats.render.skipped {
            Some(skip) => Err(format!("{name}: frame skipped: {skip:?}")),
            None => Ok(stats),
        }
    };
    let settle = |map: &mut MapRenderer,
                  cam: &MapCamera,
                  frame: &mut dyn FnMut(
        &mut MapRenderer,
        &MapCamera,
        f64,
    ) -> Result<MapFrameStats, String>| {
        let mut stats = MapFrameStats::default();
        for i in 0..=WARM_FRAMES {
            stats = frame(map, cam, f64::from(i) * FRAME_STEP_MS)?;
        }
        Ok::<_, String>(stats)
    };
    // Where time stands after the settling frames.
    const T0: f64 = (WARM_FRAMES as f64 + 1.0) * FRAME_STEP_MS;
    if scene.ribbons != Ribbons::None {
        // The grain follows the zoom level the view settles at: one frame
        // finds it, at the time the first settling frame draws anyway.
        if scene.view == View::Flat {
            let tilt = cam.tilt;
            ModeSwitch::start_in_2d(&mut cam, map.animations_mut(), tilt);
        }
        frame(map, &cam, 0.0)?;
        let ribbons = scene_ribbons(source, scene.ribbons, map.zoom_level());
        map.set_ribbons(&ribbons);
        if scene.ribbons == Ribbons::Focus {
            map.set_ribbon_pulses(true);
            let near = building_search_point(source);
            map.set_selection(Some(tower_pick(source, near)));
        }
    }
    let stats = match scene.moment {
        Moment::Settled => {
            if scene.view == View::Flat && scene.ribbons == Ribbons::None {
                let tilt = cam.tilt;
                ModeSwitch::start_in_2d(&mut cam, map.animations_mut(), tilt);
            }
            settle(map, &cam, &mut frame)?
        }
        Moment::Fade { from, ms } => {
            let first = camera(from, source);
            settle(map, &first, &mut frame)?;
            // The move, then the frame inside the fade it starts.
            frame(map, &cam, T0)?;
            frame(map, &cam, T0 + ms)?
        }
        Moment::ModeSwitch { ms } => {
            settle(map, &cam, &mut frame)?;
            let mut mode = ModeSwitch::new();
            mode.set_2d(true, &mut cam, map.animations_mut(), T0);
            mode.update(&mut cam, map.animations_mut(), T0);
            frame(map, &cam, T0)?;
            mode.update(&mut cam, map.animations_mut(), T0 + ms);
            frame(map, &cam, T0 + ms)?
        }
        Moment::LensSwitch { ms } => {
            settle(map, &cam, &mut frame)?;
            let lens = lens_input(source, LensId::Structure);
            for b in worker.handle(SceneMsg::Lens(lens), T0 as u64) {
                map.apply(&b, T0)
                    .map_err(|e| format!("{name}: batch refused: {e}"))?;
            }
            frame(map, &cam, T0)?;
            frame(map, &cam, T0 + ms)?
        }
        Moment::Highlight => {
            settle(map, &cam, &mut frame)?;
            let near = building_search_point(source);
            map.set_selection(Some(tower_pick(source, near)));
            frame(map, &cam, T0)?
        }
        Moment::Pulses { ms } => {
            settle(map, &cam, &mut frame)?;
            frame(map, &cam, T0 + ms)?
        }
        Moment::LitSet => {
            let set = lit_set(source);
            let mask = set.mask(&source.city);
            for b in worker.handle(SceneMsg::Highlight(Some(set)), 0) {
                map.apply(&b, 0.0)
                    .map_err(|e| format!("{name}: batch refused: {e}"))?;
            }
            map.set_highlight_counts(Some(Arc::new(atlas_scene::HighlightCounts::new(
                &source.city,
                &mask,
            ))));
            settle(map, &cam, &mut frame)?
        }
    };
    Ok((cam, stats, cut_off.get()))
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
        let lens = scene.lens.map(|id| lens_input(&source, id));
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
        // No text left over from the scene before, and no ribbon pulses: a
        // focus scene turns them on in the renderer, which every later
        // scene shares (#604: the highways after it drew with pulses).
        renderer.draw_text(&[]);
        renderer.set_ribbon_pulses(false);
        let mut map = MapRenderer::new(renderer);
        if scene.labels {
            // The label pass (#111) with made-up names.
            map.set_label_source(Some(Box::new(atlas_scene::SyntheticLabels)));
            // Every candidate is tried however slow the machine: with the
            // 0.5 ms frame clock, a stall on a loaded CI runner cut
            // path-0600 off after 8 of its 20 candidates (#286).
            map.set_label_steps(Some(u32::MAX));
        }
        // Motion stays on only for the scenes that show a transition.
        map.animations_mut().set_reduced_motion(matches!(
            scene.moment,
            Moment::Settled | Moment::Highlight | Moment::LitSet
        ));
        for b in batches {
            map.apply(&b, 0.0)
                .map_err(|e| format!("{}: batch refused: {e}", scene.name))?;
        }
        map.renderer_mut().set_quality(scene.rung.limit(QUALITY));
        let (_, stats, cut_off) = draw_scene(&mut map, &mut built.worker, &source, &scene)?;
        let zoom = map.zoom_level();
        let mut labels = map.label_stats();
        labels.cut_off |= cut_off;
        let rgba = map
            .renderer()
            .read_pixels()
            .map_err(|e| format!("{}: read-back failed: {e}", scene.name))?;
        shots.push(Shot {
            scene,
            image: Image::from_rgba(SIZE.0, SIZE.1, &rgba),
            stats,
            zoom,
            labels,
        });
        renderer = map.into_renderer();
    }
    // Back to the suite's own quality for whoever reuses the renderer.
    renderer.set_quality(QUALITY);
    Ok((shots, renderer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_file_safe() {
        assert!(!SCENES.is_empty() && SCENES.len() <= 48, "48 at most");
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
            View::Focus,
        ] {
            assert!(SCENES.iter().any(|s| s.view == v), "{v:?}");
        }
        for l in LensId::ALL {
            assert!(SCENES.iter().any(|s| s.lens == Some(l)), "{l:?}");
        }
        for c in [City::Demo, City::Small, City::Million, City::Marked] {
            assert!(SCENES.iter().any(|s| s.city == c), "{c:?}");
        }
        assert!(SCENES.iter().any(|s| s.labels));
    }

    #[test]
    fn moments_rungs_and_path_frames_are_covered() {
        let any = |f: fn(&Scene) -> bool| SCENES.iter().any(f);
        assert!(any(|s| matches!(s.moment, Moment::Fade { .. })));
        assert!(any(|s| matches!(s.moment, Moment::ModeSwitch { .. })));
        assert!(any(|s| matches!(s.moment, Moment::LensSwitch { .. })));
        assert!(any(|s| s.moment == Moment::Highlight));
        assert!(any(|s| s.moment == Moment::LitSet));
        assert!(any(|s| matches!(s.moment, Moment::Pulses { .. })));
        assert!(any(|s| s.rung == QualityLevel::NoBloom));
        assert!(any(|s| s.rung == QualityLevel::NoAa));
        assert!(
            SCENES
                .iter()
                .filter(|s| matches!(s.view, View::Path(_)))
                .count()
                >= 6
        );
    }

    /// #437: highways at the whole-city view in both themes, in 2D, and a
    /// focus with moving pulses and with static arrows.
    #[test]
    fn ribbon_scenes_are_covered() {
        let any = |f: &dyn Fn(&Scene) -> bool| SCENES.iter().any(f);
        for t in ThemeId::ALL {
            assert!(any(&|s| s.ribbons == Ribbons::Highways
                && s.theme == t
                && matches!(s.view, View::Whole | View::Flat)));
        }
        assert!(any(&|s| s.ribbons != Ribbons::None && s.view == View::Flat));
        assert!(any(
            &|s| s.ribbons == Ribbons::Focus && matches!(s.moment, Moment::Pulses { .. })
        ));
        assert!(any(
            &|s| s.ribbons == Ribbons::Focus && s.moment == Moment::Settled
        ));
    }

    #[test]
    fn path_frames_are_on_the_pinned_path() {
        for s in SCENES {
            if let View::Path(f) = s.view {
                assert!(f < atlas_scene::DEFAULT_FRAMES, "{}", s.name);
            }
        }
    }
}
