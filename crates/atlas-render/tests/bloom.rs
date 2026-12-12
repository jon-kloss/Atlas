//! Night's bloom and the quality governor in the renderer (#114), offscreen
//! on whatever adapter exists (Mesa lavapipe in CI). Without an adapter
//! each test prints "skipped" and passes, unless `ATLAS_REQUIRE_ADAPTER=1`.
//! The governor's own rules are unit tests in `src/governor.rs`.

use std::sync::{Arc, Mutex};

use atlas_render::{
    AntiAliasing, BatchFade, Bloom, BuildingBatch, BuildingInstance, GovernorEvent, MapCamera,
    PhysicalSize, QualityLevel, RenderError, RenderQuality, RenderTarget, Renderer,
    RendererOptions, Shape, Theme, pack_rgba,
};
use glam::{DVec2, DVec3};
mod common;

const W: u32 = 128;
const H: u32 = 96;
const FAR: f64 = 1_000_000.0;

fn renderer_or_skip(quality: RenderQuality) -> Option<Renderer> {
    let options = RendererOptions {
        quality,
        ..RendererOptions::default()
    };
    match Renderer::new_blocking(RenderTarget::Offscreen, PhysicalSize::new(W, H), options) {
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

/// Skips (with a note) when the adapter cannot draw bloom: no HDR.
fn bloom_renderer() -> Option<Renderer> {
    let r = renderer_or_skip(RenderQuality::HIGH)?;
    if r.quality().bloom != Bloom::Full {
        println!("skipped: adapter draws {:?}", r.quality());
        return None;
    }
    Some(r)
}

fn world(x: f64, y: f64, z: f64) -> DVec3 {
    DVec3::new(FAR + x, FAR + y, z)
}

/// Straight down on a `side`-cell square with `margin` around it.
fn top_camera(side: f64, margin: f64) -> MapCamera {
    let mut c = MapCamera {
        tilt: 0.0,
        ..MapCamera::default()
    };
    c.set_viewport(W, H);
    c.fit(
        DVec2::splat(FAR - margin),
        DVec2::splat(FAR + side + margin),
    );
    c
}

/// One low tower on a `side`-cell plot: from above, its roof's glowing
/// border is a ring of the full lens colour around a dark glass roof.
fn tower(r: &mut Renderer, side: f32, colour: [u8; 3]) -> BuildingBatch {
    let c = pack_rgba(colour[0], colour[1], colour[2], 255);
    let buffer = r.upload_instances(&[BuildingInstance {
        local_xy: [0.0, 0.0],
        footprint: side,
        height_a: 0.05,
        height_b: 0.05,
        color_a: c,
        color_b: c,
        flags: 0,
        strip: 0,
        id: 0,
    }]);
    BuildingBatch {
        buffer,
        origin: world(0.0, 0.0, 0.0),
        instances: 0..1,
        shape: Shape::Tower,
        fade: BatchFade::Solid,
    }
}

fn sum(c: &[u8]) -> u32 {
    c[..3].iter().map(|&v| u32::from(v)).sum()
}

fn shoot(r: &mut Renderer, batch: &BuildingBatch) -> Vec<u8> {
    let stats = r.render(&top_camera(10.0, 8.0), std::slice::from_ref(batch));
    assert_eq!(stats.skipped, None);
    r.read_pixels().unwrap()
}

fn with_bloom(r: &Renderer, bloom: Bloom) -> RenderQuality {
    RenderQuality {
        bloom,
        ..r.requested_quality()
    }
}

/// Acceptance: bright emitting pixels (the roof's glowing border) brighten
/// the ground around them with bloom on, and not with it off; ground far
/// from the building is untouched either way.
#[test]
fn glowing_edges_brighten_the_ground_around_them() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = bloom_renderer() else {
        return;
    };
    let ground = Theme::night().ground;
    let batch = tower(&mut r, 10.0, [240, 160, 40]);
    let mut shots = Vec::new();
    for bloom in [Bloom::Off, Bloom::Half, Bloom::Full] {
        r.set_quality(with_bloom(&r, bloom));
        shots.push(shoot(&mut r, &batch));
    }
    let off = &shots[0];
    let g = sum(&ground);
    let is_ground = |c: &[u8]| c[..3].iter().zip(ground).all(|(&a, b)| a.abs_diff(b) <= 2);
    // Ground pixels in the image without bloom.
    let ground_px: Vec<usize> = off
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, c)| is_ground(c.as_slice()))
        .map(|(i, _)| i)
        .collect();
    assert!(ground_px.len() > (W * H / 3) as usize, "too little ground");
    for (bloom, on) in [(Bloom::Half, &shots[1]), (Bloom::Full, &shots[2])] {
        let lit = ground_px
            .iter()
            .filter(|&&i| sum(&on[i * 4..i * 4 + 4]) > g + 3)
            .count();
        let brightest = ground_px
            .iter()
            .map(|&i| sum(&on[i * 4..i * 4 + 4]) - g.min(sum(&on[i * 4..i * 4 + 4])))
            .max()
            .unwrap();
        println!("{bloom:?}: {lit} ground pixels brightened, up to +{brightest}");
        assert!(lit >= 40, "{bloom:?}: only {lit} ground pixels brightened");
        // Never darker than the ground, and the corners stay ground.
        for &i in &ground_px {
            assert!(sum(&on[i * 4..i * 4 + 4]) + 2 >= g);
        }
        for (x, y) in [(0, 0), (W - 1, 0), (0, H - 1), (W - 1, H - 1)] {
            let i = ((y * W + x) * 4) as usize;
            assert!(is_ground(&on[i..i + 4]), "{bloom:?} corner {x},{y}");
        }
    }
    // A dark building that does not reach the threshold blooms nowhere.
    let dim = tower(&mut r, 10.0, [30, 20, 10]);
    r.set_quality(with_bloom(&r, Bloom::Off));
    let dim_off = shoot(&mut r, &dim);
    r.set_quality(with_bloom(&r, Bloom::Full));
    let dim_on = shoot(&mut r, &dim);
    let d = dim_off
        .iter()
        .zip(&dim_on)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(d <= 1, "below the threshold, bloom changed a pixel by {d}");
}

/// Blueprint has no bloom, nor does the setting off: the image is the
/// bloom-off image exactly and no bloom draw is made.
#[test]
fn no_bloom_in_blueprint_or_with_the_setting_off() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = bloom_renderer() else {
        return;
    };
    let batch = tower(&mut r, 10.0, [240, 160, 40]);
    for theme in [Theme::night(), Theme::blueprint()] {
        r.set_theme(&theme);
        r.set_quality(with_bloom(&r, Bloom::Off));
        let off = shoot(&mut r, &batch);
        assert_eq!(r.bloom_draw_calls(), 0);
        r.set_quality(RenderQuality::HIGH);
        let on = shoot(&mut r, &batch);
        let night = theme.id == Theme::night().id;
        assert_eq!(r.bloom_drawn(), night);
        assert_eq!(on == off, !night, "{:?}", theme.id);
        // Blueprint keeps no bloom chain and its ladder skips the bloom
        // rungs, which would change nothing there.
        let (bloom, top) = if night {
            (Bloom::Full, QualityLevel::Full)
        } else {
            (Bloom::Off, QualityLevel::NoBloom)
        };
        assert_eq!(r.quality().bloom, bloom);
        assert_eq!(r.quality_level(), top);
        assert_eq!(r.governor().range().0, top);
    }
    // In Blueprint the first slow step drops MSAA at once.
    r.set_theme(&Theme::blueprint());
    let mut now = 0.0;
    let mut events = Vec::new();
    for _ in 0..80 {
        now += 50.0;
        events.extend(r.note_frame(now, 50.0));
    }
    assert_eq!(events, [GovernorEvent::StepDown(QualityLevel::NoAa)]);
    // Back in Night the governor keeps its step: no bloom, no MSAA.
    r.set_theme(&Theme::night());
    assert_eq!(r.quality_level(), QualityLevel::NoAa);
    // From the top of Blueprint's ladder, Night returns to full.
    r.set_quality(RenderQuality::HIGH);
    r.set_theme(&Theme::blueprint());
    r.set_theme(&Theme::night());
    assert_eq!(r.quality(), RenderQuality::HIGH);
}

/// Draw calls: full bloom 9, half 5, counted in `FrameStats` and in the
/// draws reserved from selection, so the total stays within the caps.
#[test]
fn bloom_draws_are_counted_and_reserved() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = bloom_renderer() else {
        return;
    };
    let batch = tower(&mut r, 10.0, [240, 160, 40]);
    for (bloom, draws) in [(Bloom::Full, 9), (Bloom::Half, 5), (Bloom::Off, 0)] {
        for theme in [Theme::night(), Theme::blueprint()] {
            r.set_theme(&theme);
            r.set_quality(with_bloom(&r, bloom));
            let want = if theme.id == Theme::night().id {
                draws
            } else {
                0
            };
            assert!(want <= bloom.draw_calls());
            assert_eq!(r.bloom_draw_calls(), want);
            assert_eq!(r.post_draw_calls(), 1 + want);
            // The tone map, bloom and the draws kept for a pick (#109).
            assert_eq!(
                r.reserved_draw_calls(),
                1 + want + atlas_render::PICK_MAX_DRAWS
            );
            let stats = r.render(&top_camera(10.0, 8.0), std::slice::from_ref(&batch));
            assert_eq!(stats.bloom_draw_calls, want);
            assert_eq!(stats.post_draw_calls, 1 + want);
            // Ground, the tower, the tone map and the bloom passes.
            assert_eq!(stats.draw_calls, 2 + 1 + want);
        }
    }
}

/// Without HDR (#113's fallback) bloom is unavailable: the ladder starts at
/// `NoBloom`, and the governor never turns bloom on.
#[test]
fn without_hdr_the_ladder_starts_at_no_bloom() {
    let _gpu = common::gpu_lock();
    let no_hdr = RenderQuality {
        hdr: false,
        ..RenderQuality::HIGH
    };
    let Some(mut r) = renderer_or_skip(no_hdr) else {
        return;
    };
    assert_eq!(r.quality().bloom, Bloom::Off);
    assert_eq!(r.bloom_draw_calls(), 0);
    let msaa = r.quality().aa == AntiAliasing::Msaa4;
    let top = if msaa {
        QualityLevel::NoBloom
    } else {
        QualityLevel::NoAa
    };
    assert_eq!(r.quality_level(), top);
    assert_eq!(r.governor().range(), (top, QualityLevel::NoAa));
    // The same from the setting: bloom off.
    let Some(mut r2) = bloom_renderer() else {
        return;
    };
    r2.set_quality(with_bloom(&r2, Bloom::Off));
    assert_eq!(r2.quality_level(), QualityLevel::NoBloom);
    // Slow frames, then a long fast spell: never back to bloom.
    let mut now = 0.0;
    for (fps, secs) in [(20.0, 6.0), (60.0, 120.0)] {
        for _ in 0..(fps * secs) as usize {
            now += 1000.0 / fps;
            r.note_frame(now, 1000.0 / fps);
            r2.note_frame(now, 1000.0 / fps);
        }
    }
    assert_eq!(r.quality().bloom, Bloom::Off);
    assert_eq!(r2.quality().bloom, Bloom::Off);
    assert_eq!(r2.quality_level(), QualityLevel::NoBloom);
}

/// The governor in the renderer: slow frames step the quality drawn down
/// the ladder, each step is drawn and reported to the listener, and fast
/// frames bring it back.
#[test]
fn slow_frames_step_the_quality_down_and_fast_ones_back_up() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = bloom_renderer() else {
        return;
    };
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&heard);
    r.on_quality_change(Box::new(move |l| sink.lock().unwrap().push(l)));
    let batch = tower(&mut r, 10.0, [240, 160, 40]);
    let mut now = 0.0;
    let mut events = Vec::new();
    let frame = |r: &mut Renderer, now: &mut f64, fps: f64, events: &mut Vec<_>| {
        *now += 1000.0 / fps;
        events.extend(r.note_frame(*now, 1000.0 / fps));
        // Every rung draws.
        let stats = r.render(&top_camera(10.0, 8.0), std::slice::from_ref(&batch));
        assert_eq!(stats.skipped, None);
        assert_eq!(stats.bloom_draw_calls, r.quality().bloom.draw_calls());
    };
    for _ in 0..(20.0 * 20.0) as usize {
        frame(&mut r, &mut now, 20.0, &mut events);
    }
    use QualityLevel::*;
    assert_eq!(
        events,
        [
            GovernorEvent::StepDown(BloomHalf),
            GovernorEvent::StepDown(NoBloom),
            GovernorEvent::StepDown(NoAa),
            GovernorEvent::ProposeLowPower,
        ]
    );
    assert_eq!(*heard.lock().unwrap(), [BloomHalf, NoBloom, NoAa]);
    assert_eq!(r.quality_level(), NoAa);
    assert_eq!(
        r.quality(),
        RenderQuality {
            aa: AntiAliasing::Off,
            hdr: true,
            bloom: Bloom::Off
        }
    );
    // The request is unchanged: the governor caps it, never rewrites it.
    assert_eq!(r.requested_quality(), RenderQuality::HIGH);
    // 60 frames per second for two minutes: back to the top, one rung at a
    // time.
    events.clear();
    for _ in 0..60 * 120 {
        frame(&mut r, &mut now, 60.0, &mut events);
    }
    assert_eq!(
        events,
        [
            GovernorEvent::StepUp(NoBloom),
            GovernorEvent::StepUp(BloomHalf),
            GovernorEvent::StepUp(Full),
        ]
    );
    assert_eq!(r.quality(), RenderQuality::HIGH);
}

/// The bloom chain is made again on every resize, at every size, and a
/// resize starts the governor's grace period again.
#[test]
fn resize_recreates_the_bloom_chain() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = bloom_renderer() else {
        return;
    };
    let batch = tower(&mut r, 10.0, [240, 160, 40]);
    for bloom in [Bloom::Full, Bloom::Half] {
        r.set_quality(with_bloom(&r, bloom));
        for (w, h) in [(W / 2, H + 9), (1, 1), (3, 2), (W, H), (33, 17)] {
            r.resize(PhysicalSize::new(w, h));
            let mut camera = top_camera(10.0, 8.0);
            camera.set_viewport(w, h);
            let stats = r.render(&camera, std::slice::from_ref(&batch));
            assert_eq!(stats.skipped, None, "{w}x{h}");
            assert_eq!(stats.bloom_draw_calls, bloom.draw_calls());
            assert_eq!(r.read_pixels().unwrap().len(), (w * h * 4) as usize);
        }
    }
    // After a resize, slow frames inside the grace period do not count.
    r.set_quality(RenderQuality::HIGH);
    let mut now = 0.0;
    for _ in 0..200 {
        now += 16.0;
        r.note_frame(now, 16.0);
    }
    r.resize(PhysicalSize::new(W / 2, H / 2));
    for _ in 0..atlas_render::governor::GRACE_FRAMES {
        now += 3000.0;
        assert_eq!(r.note_frame(now, 3000.0), None);
    }
    assert_eq!(r.quality_level(), QualityLevel::Full);
}
