//! The ribbon pass offscreen (#437, SDD 6, 18.5): highways drawn as strips
//! along curves in the kind's colour, arcs above the buildings in 3D and
//! flat, see-through lines in 2D, wider with the count, dashed for
//! Possible, pulses that move with the clock and become static arrows with
//! reduced motion, at most 150 a frame and two draws.
//!
//! Like `offscreen.rs`, it skips without an adapter unless
//! `ATLAS_REQUIRE_ADAPTER=1` is set.

mod common;

use atlas_core::EdgeKind;
use atlas_render::{
    Animations, MapCamera, PhysicalSize, Projection, RIBBON_MAX_DRAWS, RenderError, RenderQuality,
    RenderTarget, Renderer, RendererOptions, RibbonDetail, Theme, ThemeId,
};
use atlas_scene::ribbons::{
    ConfidenceClass, ContainerLevel, ContainerRef, Direction, MAX_CONTROLS, MAX_RIBBONS, Ribbon,
    width_for,
};
use glam::{DVec2, DVec3};

const W: u32 = 240;
const H: u32 = 160;

fn renderer_or_skip(quality: RenderQuality) -> Option<Renderer> {
    match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(W, H),
        RendererOptions {
            quality,
            ..RendererOptions::default()
        },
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

/// No MSAA or bloom: every pixel is either ribbon or ground.
const PLAIN: RenderQuality = RenderQuality::LOW;

/// A straight highway from cell (0, 0) to cell (`len`, 0).
fn ribbon(len: f32, count: u32, class: ConfidenceClass, kind: EdgeKind) -> Ribbon {
    Ribbon {
        from: ContainerRef::new(ContainerLevel::District, 0),
        to: ContainerRef::new(ContainerLevel::District, 1),
        ends: [[0.0, 0.0], [len, 0.0]],
        controls: [[0.0; 2]; MAX_CONTROLS],
        control_count: 0,
        kind,
        class,
        direction: Direction::Forward,
        count,
        width: width_for(count),
    }
}

const LEN: f32 = 200.0;

/// The 3D camera looking at the middle of the test ribbon from the south.
fn camera_3d() -> MapCamera {
    let mut c = MapCamera {
        target: DVec2::new(f64::from(LEN) / 2.0, 0.0),
        distance: 320.0,
        heading: 0.0,
        tilt: 0.9,
        ..MapCamera::default()
    };
    c.set_viewport(W, H);
    c
}

fn camera_2d() -> MapCamera {
    MapCamera {
        projection: Projection::TopDown,
        ..camera_3d()
    }
}

/// Height of the test ribbon's arc at `t` (the shader's constants).
fn arc_z(t: f64) -> f64 {
    (44.0 + 0.2 * f64::from(LEN)) * 2.0 * (t * (1.0 - t)).sqrt()
}

struct Shot {
    pixels: Vec<u8>,
}

impl Shot {
    fn at(&self, p: DVec2) -> [u8; 3] {
        let (x, y) = (p.x.floor() as usize, p.y.floor() as usize);
        assert!(x < W as usize && y < H as usize, "pixel {p} off target");
        let i = (y * W as usize + x) * 4;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2]]
    }

    fn differs(&self, other: &Shot) -> usize {
        self.pixels
            .chunks(4)
            .zip(other.pixels.chunks(4))
            .filter(|(a, b)| a != b)
            .count()
    }

    fn not_ground(&self, ground: [u8; 3]) -> usize {
        self.pixels
            .chunks(4)
            .filter(|p| p.iter().zip(ground).any(|(&a, b)| a.abs_diff(b) > 3))
            .count()
    }
}

fn draw(r: &mut Renderer, camera: &MapCamera, now_ms: f64, reduced: bool) -> (Shot, u32, u32) {
    let mut anim = Animations::new();
    anim.set_reduced_motion(reduced);
    anim.set_flat(if camera.projection == Projection::TopDown {
        1.0
    } else {
        0.0
    });
    r.apply_animations(&anim, now_ms);
    let stats = r.render(camera, &[]);
    assert_eq!(stats.skipped, None);
    let pixels = r.read_pixels().expect("read back");
    (Shot { pixels }, stats.ribbons, stats.ribbon_draw_calls)
}

fn close(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= tol)
}

#[test]
fn a_highway_arcs_above_the_ground_in_its_kind_colour() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(PLAIN) else {
        return;
    };
    let theme = Theme::night();
    let cam = camera_3d();
    r.set_ribbons(&[ribbon(LEN, 64, ConfidenceClass::Solid, EdgeKind::Imports)]);
    let (shot, ribbons, draws) = draw(&mut r, &cam, 0.0, true);
    assert_eq!((ribbons, draws), (1, 1));
    // The middle of the arc, high above the ground: the kind's colour (a
    // brighter core at Night).
    let mid = cam
        .project(DVec3::new(f64::from(LEN) / 2.0, 0.0, arc_z(0.5)))
        .unwrap();
    let c = shot.at(mid);
    let want = theme.ribbon_colour(EdgeKind::Imports);
    assert!(!close(c, theme.ground, 8), "ribbon drawn at {mid}: {c:?}");
    // Blue family: blue strongest.
    assert!(
        c[2] > c[0] && c[2] >= c[1].saturating_sub(10),
        "{c:?} vs {want:?}"
    );
    // The ground point below the arc's middle is bare.
    let below = cam
        .project(DVec3::new(f64::from(LEN) / 2.0, 0.0, 0.0))
        .unwrap();
    assert!(close(shot.at(below), theme.ground, 3), "{below}");
    // Nothing drawn without ribbons.
    r.set_ribbons(&[]);
    let (empty, ribbons, draws) = draw(&mut r, &cam, 0.0, true);
    assert_eq!((ribbons, draws), (0, 0));
    assert_eq!(empty.not_ground(theme.ground), 0);
}

#[test]
fn width_grows_with_the_count_and_likely_is_thinner() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(PLAIN) else {
        return;
    };
    let ground = Theme::night().ground;
    let cam = camera_2d();
    let mut cover = |rb: Ribbon| {
        r.set_ribbons(&[rb]);
        draw(&mut r, &cam, 0.0, true).0.not_ground(ground)
    };
    let one = cover(ribbon(LEN, 1, ConfidenceClass::Solid, EdgeKind::Calls));
    let many = cover(ribbon(LEN, 1024, ConfidenceClass::Solid, EdgeKind::Calls));
    let thin = cover(ribbon(LEN, 1024, ConfidenceClass::Thin, EdgeKind::Calls));
    assert!(one > 0, "a one-edge highway is drawn");
    assert!(many > one * 3, "1024 edges: {many} pixels, 1 edge: {one}");
    assert!(thin < many && thin > one, "{one} < {thin} < {many}");
}

#[test]
fn possible_is_dashed_and_solid_is_not() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(PLAIN) else {
        return;
    };
    let ground = Theme::night().ground;
    let cam = camera_2d();
    // Samples along the 2D line's middle.
    let mut gaps = |rb: Ribbon| {
        r.set_ribbons(&[rb]);
        let (shot, _, _) = draw(&mut r, &cam, 0.0, true);
        (10..190)
            .map(|x| {
                let p = cam.project(DVec3::new(f64::from(x), 0.0, 0.25)).unwrap();
                close(shot.at(p), ground, 3)
            })
            .filter(|&g| g)
            .count()
    };
    assert_eq!(
        gaps(ribbon(LEN, 64, ConfidenceClass::Solid, EdgeKind::Imports)),
        0
    );
    let dashed = gaps(ribbon(LEN, 64, ConfidenceClass::Dashed, EdgeKind::Imports));
    assert!((30..150).contains(&dashed), "dashed: {dashed} of 180 gaps");
    let dotted = gaps(ribbon(LEN, 64, ConfidenceClass::Solid, EdgeKind::Generates));
    assert!(dotted > dashed, "dotted {dotted} > dashed {dashed}");
}

#[test]
fn in_2d_the_line_is_flat_and_see_through() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(PLAIN) else {
        return;
    };
    let theme = Theme::night();
    let cam = camera_2d();
    r.set_ribbons(&[ribbon(LEN, 256, ConfidenceClass::Solid, EdgeKind::Loads)]);
    let (shot, _, _) = draw(&mut r, &cam, 0.0, true);
    let p = cam.project(DVec3::new(100.0, 0.0, 0.25)).unwrap();
    let c = shot.at(p);
    let full = theme.ribbon_colour(EdgeKind::Loads);
    // Between the ground and the full colour (core brightening aside):
    // green over navy, so green is lifted and stays below the full green.
    assert!(!close(c, theme.ground, 8), "{c:?}");
    assert!(c[1] < full[1], "see-through: {c:?} vs {full:?}");
    // A hundred cells off the line: ground.
    let off = cam.project(DVec3::new(100.0, 60.0, 0.0)).unwrap();
    assert!(close(shot.at(off), theme.ground, 3));
}

#[test]
fn pulses_move_with_the_clock_and_arrows_stand_still() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(PLAIN) else {
        return;
    };
    let cam = camera_2d();
    r.set_ribbons(&[ribbon(LEN, 512, ConfidenceClass::Solid, EdgeKind::Calls)]);
    let (rest, _, _) = draw(&mut r, &cam, 0.0, false);
    // Highways at rest: no pulse, no frame asked for.
    let anim = Animations::new();
    assert!(!r.needs_frame(&anim, 0.0, false));
    let (rest_later, _, _) = draw(&mut r, &cam, 700.0, false);
    assert_eq!(rest.differs(&rest_later), 0);

    r.set_ribbon_pulses(true);
    assert!(
        r.needs_frame(&anim, 0.0, false),
        "moving pulses draw every frame"
    );
    let (a, _, _) = draw(&mut r, &cam, 0.0, false);
    let (b, _, _) = draw(&mut r, &cam, 500.0, false);
    assert!(a.differs(&rest) > 0, "pulses drawn");
    assert!(a.differs(&b) > 0, "pulses move");

    // Reduced motion: static arrows, the same at any time, and idle.
    let mut still = Animations::new();
    still.set_reduced_motion(true);
    assert!(!r.needs_frame(&still, 0.0, false));
    let (x, _, _) = draw(&mut r, &cam, 0.0, true);
    let (y, _, _) = draw(&mut r, &cam, 500.0, true);
    assert_eq!(x.differs(&y), 0, "arrows do not move");
    assert!(x.differs(&rest) > 0, "arrows drawn");
    assert!(x.differs(&a) > 0, "arrows are not pulses");

    // A live focus keeps its ribbons across a system preference change.
    let mut map = atlas_render::MapRenderer::new(r);
    map.set_ribbon_pulses(true);
    assert!(map.animations().active(500.0));
    assert!(map.set_reduced_motion(true));
    assert!(!map.animations().active(500.0));
    assert!(!map.set_reduced_motion(true));
    assert!(map.set_reduced_motion(false));
    assert!(map.animations().active(500.0));
    map.set_ribbon_pulses(false);
    assert!(!map.animations().active(500.0));
}

#[test]
fn at_most_150_ribbons_in_two_draws() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(PLAIN) else {
        return;
    };
    let cam = camera_3d();
    let set: Vec<Ribbon> = (0..400u32)
        .map(|i| {
            let class = if i % 4 == 0 {
                ConfidenceClass::Dashed
            } else {
                ConfidenceClass::Solid
            };
            let mut rb = ribbon(LEN, 1000 - i, class, EdgeKind::Imports);
            rb.ends[1][1] = i as f32;
            rb
        })
        .collect();
    r.set_ribbons(&set);
    assert_eq!(r.ribbon_count(), MAX_RIBBONS as u32);
    let (_, ribbons, draws) = draw(&mut r, &cam, 0.0, true);
    assert_eq!(ribbons, MAX_RIBBONS as u32);
    assert_eq!(draws, RIBBON_MAX_DRAWS);
    // The draws are kept back from selection while ribbons are held only.
    let with = r.reserved_draw_calls();
    r.set_ribbons(&[]);
    assert_eq!(r.reserved_draw_calls(), with - RIBBON_MAX_DRAWS);
    assert_eq!(r.ribbon_draw_reserve(), 0);
}

/// Steps the renderer's governor down with slow frames until the ribbon
/// detail is `want`, with motion on, so pulses would move.
fn step_ribbons_to(r: &mut Renderer, want: RibbonDetail, now: &mut f64) {
    r.apply_animations(&Animations::new(), *now);
    while r.governor().ribbon_detail() > want {
        *now += 25.0;
        r.note_frame(*now, 25.0);
    }
    assert_eq!(r.governor().ribbon_detail(), want);
}

#[test]
fn arrows_show_at_every_ribbon_detail() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(PLAIN) else {
        return;
    };
    let cam = camera_2d();
    r.set_ribbons(&[ribbon(LEN, 512, ConfidenceClass::Solid, EdgeKind::Calls)]);
    let mut now = 0.0;
    // Without pulses: full, then (Calm skipped, it would change nothing)
    // straight to Thin.
    let (plain_full, _, _) = draw(&mut r, &cam, 0.0, true);
    step_ribbons_to(&mut r, RibbonDetail::Thin, &mut now);
    let (plain_thin, _, _) = draw(&mut r, &cam, 0.0, true);
    // Turning pulses on starts at full detail again (a new focus).
    r.set_ribbon_pulses(true);
    assert_eq!(r.governor().ribbon_detail(), RibbonDetail::Full);
    for detail in [RibbonDetail::Full, RibbonDetail::Calm, RibbonDetail::Thin] {
        step_ribbons_to(&mut r, detail, &mut now);
        let plain = if detail == RibbonDetail::Thin {
            &plain_thin
        } else {
            &plain_full
        };
        // Reduced motion: arrows, standing still.
        let (a, _, _) = draw(&mut r, &cam, 0.0, true);
        let (b, _, _) = draw(&mut r, &cam, 900.0, true);
        assert!(a.differs(plain) > 0, "{detail:?}: arrows drawn");
        assert_eq!(a.differs(&b), 0, "{detail:?}: arrows stand still");
        // With motion, pulses move only at full detail; below it they are
        // the same static arrows and ask for no frames.
        let (c, _, _) = draw(&mut r, &cam, 0.0, false);
        let (d, _, _) = draw(&mut r, &cam, 900.0, false);
        let mut anim = Animations::new();
        if detail == RibbonDetail::Full {
            assert!(c.differs(&d) > 0, "pulses move");
            assert!(r.pulses_move(&anim));
        } else {
            assert_eq!(c.differs(&a), 0, "{detail:?}: arrows, as reduced motion");
            assert_eq!(c.differs(&d), 0);
            assert!(!r.pulses_move(&anim));
        }
        anim.set_reduced_motion(true);
        assert!(!r.pulses_move(&anim));
    }
}

#[test]
fn the_governor_takes_ribbons_down_first() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(RenderQuality::HIGH) else {
        return;
    };
    r.set_ribbons(&[ribbon(LEN, 64, ConfidenceClass::Solid, EdgeKind::Imports)]);
    r.set_ribbon_pulses(true);
    let start = r.quality();
    let mut now = 0.0;
    let mut events = Vec::new();
    for _ in 0..(40 * 12) {
        now += 25.0;
        events.extend(r.note_frame(now, 25.0));
    }
    use atlas_render::GovernorEvent as E;
    assert_eq!(
        events[..2],
        [
            E::Ribbons(RibbonDetail::Calm),
            E::Ribbons(RibbonDetail::Thin)
        ]
    );
    assert!(matches!(events[2], E::StepDown(_)), "{events:?}");
    assert_eq!(r.governor().ribbon_detail(), RibbonDetail::Thin);
    assert!(r.quality() != start);
    // Thin: half the ribbons, no pulses moving.
    let anim = Animations::new();
    assert!(!r.pulses_move(&anim));
    assert_eq!(r.ribbons_drawn(), 1);
}

#[test]
fn both_themes_and_quality_rungs_draw_ribbons() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(RenderQuality::HIGH) else {
        return;
    };
    let cam = camera_3d();
    r.set_ribbons(&[ribbon(LEN, 128, ConfidenceClass::Solid, EdgeKind::Inherits)]);
    for id in ThemeId::ALL {
        let theme = id.theme();
        r.set_theme(&theme);
        for q in [
            RenderQuality::HIGH,
            RenderQuality::LOW,
            RenderQuality {
                bloom: atlas_render::Bloom::Off,
                ..RenderQuality::HIGH
            },
        ] {
            r.set_quality(q);
            let (shot, ribbons, _) = draw(&mut r, &cam, 0.0, true);
            assert_eq!(ribbons, 1);
            assert!(
                shot.not_ground(theme.ground) > 100,
                "{id:?} {q:?}: ribbon pixels"
            );
        }
    }
}
