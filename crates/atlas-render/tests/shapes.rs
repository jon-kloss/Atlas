//! Renders one building of each shape offscreen and checks marker pixels
//! (#104): the drum is round, the hall has a ridge, tiles and slabs are
//! flat, a slab is a plank, a ghost shows the ground through its faces, and a
//! test tower's roof alternates light and dark.
//!
//! Like `offscreen.rs`, it skips without an adapter unless
//! `ATLAS_REQUIRE_ADAPTER=1` is set.

use atlas_render::{
    BatchFade, BuildingBatch, BuildingInstance, MapCamera, NIGHT_GROUND_SRGB, PhysicalSize,
    RenderError, RenderTarget, Renderer, RendererOptions, Shape, pack_rgba,
};
mod common;

use glam::{DVec2, DVec3};

const W: u32 = 160;
const H: u32 = 160;
/// Far from the world origin, as in `offscreen.rs`.
const FAR: f64 = 1_000_000.0;
/// Plot side in cells. Inset by 12% on each side, the building spans
/// 1.2 to 8.8 in both x and y.
const PLOT: f32 = 10.0;
const LO: f64 = 1.2;
const HI: f64 = 8.8;
const MID: f64 = 5.0;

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

fn is_ground(c: [u8; 3]) -> bool {
    c.iter()
        .zip(NIGHT_GROUND_SRGB)
        .all(|(&a, b)| a.abs_diff(b) <= 2)
}

/// Plot-local point to world.
fn world(x: f64, y: f64, z: f64) -> DVec3 {
    DVec3::new(FAR + x, FAR + y, z)
}

/// A camera looking straight down at the plot, which fills most of the view.
fn plan_camera() -> MapCamera {
    let mut c = MapCamera {
        tilt: 0.0,
        ..MapCamera::default()
    };
    c.set_viewport(W, H);
    c.fit(DVec2::splat(FAR), DVec2::splat(FAR + f64::from(PLOT)));
    c
}

/// A camera from the south, tilted well over, looking at the plot.
fn oblique_camera() -> MapCamera {
    let mut c = plan_camera();
    c.tilt = 60f64.to_radians();
    c.distance *= 1.5;
    c
}

struct Shot {
    pixels: Vec<u8>,
    camera: MapCamera,
}

impl Shot {
    fn at_pixel(&self, p: DVec2) -> [u8; 3] {
        let (x, y) = (p.x.floor() as usize, p.y.floor() as usize);
        assert!(x < W as usize && y < H as usize, "pixel {p} off target");
        let i = (y * W as usize + x) * 4;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2]]
    }

    /// The pixel showing plot-local point `(x, y, z)`.
    fn at(&self, x: f64, y: f64, z: f64) -> [u8; 3] {
        let p = self.camera.project(world(x, y, z)).expect("in front");
        self.at_pixel(p)
    }
}

/// Draws one building of `shape`, `height` tall, and reads the target back.
fn shoot(r: &mut Renderer, shape: Shape, height: f32, camera: MapCamera) -> Shot {
    let colour = pack_rgba(230, 40, 40, 255);
    let instance = BuildingInstance {
        local_xy: [0.0, 0.0],
        footprint: PLOT,
        height_a: height,
        height_b: height,
        color_a: colour,
        color_b: colour,
        flags: BuildingInstance::flags_for(shape, 0),
        strip: 0,
        id: 1,
    };
    let buffer = r.upload_instances(&[instance]);
    let batch = BuildingBatch {
        buffer,
        origin: world(0.0, 0.0, 0.0),
        instances: 0..1,
        shape,
        fade: BatchFade::Solid,
    };
    let stats = r.render(&camera, &[batch]);
    assert_eq!(stats.skipped, None);
    assert_eq!(
        (stats.instances, stats.draw_calls - stats.post_draw_calls),
        (1, 2),
        "{shape:?}"
    );
    let pixels = r.read_pixels().expect("read back");
    r.remove_instances(buffer);
    Shot { pixels, camera }
}

fn luma(c: [u8; 3]) -> i32 {
    i32::from(c[0]) + i32::from(c[1]) + i32::from(c[2])
}

#[test]
fn each_shape_draws_its_own_mesh() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip() else {
        return;
    };
    let plan = plan_camera();
    let h = 3.0;

    // A plain tower: solid over its whole footprint, one colour on its roof.
    let tower = shoot(&mut r, Shape::Tower, h, plan);
    let corner = tower.at(LO + 0.3, LO + 0.3, h.into());
    assert!(!is_ground(corner), "tower corner {corner:?}");
    let (s, n) = (tower.at(MID, 3.0, h.into()), tower.at(MID, 7.0, h.into()));
    assert!(
        (luma(s) - luma(n)).abs() < 12,
        "flat roof is even: {s:?} {n:?}"
    );
    let row: Vec<i32> = (0..40)
        .map(|i| luma(tower.at(LO + 0.2 + 7.2 * f64::from(i) / 39.0, 4.0, h.into())))
        .collect();
    let spread = row.iter().max().unwrap() - row.iter().min().unwrap();
    assert!(spread < 12, "plain roof does not alternate: {row:?}");

    // Drum: round, so the footprint's corner shows the ground; its middle
    // does not.
    let drum = shoot(&mut r, Shape::Drum, h, plan);
    let c = drum.at(LO + 0.3, LO + 0.3, h.into());
    assert!(is_ground(c), "drum corner should be ground, got {c:?}");
    let c = drum.at(MID, MID, h.into());
    assert!(!is_ground(c), "drum middle {c:?}");
    for (x, y) in [
        (LO + 0.3, MID),
        (HI - 0.3, MID),
        (MID, LO + 0.3),
        (MID, HI - 0.3),
    ] {
        let c = drum.at(x, y, h.into());
        assert!(!is_ground(c), "drum edge middle ({x}, {y}): {c:?}");
    }

    // Hall: two roof slopes meet at a ridge, so the north slope (towards
    // the light) is clearly brighter than the south one.
    let hall = shoot(&mut r, Shape::Hall, h, plan);
    let (s, n) = (hall.at(MID, 3.0, h.into()), hall.at(MID, 7.0, h.into()));
    println!("hall south slope {s:?}, north slope {n:?}");
    assert!(
        luma(n) - luma(s) > 30,
        "hall slopes should differ: south {s:?}, north {n:?}"
    );

    // Test tower: the roof alternates dark and light stripes.
    let test = shoot(&mut r, Shape::TestTower, h, plan);
    let row: Vec<i32> = (0..80)
        .map(|i| luma(test.at(LO + 0.2 + 7.2 * f64::from(i) / 79.0, 4.0, h.into())))
        .collect();
    let (lo, hi) = (*row.iter().min().unwrap(), *row.iter().max().unwrap());
    // Relative: Night's dark glass compresses the range (#108).
    assert!(
        hi - lo > 50 && hi * 2 > lo * 3,
        "hatched roof should alternate: {row:?}"
    );
    let mid = (lo + hi) / 2;
    let flips = row
        .windows(2)
        .filter(|w| (w[0] > mid) != (w[1] > mid))
        .count();
    assert!(
        flips >= 8,
        "expected several stripes, {flips} flips: {row:?}"
    );

    // Ghost: edges only. The middle of the roof shows the ground; most of
    // the footprint does too; the outline is drawn.
    let ghost = shoot(&mut r, Shape::Ghost, h, plan);
    let c = ghost.at(MID, MID, h.into());
    assert!(is_ground(c), "ghost middle should be ground, got {c:?}");
    let mut inside = 0;
    let mut ground = 0;
    for i in 1..20 {
        for j in 1..20 {
            let (x, y) = (
                LO + 7.6 * f64::from(i) / 20.0,
                LO + 7.6 * f64::from(j) / 20.0,
            );
            inside += 1;
            ground += usize::from(is_ground(ghost.at(x, y, h.into())));
        }
    }
    assert!(
        ground * 10 >= inside * 8,
        "ghost interior {ground}/{inside} ground"
    );
    let edge = ghost.camera.project(world(LO, MID, h.into())).unwrap();
    let drawn = (-2..=2)
        .flat_map(|dx| (-2..=2).map(move |dy| DVec2::new(f64::from(dx), f64::from(dy))))
        .any(|d| !is_ground(ghost.at_pixel(edge + d)));
    assert!(drawn, "ghost outline near {edge}");

    // Slab: a plank 60% deep, so the south strip of its footprint is ground
    // while a tile there is solid.
    let half = 0.5;
    let slab = shoot(&mut r, Shape::Slab, half, plan);
    let tile = shoot(&mut r, Shape::Tile, half, plan);
    let (sc, tc) = (
        slab.at(MID, LO + 0.4, half.into()),
        tile.at(MID, LO + 0.4, half.into()),
    );
    assert!(
        is_ground(sc),
        "slab south strip should be ground, got {sc:?}"
    );
    assert!(!is_ground(tc), "tile fills its square, got {tc:?}");
    let c = slab.at(MID, MID, half.into());
    assert!(!is_ground(c), "slab middle {c:?}");
}

#[test]
fn tiles_and_slabs_are_flat() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip() else {
        return;
    };
    let cam = oblique_camera();
    // Seen from the south, a point above the north edge is hidden by a tall
    // tower but open sky over ground for a half-unit tile or slab.
    let tower = shoot(&mut r, Shape::Tower, 8.0, cam);
    let c = tower.at(MID, HI, 3.0);
    assert!(!is_ground(c), "a tall tower hides the point: {c:?}");
    for shape in [Shape::Tile, Shape::Slab] {
        let flat = shoot(&mut r, shape, 0.5, cam);
        let c = flat.at(MID, HI, 3.0);
        assert!(is_ground(c), "{shape:?} should be flat, got {c:?}");
        let c = flat.at(MID, MID, 0.5);
        assert!(!is_ground(c), "{shape:?} top visible: {c:?}");
    }
}
