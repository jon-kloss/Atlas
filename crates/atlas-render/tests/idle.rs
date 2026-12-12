//! The idle stop (SDD 18.5): a render loop over synthetic time that draws
//! only when [`Renderer::needs_frame`] says so, paced by [`FramePacer`],
//! counted with [`Renderer::frames_drawn`] on a real (software) adapter.
//!
//! Without an adapter it prints "skipped: no adapter" and passes, unless
//! `ATLAS_REQUIRE_ADAPTER=1` is set, as in `offscreen.rs`.

use atlas_render::{
    Animations, FrameCap, FramePacer, MapCamera, PhysicalSize, RenderError, RenderTarget, Renderer,
    RendererOptions,
};
mod common;

fn renderer_or_skip() -> Option<Renderer> {
    match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(32, 32),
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

/// The loop as the viewer runs it, woken at every refresh of a `hz` display.
struct Loop {
    renderer: Renderer,
    camera: MapCamera,
    animations: Animations,
    pacer: FramePacer,
    dirty: bool,
    period_ms: f64,
    now_ms: f64,
    /// When each frame was sampled.
    drawn_at: Vec<f64>,
}

impl Loop {
    fn new(renderer: Renderer, cap: FrameCap, hz: f64) -> Self {
        let mut camera = MapCamera::default();
        camera.set_viewport(32, 32);
        Self {
            renderer,
            camera,
            animations: Animations::new(),
            pacer: FramePacer::new(cap),
            dirty: false,
            period_ms: 1000.0 / hz,
            now_ms: 0.0,
            drawn_at: Vec::new(),
        }
    }

    /// Runs refreshes until `until_ms`.
    fn run_until(&mut self, until_ms: f64) {
        while self.now_ms < until_ms {
            let now = self.now_ms;
            if self.renderer.needs_frame(&self.animations, now, self.dirty)
                && self.pacer.should_draw(now)
            {
                self.renderer.apply_animations(&self.animations, now);
                let stats = self.renderer.render(&self.camera, &[]);
                assert_eq!(stats.skipped, None);
                self.animations.frame_drawn(now);
                self.dirty = false;
                self.drawn_at.push(now);
            }
            self.now_ms += self.period_ms;
        }
    }
}

#[test]
fn idle_draws_nothing_for_five_seconds() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let mut l = Loop::new(renderer, FrameCap::Display, 60.0);
    l.run_until(5000.0);
    assert_eq!(l.renderer.frames_drawn(), 0);

    // One change draws one frame, then the loop is idle again.
    l.dirty = true;
    l.run_until(10_000.0);
    assert_eq!(l.renderer.frames_drawn(), 1);
}

#[test]
fn lens_switch_draws_for_400_ms_then_stops_on_the_end_value() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    for (cap, hz, interval) in [
        (FrameCap::Hz30, 60.0, 1000.0 / 30.0),
        (FrameCap::Hz30, 144.0, 1000.0 / 30.0),
        (FrameCap::Display, 60.0, 1000.0 / 60.0),
    ] {
        // One device for the whole test (see `common`): the loop borrows it.
        let before = renderer.frames_drawn();
        let mut l = Loop::new(renderer, cap, hz);
        l.run_until(1000.0);
        let start = l.now_ms;
        l.animations.start_lens_blend(start, 1.0);
        l.run_until(start + 5000.0);
        let first = l.drawn_at[0];
        let last = *l.drawn_at.last().unwrap_or(&0.0);
        assert_eq!(first, start, "{cap:?} at {hz} Hz");
        let span = last - start;
        // Within one frame of 400 ms, never before the end.
        assert!(
            (400.0..400.0 + interval + 1e-9).contains(&span),
            "{cap:?} at {hz} Hz: drew for {span} ms"
        );
        assert_eq!(l.renderer.lens_blend(), 1.0, "{cap:?} at {hz} Hz");
        assert_eq!(l.renderer.frames_drawn() - before, l.drawn_at.len() as u64);
        println!(
            "{cap:?} at {hz} Hz: {} frames over {span:.1} ms",
            l.drawn_at.len()
        );

        // And back: exactly 0.0 at the end.
        let back = l.now_ms;
        l.animations.start_lens_blend(back, 0.0);
        l.run_until(back + 2000.0);
        assert_eq!(l.renderer.lens_blend(), 0.0);
        assert!(*l.drawn_at.last().unwrap_or(&0.0) < back + 400.0 + interval + 1e-9);
        renderer = l.renderer;
    }
}

#[test]
fn reduced_motion_lens_switch_is_one_frame() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let mut l = Loop::new(renderer, FrameCap::Display, 60.0);
    l.animations.set_reduced_motion(true);
    l.run_until(500.0);
    l.animations.start_lens_blend(l.now_ms, 1.0);
    l.run_until(5000.0);
    assert_eq!(l.renderer.frames_drawn(), 1);
    assert_eq!(l.renderer.lens_blend(), 1.0);
}
