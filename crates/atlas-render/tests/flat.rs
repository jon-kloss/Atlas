//! The 2D map offscreen (#115, SDD 17.4): buildings lie at their footprints
//! and height shows as shade; plates, merged blocks and buildings never
//! fight for depth; the pixel under a screen point belongs to the building
//! whose plot the camera's ground point falls in.
//!
//! Like `offscreen.rs`, it skips without an adapter unless
//! `ATLAS_REQUIRE_ADAPTER=1` is set.

mod common;

use atlas_render::{
    BatchFade, BlockInstance, BlockRole, Bloom, BuildingBatch, BuildingInstance, MapCamera,
    MapStyle, NIGHT_GROUND_SRGB, PLOT_INSET, PhysicalSize, Projection, RenderError, RenderQuality,
    RenderTarget, Renderer, RendererOptions, Shape, ThemeId, pack_rgba,
};
use glam::{DVec2, DVec3};

const W: u32 = 200;
const H: u32 = 200;
/// Far from the world origin, as in `offscreen.rs`.
const FAR: f64 = 1_000_000.0;
const PLOT: f32 = 10.0;
const RED: (u8, u8, u8) = (230, 40, 40);

fn renderer_or_skip() -> Option<Renderer> {
    match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(W, H),
        RendererOptions::default(),
    ) {
        Ok(r) => Some(r),
        Err(e @ (RenderError::NoAdapter(_) | RenderError::RequestDevice(_))) => {
            if std::env::var("ATLAS_REQUIRE_ADAPTER").as_deref() == Ok("1") {
                panic!("ATLAS_REQUIRE_ADAPTER=1 but no usable adapter: {e}");
            }
            println!("skipped: no adapter ({e})");
            None
        }
        Err(e) => panic!("renderer failed to start: {e}"),
    }
}

fn world(x: f64, y: f64) -> DVec3 {
    DVec3::new(FAR + x, FAR + y, 0.0)
}

/// The 2D camera over the local rectangle `0..size`, turned by `heading`.
fn camera_2d(size: DVec2, heading: f64) -> MapCamera {
    let mut c = MapCamera {
        heading,
        tilt: 0.7,
        projection: Projection::TopDown,
        ..MapCamera::default()
    };
    c.set_viewport(W, H);
    c.fit(world(0.0, 0.0).truncate(), world(size.x, size.y).truncate());
    c
}

fn building(x: f32, y: f32, height: f32, colour: (u8, u8, u8), shape: Shape) -> BuildingInstance {
    let c = pack_rgba(colour.0, colour.1, colour.2, 255);
    BuildingInstance {
        local_xy: [x, y],
        footprint: PLOT,
        height_a: height,
        height_b: height,
        color_a: c,
        color_b: c,
        flags: BuildingInstance::flags_for(shape, 0),
        strip: 0,
        id: 1,
    }
}

struct Shot {
    pixels: Vec<u8>,
    camera: MapCamera,
}

impl Shot {
    fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * W as usize + x) * 4;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2]]
    }

    fn at_screen(&self, p: DVec2) -> [u8; 3] {
        let (x, y) = (p.x.floor() as usize, p.y.floor() as usize);
        assert!(x < W as usize && y < H as usize, "pixel {p} off target");
        self.pixel(x, y)
    }

    /// The pixel showing local ground point `(x, y)`.
    fn at(&self, x: f64, y: f64) -> [u8; 3] {
        self.at_screen(self.camera.project(world(x, y)).unwrap())
    }
}

fn is_ground(c: [u8; 3]) -> bool {
    c.iter()
        .zip(NIGHT_GROUND_SRGB)
        .all(|(&a, b)| a.abs_diff(b) <= 2)
}

fn linear(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn shoot(
    r: &mut Renderer,
    camera: MapCamera,
    buildings: &[BuildingInstance],
    shape: Shape,
) -> Shot {
    let buffer = r.upload_instances(buildings);
    let batch = BuildingBatch {
        buffer,
        origin: world(0.0, 0.0),
        instances: 0..buildings.len() as u32,
        shape,
        fade: BatchFade::Solid,
    };
    let stats = r.render(&camera, &[batch]);
    assert_eq!(stats.skipped, None);
    let pixels = r.read_pixels().expect("read back");
    r.remove_instances(buffer);
    Shot { pixels, camera }
}

/// The linear red channel at the middle of each building's roof.
fn red_at(shot: &Shot, plots: &[(f64, f64)]) -> Vec<f64> {
    let half = f64::from(PLOT) * 0.5;
    plots
        .iter()
        .map(|&(x, y)| linear(shot.at(x + half, y + half)[0]))
        .collect()
}

/// A tall and a short building of the same colour: in Night the short one
/// is darker by `mix(0.35, 1, h / 40)`, in Blueprint the tall one by the
/// mirrored ramp; and each covers exactly its plot minus the inset on
/// screen, however tall it is.
#[test]
fn height_shows_as_shade_on_the_footprint() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip() else {
        return;
    };
    // Footprint edges are found where the ground ends: without Night's
    // bloom (#114), which glows onto the ground around the borders.
    r.set_quality(RenderQuality {
        bloom: Bloom::Off,
        ..r.requested_quality()
    });
    r.set_flat(1.0);
    let (tall, short) = (40.0f32, 4.0f32);
    let buildings = [
        building(0.0, 0.0, tall, RED, Shape::Tower),
        building(12.0, 0.0, short, RED, Shape::Tower),
    ];
    let plots = [(0.0, 0.0), (12.0, 0.0)];
    let shade = |h: f32| 0.35 + 0.65 * f64::from(h / 40.0).min(1.0);

    let camera = camera_2d(DVec2::new(22.0, 10.0), 0.0);
    let night = shoot(&mut r, camera, &buildings, Shape::Tower);
    let red = red_at(&night, &plots);
    let (want, got) = (shade(short) / shade(tall), red[1] / red[0]);
    println!(
        "night: tall {:.4} short {:.4} ratio {got:.4} (want {want:.4})",
        red[0], red[1]
    );
    assert!(
        (got / want - 1.0).abs() < 0.04,
        "night ratio {got} want {want}"
    );
    // Taller is lighter in Night.
    assert!(red[0] > red[1]);

    // Footprints: plot minus the inset on every side, for both heights.
    let inset = f64::from(PLOT * PLOT_INSET);
    for &(x0, y0) in &plots {
        let (lo, hi) = (inset, f64::from(PLOT) - inset);
        let cy = y0 + f64::from(PLOT) * 0.5;
        // Screen columns of the building's west and east edges at its middle.
        let west = night.camera.project(world(x0 + lo, cy)).unwrap();
        let east = night.camera.project(world(x0 + hi, cy)).unwrap();
        let row = west.y.floor() as usize;
        let covered: Vec<usize> = (0..W as usize)
            .filter(|&x| {
                let p = DVec2::new(x as f64 + 0.5, row as f64 + 0.5);
                let g = night.camera.ground_point(p).unwrap() - world(x0, 0.0).truncate();
                (0.0..f64::from(PLOT)).contains(&g.x) && !is_ground(night.pixel(x, row))
            })
            .collect();
        let (first, last) = (covered[0] as f64, covered[covered.len() - 1] as f64 + 1.0);
        println!(
            "plot {x0}: drawn {first}..{last}, expected {:.2}..{:.2}",
            west.x, east.x
        );
        assert!((first - west.x).abs() <= 1.0 && (last - east.x).abs() <= 1.0);
        // Ground just outside the inset on both sides.
        assert!(is_ground(night.at(x0 + lo * 0.5, cy)));
        assert!(is_ground(night.at(x0 + f64::from(PLOT) - lo * 0.5, cy)));
    }

    r.set_theme(&ThemeId::Blueprint.theme());
    assert_eq!(r.theme().style, MapStyle::Ink);
    let blueprint = shoot(&mut r, camera, &buildings, Shape::Tower);
    let red = red_at(&blueprint, &plots);
    let dark = |h: f32| 0.35 + 1.0 - shade(h);
    // The lifted fill's red channel is the same for both, so the ratio is
    // the ratio of the ramps.
    let (want, got) = (dark(tall) / dark(short), red[0] / red[1]);
    println!(
        "blueprint: tall {:.4} short {:.4} ratio {got:.4} (want {want:.4})",
        red[0], red[1]
    );
    assert!(
        (got / want - 1.0).abs() < 0.04,
        "blueprint ratio {got} want {want}"
    );
}

/// From straight above, a drum is a circle, a hall shows its ridge, a test
/// tower keeps its hatched roof and a ghost only its outline.
#[test]
fn shapes_stay_distinguishable_from_above() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip() else {
        return;
    };
    r.set_flat(1.0);
    let camera = camera_2d(DVec2::splat(f64::from(PLOT)), 0.0);
    let one = |shape: Shape, h: f32| [building(0.0, 0.0, h, RED, shape)];
    let (lo, mid) = (1.2, 5.0);

    // Drum: the roof's corners are ground, its middle and its rim are not.
    let drum = shoot(&mut r, camera, &one(Shape::Drum, 20.0), Shape::Drum);
    assert!(!is_ground(drum.at(mid, mid)));
    assert!(!is_ground(drum.at(mid, lo + 0.3)));
    assert!(is_ground(drum.at(lo + 0.3, lo + 0.3)), "drum corner");

    // Hall: the ridge along the middle is drawn as a border, brighter than
    // the roof beside it.
    let hall = shoot(&mut r, camera, &one(Shape::Hall, 20.0), Shape::Hall);
    let luma = |c: [u8; 3]| u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2]);
    let ridge = luma(hall.at(mid, mid));
    let roof = luma(hall.at(mid, 3.0));
    assert!(ridge > roof + 20, "ridge {ridge} roof {roof}");

    // Test tower: light and dark stripes on the roof.
    let mut hatched = building(0.0, 0.0, 20.0, RED, Shape::Tower);
    hatched.flags =
        BuildingInstance::flags_for(Shape::Tower, 0) | atlas_render::building_flags::HATCHED_ROOF;
    let tower = shoot(&mut r, camera, &[hatched], Shape::Tower);
    let samples: Vec<u32> = (0..24)
        .map(|i| {
            let t = 2.0 + 6.0 * f64::from(i) / 23.0;
            luma(tower.at(t, mid))
        })
        .collect();
    let (min, max) = (samples.iter().min().unwrap(), samples.iter().max().unwrap());
    assert!(*max > min + 60, "hatch {samples:?}");

    // Ghost: the ground shows through the middle, the edge is drawn.
    let ghost = shoot(&mut r, camera, &one(Shape::Ghost, 20.0), Shape::Ghost);
    assert!(is_ground(ghost.at(mid, mid)));
    let edge = (0..W as usize).any(|x| {
        let p = camera.project(world(mid, mid)).unwrap();
        !is_ground(ghost.pixel(x, p.y as usize))
    });
    assert!(edge, "ghost outline");
}

/// A plate under a merged block under a building, all at the same place:
/// in 2D and half-way through the switch, each class shows where it is on
/// top and nothing flickers through (no shared depth).
#[test]
fn classes_never_share_a_depth() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip() else {
        return;
    };
    classes_apart(&mut r, 1.0);
}

/// The same city 100,000 times larger, seen from about 2,000,000 cells:
/// the lifts still keep the classes apart, in perspective too.
#[test]
fn classes_never_share_a_depth_from_far() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip() else {
        return;
    };
    classes_apart(&mut r, 1.0e5);
}

/// Plate, block and building over the local rectangle `0..20 x 0..10`
/// times `k`.
fn classes_apart(r: &mut Renderer, k: f64) {
    let kf = k as f32;
    let (blue, green) = (pack_rgba(40, 60, 230, 255), pack_rgba(40, 220, 60, 255));
    let plate = r.upload_blocks(
        &[BlockInstance {
            local_xy: [-4.0 * kf, -4.0 * kf],
            size: [28.0 * kf, 18.0 * kf],
            height_a: 0.05,
            height_b: 0.05,
            color_a: blue,
            color_b: blue,
            id: 0,
        }],
        BlockRole::Plate,
    );
    let block = r.upload_blocks(
        &[BlockInstance {
            local_xy: [-2.0 * kf, -2.0 * kf],
            size: [24.0 * kf, 10.0 * kf],
            height_a: 2.0,
            height_b: 2.0,
            color_a: green,
            color_b: green,
            id: 0,
        }],
        BlockRole::Merged,
    );
    let mut b = building(0.0, 0.0, 30.0, RED, Shape::Tower);
    b.footprint = PLOT * kf;
    let tower = r.upload_instances(&[b]);
    let batch = |buffer, shape| BuildingBatch {
        buffer,
        origin: world(0.0, 0.0),
        instances: 0..1,
        shape,
        fade: BatchFade::Solid,
    };
    // Both draw orders: at an equal depth one of them would show the class
    // below, whichever way the rasteriser breaks the tie.
    let up = [
        batch(plate, Shape::Tower),
        batch(block, Shape::Tower),
        batch(tower, Shape::Tower),
    ];
    let down = [up[2].clone(), up[1].clone(), up[0].clone()];
    let base = camera_2d(DVec2::new(20.0 * k, 10.0 * k), 0.4);
    let perspective = MapCamera {
        projection: Projection::Perspective,
        tilt: 0.0,
        ..base
    };
    let leaning = MapCamera {
        tilt: 0.05,
        ..perspective
    };
    for (camera, flat, batches) in [
        (base, 1.0, &up),
        (base, 1.0, &down),
        (perspective, 1.0, &up),
        (perspective, 1.0, &down),
        (perspective, 0.999, &up),
        (perspective, 0.999, &down),
        (leaning, 0.99, &up),
        (leaning, 0.99, &down),
    ] {
        r.set_flat(flat);
        r.render(&camera, batches);
        let shot = Shot {
            pixels: r.read_pixels().unwrap(),
            camera,
        };
        let what = format!(
            "scale {k}, distance {:.0}, {:?} flat {flat}, building drawn {}",
            camera.distance,
            camera.projection,
            if batches[0].buffer == tower {
                "first"
            } else {
                "last"
            }
        );
        // The building's roof middle: red wins over the block and plate.
        let c = shot.at(5.0 * k, 5.0 * k);
        assert!(c[0] > c[1] && c[0] > c[2], "{what}: building {c:?}");
        // The block outside the building: green over the plate.
        let c = shot.at(16.0 * k, 1.0 * k);
        assert!(c[1] > c[0] && c[1] > c[2], "{what}: block {c:?}");
        // The plate alone: not ground.
        assert!(!is_ground(shot.at(16.0 * k, 10.0 * k)), "{what}: plate");
    }
    for id in [plate, block, tower] {
        r.remove_instances(id);
    }
}

/// Picking in 2D: for any screen point on a building, the camera's ground
/// point lies in that building's plot (the pixel there shows its colour),
/// at any heading; between plots the ground shows.
#[test]
fn ground_point_picks_the_building_under_the_cursor() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip() else {
        return;
    };
    r.set_flat(1.0);
    // A 3 x 3 grid of plots, each its own colour and height.
    let mut buildings = Vec::new();
    let mut colours = Vec::new();
    for j in 0..3u8 {
        for i in 0..3u8 {
            let colour = (40 + i * 90, 40 + j * 90, 200 - i * 30 - j * 30);
            colours.push(colour);
            buildings.push(building(
                f32::from(i) * PLOT,
                f32::from(j) * PLOT,
                f32::from(5 + 4 * (i + 3 * j)),
                colour,
                Shape::Tower,
            ));
        }
    }
    let size = DVec2::splat(3.0 * f64::from(PLOT));
    for heading in [0.0, 0.9, 3.5] {
        let camera = camera_2d(size, heading);
        let shot = shoot(&mut r, camera, &buildings, Shape::Tower);
        let mut hits = 0;
        for y in (4..H as usize).step_by(7) {
            for x in (4..W as usize).step_by(7) {
                let screen = DVec2::new(x as f64 + 0.5, y as f64 + 0.5);
                let g = camera.ground_point(screen).unwrap() - world(0.0, 0.0).truncate();
                let (i, j) = (g.x / f64::from(PLOT), g.y / f64::from(PLOT));
                if !(0.0..3.0).contains(&i) || !(0.0..3.0).contains(&j) {
                    continue;
                }
                // Well inside the building, clear of its border.
                let (fi, fj) = (i.fract(), j.fract());
                if !(0.2..0.8).contains(&fi) || !(0.2..0.8).contains(&fj) {
                    continue;
                }
                let picked = (j as usize) * 3 + i as usize;
                let c = shot.pixel(x, y);
                // The picked building is the one whose colour is nearest
                // the pixel's hue (shade only scales it).
                let nearest = (0..9)
                    .min_by(|&a, &b| {
                        hue_distance(c, colours[a]).total_cmp(&hue_distance(c, colours[b]))
                    })
                    .unwrap();
                assert_eq!(nearest, picked, "heading {heading} at {screen}: {c:?}");
                hits += 1;
            }
        }
        assert!(hits > 100, "heading {heading}: only {hits} samples");
    }
}

/// Distance between two colours after scaling each to unit length in
/// linear light, so a shade of a colour is near the colour.
fn hue_distance(a: [u8; 3], b: (u8, u8, u8)) -> f64 {
    let unit = |c: [f64; 3]| {
        let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt().max(1e-9);
        [c[0] / l, c[1] / l, c[2] / l]
    };
    let a = unit(a.map(linear));
    let b = unit([linear(b.0), linear(b.1), linear(b.2)]);
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum()
}
