//! Night and Blueprint (#108): ground colour, building edges against
//! interiors, plates, and a switch at run time, on both colour paths (an sRGB
//! view, and a target without one where the shader encodes sRGB itself).
//!
//! Like `offscreen.rs`, it skips without an adapter unless
//! `ATLAS_REQUIRE_ADAPTER=1` is set.

use atlas_render::{
    BlockInstance, BlockRole, BuildingBatch, BuildingInstance, MapCamera, PhysicalSize,
    RenderError, RenderTarget, Renderer, RendererOptions, Shape, Theme, pack_rgba,
};
mod common;

use glam::{DVec2, DVec3};

const W: u32 = 128;
const H: u32 = 128;
/// Far from the world origin, as in `offscreen.rs`.
const FAR: f64 = 1_000_000.0;
/// Plot side in cells; the building spans 1.2 to 8.8 after the inset.
const PLOT: f32 = 10.0;
const MID: f64 = 5.0;
const HEIGHT: f32 = 0.5;
/// A mid blue, sRGB.
const COLOUR: [u8; 3] = [60, 120, 200];

const TARGETS: [RenderTarget; 2] = [RenderTarget::Offscreen, RenderTarget::OffscreenNoSrgbView];

fn renderer_or_skip(target: RenderTarget) -> Option<Renderer> {
    match Renderer::new_blocking(target, PhysicalSize::new(W, H), RendererOptions::default()) {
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

fn world(x: f64, y: f64, z: f64) -> DVec3 {
    DVec3::new(FAR + x, FAR + y, z)
}

/// Straight down at the plot, which fills about half the view.
fn camera() -> MapCamera {
    let mut c = MapCamera {
        tilt: 0.0,
        ..MapCamera::default()
    };
    c.set_viewport(W, H);
    c.fit(DVec2::splat(FAR - 6.0), DVec2::splat(FAR + 16.0));
    c
}

struct Shot {
    pixels: Vec<u8>,
}

impl Shot {
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * W as usize + x) * 4;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2]]
    }

    fn at_world(&self, camera: &MapCamera, p: DVec3) -> [u8; 3] {
        let s = camera.project(p).expect("in front");
        self.at(s.x.floor() as usize, s.y.floor() as usize)
    }

    /// From the pixel showing `centre`, walks right along its row to the
    /// first pixel that differs from it by more than 6 in some channel, and
    /// returns the centre pixel and that pixel with the next three: the
    /// face border, smoothed over a pixel.
    fn centre_and_border(&self, camera: &MapCamera, centre: DVec3) -> ([u8; 3], Vec<[u8; 3]>) {
        let s = camera.project(centre).expect("in front");
        let (x0, y) = (s.x.floor() as usize, s.y.floor() as usize);
        let c = self.at(x0, y);
        for x in x0 + 1..W as usize {
            let p = self.at(x, y);
            if close(p, c, 6) {
                continue;
            }
            return (
                c,
                (x..(x + 4).min(W as usize))
                    .map(|x| self.at(x, y))
                    .collect(),
            );
        }
        panic!("no edge right of {s}");
    }
}

fn close(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= tol)
}

fn luma(c: [u8; 3]) -> u32 {
    c.iter().map(|&v| u32::from(v)).sum()
}

fn darkest(pixels: &[[u8; 3]]) -> [u8; 3] {
    *pixels.iter().min_by_key(|&&c| luma(c)).expect("pixels")
}

fn lin(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb(l: f64) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let c = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round() as u8
}

/// Blueprint's roof fill for `colour`: lifted towards white in linear light.
fn blueprint_fill(colour: [u8; 3]) -> [u8; 3] {
    let lift = f64::from(Theme::blueprint().fill_lift);
    colour.map(|c| srgb(lin(c) + (1.0 - lin(c)) * lift))
}

/// One building, a plate under it, drawn in `theme`.
struct Scene {
    batches: Vec<BuildingBatch>,
}

fn scene(r: &mut Renderer) -> Scene {
    let [cr, cg, cb] = COLOUR;
    let colour = pack_rgba(cr, cg, cb, 255);
    let building = r.upload_instances(&[BuildingInstance {
        local_xy: [0.0, 0.0],
        footprint: PLOT,
        height_a: HEIGHT,
        height_b: HEIGHT,
        color_a: colour,
        color_b: colour,
        flags: BuildingInstance::flags_for(Shape::Tower, 0),
        strip: 0,
        id: 1,
    }]);
    let plate_colour = pack_rgba(230, 159, 0, 255);
    let plate = r.upload_blocks(
        &[BlockInstance {
            local_xy: [-4.0, -4.0],
            size: [18.0, 18.0],
            height_a: 0.05,
            height_b: 0.05,
            color_a: plate_colour,
            color_b: plate_colour,
            id: 0,
        }],
        BlockRole::Plate,
    );
    let origin = world(0.0, 0.0, 0.0);
    Scene {
        batches: vec![
            BuildingBatch {
                buffer: plate,
                origin,
                instances: 0..1,
                shape: Shape::Tower,
            },
            BuildingBatch {
                buffer: building,
                origin,
                instances: 0..1,
                shape: Shape::Tower,
            },
        ],
    }
}

fn shoot(r: &mut Renderer, camera: &MapCamera, scene: &Scene) -> Shot {
    let stats = r.render(camera, &scene.batches);
    assert_eq!(stats.skipped, None);
    assert_eq!(stats.draw_calls, 3, "ground, plate, building");
    Shot {
        pixels: r.read_pixels().expect("read back"),
    }
}

#[test]
fn ground_is_the_theme_ground_on_both_colour_paths() {
    let _gpu = common::gpu_lock();
    for target in TARGETS {
        let Some(mut r) = renderer_or_skip(target.clone()) else {
            return;
        };
        let cam = camera();
        let scene = scene(&mut r);
        for theme in [Theme::night(), Theme::blueprint()] {
            r.set_theme(&theme);
            let shot = shoot(&mut r, &cam, &scene);
            // A view corner, off the plate: the ground quad. Plain clear
            // colour where nothing is drawn; both must be the token.
            for (x, y) in [(1, 1), (W as usize - 2, H as usize - 2)] {
                let c = shot.at(x, y);
                assert!(
                    close(c, theme.ground, 2),
                    "{target:?} {:?} ground at ({x}, {y}): {c:?}, want {:?}",
                    theme.id,
                    theme.ground
                );
            }
        }
    }
}

#[test]
fn blueprint_draws_ink_edges_and_flat_fills() {
    let _gpu = common::gpu_lock();
    let theme = Theme::blueprint();
    for target in TARGETS {
        let Some(mut r) = renderer_or_skip(target.clone()) else {
            return;
        };
        let cam = camera();
        let scene = scene(&mut r);
        r.set_theme(&theme);
        let shot = shoot(&mut r, &cam, &scene);
        let (centre, border) = shot.centre_and_border(&cam, world(MID, MID, HEIGHT.into()));
        let edge = darkest(&border);
        let fill = blueprint_fill(COLOUR);
        assert!(
            close(centre, fill, 3),
            "{target:?} roof interior {centre:?}, want the flat fill {fill:?}"
        );
        // Flat: another interior point has the same colour.
        let other = shot.at_world(&cam, world(3.0, 6.5, HEIGHT.into()));
        assert!(close(other, centre, 2), "{target:?} fill not flat");
        // The border pixel is ink: dark, and darker than the fill by far.
        assert!(
            luma(edge) < 200 && luma(edge) + 200 < luma(centre),
            "{target:?} roof edge {edge:?} should be ink-dark (fill {centre:?})"
        );
        // Plate: ground inside, an outline in its colour at the border.
        let inside = shot.at_world(&cam, world(-2.0, MID, 0.05));
        assert!(
            close(inside, theme.ground, 3),
            "{target:?} plate interior {inside:?} should show the ground"
        );
        let (_, border) = shot.centre_and_border(&cam, world(11.0, MID, 0.05));
        let plate_edge = *border
            .iter()
            .max_by_key(|c| i32::from(c[0]) - i32::from(c[2]))
            .expect("border");
        assert!(
            plate_edge[0] > plate_edge[2] + 60,
            "{target:?} plate outline {plate_edge:?} should be its orange"
        );
    }
}

#[test]
fn night_edges_glow_brighter_than_the_glass() {
    let _gpu = common::gpu_lock();
    for target in TARGETS {
        let Some(mut r) = renderer_or_skip(target.clone()) else {
            return;
        };
        let cam = camera();
        let scene = scene(&mut r);
        r.set_theme(&Theme::night());
        let shot = shoot(&mut r, &cam, &scene);
        let (centre, border) = shot.centre_and_border(&cam, world(MID, MID, HEIGHT.into()));
        let edge = *border.iter().max_by_key(|&&c| luma(c)).expect("border");
        assert!(
            luma(edge) > luma(centre) + 60,
            "{target:?} roof edge {edge:?} should glow over the glass {centre:?}"
        );
        // Dark glass: the body is well below the lens colour.
        assert!(
            luma(centre) * 3 < luma(COLOUR) * 2,
            "{target:?} glass {centre:?} should be darker than {COLOUR:?}"
        );
        // Blue still leads.
        assert!(centre[2] > centre[0] && centre[2] > centre[1]);
    }
}

#[test]
fn switching_theme_changes_the_next_frame_without_new_buffers() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(RenderTarget::Offscreen) else {
        return;
    };
    let cam = camera();
    let scene = scene(&mut r);
    assert_eq!(
        r.theme().id,
        atlas_render::ThemeId::Night,
        "Night by default"
    );
    let night = shoot(&mut r, &cam, &scene);
    // Only the theme changes: the same buffers and batches draw the next
    // frame.
    r.set_theme(&Theme::blueprint());
    let blue = shoot(&mut r, &cam, &scene);
    let centre = world(MID, MID, HEIGHT.into());
    assert!(close(night.at(1, 1), Theme::night().ground, 2));
    assert!(close(blue.at(1, 1), Theme::blueprint().ground, 2));
    assert!(!close(
        night.at_world(&cam, centre),
        blue.at_world(&cam, centre),
        20
    ));
    // And back: the frame is Night's again, pixel for pixel.
    r.set_theme(&Theme::night());
    let again = shoot(&mut r, &cam, &scene);
    assert!(
        night.pixels == again.pixels,
        "switching back restores Night"
    );
}
