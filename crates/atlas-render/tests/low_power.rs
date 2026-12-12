//! Low-power mode on a real (software) adapter (#116, SDD 17.3): entering
//! gives 2D, no bloom, no MSAA and a 30 Hz cap; leaving restores what was
//! there; the setting overrides detection; the event carries the reason.
//!
//! Skips without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`, as
//! `offscreen.rs` does.

mod common;

use atlas_render::{
    AntiAliasing, Bloom, FrameCap, FramePacer, GovernorEvent, LowPower, LowPowerEvent,
    LowPowerParts, LowPowerReason, LowPowerSetting, MapCamera, MapRenderer, ModeSwitch,
    PhysicalSize, Projection, RenderError, RenderQuality, RenderTarget, Renderer, RendererOptions,
    detect_low_power,
};

fn renderer_or_skip() -> Option<Renderer> {
    match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(64, 48),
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

struct Rig {
    map: MapRenderer,
    camera: MapCamera,
    mode: ModeSwitch,
    pacer: FramePacer,
}

impl Rig {
    fn new(renderer: Renderer) -> Self {
        let mut camera = MapCamera::default();
        camera.set_viewport(64, 48);
        Self {
            map: MapRenderer::new(renderer),
            camera,
            mode: ModeSwitch::new(),
            pacer: FramePacer::new(FrameCap::Display),
        }
    }

    fn sync(&mut self, lp: &mut LowPower, now: f64) -> Option<LowPowerEvent> {
        lp.sync(
            &mut LowPowerParts {
                map: &mut self.map,
                camera: &mut self.camera,
                mode: &mut self.mode,
                pacer: &mut self.pacer,
            },
            now,
        )
    }

    /// The map as the caller sees it after the switch has finished.
    fn settle(&mut self, now: f64) {
        self.mode
            .update(&mut self.camera, self.map.animations(), now);
    }
}

#[test]
fn enter_and_leave_restore_the_state_exactly() {
    let _gpu = common::gpu_lock();
    let Some(r) = renderer_or_skip() else { return };
    let mut rig = Rig::new(r);
    let user = RenderQuality::HIGH;
    rig.map.renderer_mut().set_quality(user);
    let before = (
        rig.map.renderer().requested_quality(),
        rig.map.renderer().quality(),
        rig.pacer.cap(),
        rig.mode.is_2d(),
        rig.camera.projection,
        rig.camera.tilt,
    );
    let mut lp = LowPower::new(LowPowerSetting::Auto, None);
    assert_eq!(
        rig.sync(&mut lp, 0.0),
        None,
        "nothing to do while not wanted"
    );

    lp.set_setting(LowPowerSetting::On);
    assert_eq!(
        rig.sync(&mut lp, 10.0),
        Some(LowPowerEvent(Some(LowPowerReason::Forced)))
    );
    rig.settle(10.0 + 1000.0);
    let drawn = rig.map.renderer().quality();
    assert_eq!(drawn.bloom, Bloom::Off);
    assert_eq!(drawn.aa, AntiAliasing::Off);
    assert_eq!(rig.pacer.cap(), FrameCap::Hz30);
    assert!(rig.mode.is_2d());
    assert_eq!(rig.camera.projection, Projection::TopDown);
    assert_eq!(rig.sync(&mut lp, 20.0), None, "entering twice does nothing");

    lp.set_setting(LowPowerSetting::Off);
    assert_eq!(rig.sync(&mut lp, 2000.0), Some(LowPowerEvent(None)));
    rig.settle(2000.0 + 1000.0);
    let after = (
        rig.map.renderer().requested_quality(),
        rig.map.renderer().quality(),
        rig.pacer.cap(),
        rig.mode.is_2d(),
        rig.camera.projection,
        rig.camera.tilt,
    );
    assert_eq!(before, after);
}

#[test]
fn restore_keeps_a_user_choice_made_before_entering() {
    let _gpu = common::gpu_lock();
    let Some(r) = renderer_or_skip() else { return };
    let mut rig = Rig::new(r);
    rig.map.renderer_mut().set_quality(RenderQuality::LOW);
    rig.pacer.set_cap(FrameCap::Hz60);
    let mut lp = LowPower::new(LowPowerSetting::On, None);
    rig.sync(&mut lp, 0.0);
    assert_eq!(rig.pacer.cap(), FrameCap::Hz30);
    lp.set_setting(LowPowerSetting::Off);
    rig.sync(&mut lp, 1.0);
    assert_eq!(rig.pacer.cap(), FrameCap::Hz60);
    assert_eq!(rig.map.renderer().requested_quality(), RenderQuality::LOW);
}

#[test]
fn software_adapter_is_detected_and_the_setting_overrides_it() {
    let _gpu = common::gpu_lock();
    let Some(r) = renderer_or_skip() else { return };
    let detected = detect_low_power(r.adapter_info());
    println!("adapter {:?} -> {detected:?}", r.adapter_info());
    let mut rig = Rig::new(r);
    // Detection only proposes: nothing changed until `sync`.
    let mut auto = LowPower::new(LowPowerSetting::Auto, detected);
    assert_eq!(rig.pacer.cap(), FrameCap::Display);
    assert_eq!(auto.reason(), None);

    let mut off = LowPower::new(LowPowerSetting::Off, detected);
    assert_eq!(rig.sync(&mut off, 0.0), None, "off keeps full mode");
    assert_eq!(rig.pacer.cap(), FrameCap::Display);

    // `On` forces it whatever the adapter says.
    let mut on = LowPower::new(LowPowerSetting::On, None);
    assert_eq!(
        rig.sync(&mut on, 0.0),
        Some(LowPowerEvent(Some(LowPowerReason::Forced)))
    );
    assert_eq!(on.reason(), Some(LowPowerReason::Forced));
    on.set_setting(LowPowerSetting::Off);
    rig.sync(&mut on, 1.0);

    // Auto on a software adapter (lavapipe, WARP) comes up low-power.
    if detected == Some(LowPowerReason::SoftwareAdapter) {
        assert_eq!(
            rig.sync(&mut auto, 2.0),
            Some(LowPowerEvent(Some(LowPowerReason::SoftwareAdapter)))
        );
        assert_eq!(rig.pacer.cap(), FrameCap::Hz30);
    }
}

#[test]
fn governor_proposal_switches_on_under_auto() {
    let _gpu = common::gpu_lock();
    let Some(r) = renderer_or_skip() else { return };
    let mut rig = Rig::new(r);
    let mut lp = LowPower::new(LowPowerSetting::Auto, None);
    assert!(lp.on_governor(GovernorEvent::ProposeLowPower));
    assert_eq!(
        rig.sync(&mut lp, 0.0),
        Some(LowPowerEvent(Some(LowPowerReason::SustainedLowFrameRate)))
    );
    assert!(rig.mode.is_2d());
}
