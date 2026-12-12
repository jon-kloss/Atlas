//! Text and the frame caps (#110, decision 0004): with a realistic label
//! load (60 labels of 24 characters in both fonts) the scene plus text stays
//! within 200 draw calls over a camera sweep of the 1,000,000-building city,
//! because selection gets the draws the text pass leaves. Glyphs are not
//! building instances. Retained text does not keep an idle map drawing.
//!
//! Skips without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`.

mod common;

use atlas_render::synthetic::synthetic_scene;
use atlas_render::{
    FontFace, MapCamera, MapRenderer, PhysicalSize, RenderError, RenderTarget, Renderer,
    RendererOptions, TextAlign, TextAnchor, TextItem,
};
use atlas_scene::Caps;
use glam::{DVec2, DVec3};

fn renderer_or_skip() -> Option<Renderer> {
    match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(256, 144),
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

fn labels(centre: DVec2) -> Vec<TextItem> {
    (0..60)
        .map(|i| {
            let text = format!("src/module_{i:02}/file.rs...");
            let mut item = TextItem::new(
                text,
                TextAnchor::World(DVec3::new(
                    centre.x + f64::from(i % 10) * 40.0 - 200.0,
                    centre.y + f64::from(i / 10) * 40.0 - 120.0,
                    0.0,
                )),
                14.0,
            );
            item.face = if i % 2 == 0 {
                FontFace::Mono
            } else {
                FontFace::Sans
            };
            item.align = TextAlign::Center;
            item
        })
        .collect()
}

#[test]
fn scene_plus_text_stays_within_200_draws() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let built = synthetic_scene(1_000_000, atlas_layout::SyntheticParams::default().seed);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let (w, h) = (f64::from(built.extent.0), f64::from(built.extent.1));
    let centre = DVec2::new(w * 0.5, -h * 0.5);
    map.draw_text(&labels(centre));
    let caps = Caps::default();
    let mut max_draws = 0;
    let steps = 60;
    for i in 0..=steps {
        let t = f64::from(i) / f64::from(steps);
        let mut camera = MapCamera {
            target: centre + DVec2::new(w * 0.2 * t, -h * 0.1 * t),
            distance: 9_000.0 * (5.0f64 / 9_000.0).powf(t),
            heading: f64::from(i) * 0.1,
            tilt: (0.2 + 0.9 * t).min(70f64.to_radians()),
            ..MapCamera::default()
        };
        camera.set_viewport(2560, 1440);
        let frame = map.frame(&camera, 0.0);
        let stats = frame.render;
        assert_eq!(stats.skipped, None);
        assert_eq!(stats.text_draw_calls, 2, "pose {i}: one draw per font");
        assert!(
            stats.draw_calls <= caps.draw_calls,
            "pose {i}: {} draws",
            stats.draw_calls
        );
        assert!(
            frame.selection.draw_calls + stats.post_draw_calls <= caps.draw_calls - 2,
            "pose {i}: selection left no room for text"
        );
        assert_eq!(
            stats.draw_calls,
            frame.selection.draw_calls + stats.text_draw_calls + stats.post_draw_calls,
            "pose {i}"
        );
        assert!(stats.instances <= caps.instances, "pose {i}");
        assert_eq!(stats.glyphs, 1440, "pose {i}");
        max_draws = max_draws.max(stats.draw_calls);
    }
    println!("max draws over the sweep, text included: {max_draws}");

    // The sweep stays well under 200 with this city, so tighten the cap
    // until selection runs into it: scene plus text still fits. Selection
    // gets 9 draws whatever the text, post (bloom, #114) and pick (#109)
    // passes keep back.
    let tight = Caps {
        draw_calls: 9 + map.renderer().reserved_draw_calls(),
        ..caps
    };
    map.set_caps(tight);
    let mut hit = 0;
    for distance in [9_000.0, 3_000.0, 1_000.0, 300.0] {
        let mut camera = MapCamera {
            target: centre,
            distance,
            tilt: 0.6,
            ..MapCamera::default()
        };
        camera.set_viewport(2560, 1440);
        let stats = map.frame(&camera, 0.0).render;
        assert!(
            stats.draw_calls <= tight.draw_calls,
            "{distance}: {stats:?}"
        );
        println!("{distance}: {} draws", stats.draw_calls);
        if stats.draw_calls + atlas_render::PICK_MAX_DRAWS + 2 >= tight.draw_calls {
            hit += 1;
        }
    }
    assert!(hit > 0, "no pose came near the tightened cap");
}

#[test]
fn retained_text_does_not_keep_an_idle_map_drawing() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let mut map = MapRenderer::new(renderer);
    let mut camera = MapCamera::default();
    camera.set_viewport(256, 144);
    map.draw_text(&labels(DVec2::ZERO));
    // Setting text is a change the caller marks dirty; after one frame the
    // loop is idle again although the text stays.
    assert!(map.needs_frame(0.0, true));
    let frame = map.frame(&camera, 0.0);
    assert_eq!(frame.render.skipped, None);
    assert!(frame.render.glyphs > 0);
    for now in [16.0, 1_000.0, 60_000.0] {
        assert!(!map.needs_frame(now, false), "idle at {now} ms");
    }
    assert!(map.renderer().text_glyphs() > 0, "text is retained");
}
