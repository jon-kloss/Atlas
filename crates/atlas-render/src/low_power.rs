//! Low-power mode (SDD 17.3, 22, 19; #116): on a weak or software GPU the
//! map draws in 2D, without bloom and without anti-aliasing, at 30 frames
//! per second, and the interface is told why.
//!
//! This module holds the decision and the switch, with no window and no
//! clock of its own.
//!
//! - [`detect`] reads the adapter once: a software adapter (Mesa lavapipe,
//!   WARP, SwiftShader) or, on a desktop build, the OpenGL fallback backend.
//!   It never looks at names or vendor ids.
//! - The governor (#114) adds [`LowPowerReason::SustainedLowFrameRate`]
//!   when the bottom rung still runs below 30 frames per second.
//! - [`LowPowerSetting`] is the user's override; `ATLAS_LOW_POWER=on|off|auto`
//!   sets it until the settings file exists.
//! - [`LowPower`] keeps the state and applies it. Detection only proposes:
//!   nothing changes until the caller calls [`LowPower::sync`], so a program
//!   that never calls it (every test, the screenshot scenes) draws exactly
//!   as before, on a software adapter too.
//!
//! Entering saves the requested quality, the frame cap and the 2D/3D mode;
//! leaving puts them back as saved. A setting the user changes while the
//! mode is on is overwritten by that restore.

use crate::{
    FrameCap, FramePacer, GovernorEvent, MapCamera, MapRenderer, ModeSwitch, QualityLevel,
    RenderQuality,
};

/// Why low-power mode is on, for the notice and `atlas doctor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LowPowerReason {
    /// The adapter is a software renderer (SDD 17.3 "missing GPU").
    SoftwareAdapter,
    /// The adapter runs through the OpenGL fallback backend of a desktop
    /// build (SDD 22 "OpenGL as fallback").
    GlFallbackBackend,
    /// The bottom quality rung still drew below 30 frames per second for
    /// two seconds (SDD 19 "never below 30").
    SustainedLowFrameRate,
    /// The user switched it on.
    Forced,
}

impl LowPowerReason {
    /// A short stable name, for logs, reports and `atlas doctor`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::SoftwareAdapter => "software-adapter",
            Self::GlFallbackBackend => "gl-fallback-backend",
            Self::SustainedLowFrameRate => "sustained-low-frame-rate",
            Self::Forced => "forced",
        }
    }

    /// One plain sentence for the notice.
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::SoftwareAdapter => "No graphics card was found, so the map is drawn in 2D.",
            Self::GlFallbackBackend => {
                "The graphics card runs through OpenGL, so the map is drawn in 2D."
            }
            Self::SustainedLowFrameRate => {
                "The map could not keep up at the lowest quality, so it is drawn in 2D."
            }
            Self::Forced => "Low-power mode is switched on in the settings.",
        }
    }
}

/// The user's choice (SDD 17.5 will hold it in the settings file).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LowPowerSetting {
    /// Detection and the governor decide.
    #[default]
    Auto,
    /// Always on, whatever the adapter.
    On,
    /// Never on, whatever the adapter.
    Off,
}

impl LowPowerSetting {
    /// The environment variable testers use until the settings file exists.
    pub const ENV: &'static str = "ATLAS_LOW_POWER";

    /// Parses `on`, `off` or `auto`, in any case.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }

    /// The setting `ATLAS_LOW_POWER` names; unset or unreadable is `Auto`.
    #[must_use]
    pub fn from_env() -> Self {
        std::env::var(Self::ENV)
            .ok()
            .and_then(|v| Self::parse(&v))
            .unwrap_or_default()
    }
}

/// What the adapter says about itself: `Some` when it is weak.
#[must_use]
pub fn detect(info: &wgpu::AdapterInfo) -> Option<LowPowerReason> {
    if info.device_type == wgpu::DeviceType::Cpu {
        return Some(LowPowerReason::SoftwareAdapter);
    }
    // On the web the OpenGL backend is WebGL, the normal path there.
    if cfg!(not(target_arch = "wasm32")) && info.backend == wgpu::Backend::Gl {
        return Some(LowPowerReason::GlFallbackBackend);
    }
    None
}

/// The reason low-power mode should be on, from the setting, what was
/// detected and whether the governor gave up.
#[must_use]
pub fn decide(
    setting: LowPowerSetting,
    detected: Option<LowPowerReason>,
    sustained: bool,
) -> Option<LowPowerReason> {
    match setting {
        LowPowerSetting::Off => None,
        LowPowerSetting::On => Some(LowPowerReason::Forced),
        LowPowerSetting::Auto => {
            detected.or(sustained.then_some(LowPowerReason::SustainedLowFrameRate))
        }
    }
}

/// Low-power mode changed: the interface shows or hides the notice.
/// `None` is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LowPowerEvent(pub Option<LowPowerReason>);

/// Everything the switch touches. The caller owns the camera, the mode
/// switch and the pacer, so it lends them.
pub struct LowPowerParts<'a> {
    pub map: &'a mut MapRenderer,
    pub camera: &'a mut MapCamera,
    pub mode: &'a mut ModeSwitch,
    pub pacer: &'a mut FramePacer,
}

/// What entering saved, put back on leaving.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Saved {
    quality: RenderQuality,
    cap: FrameCap,
    two_d: bool,
}

/// The low-power state of one map.
#[derive(Clone, Debug)]
pub struct LowPower {
    setting: LowPowerSetting,
    detected: Option<LowPowerReason>,
    sustained: bool,
    active: Option<LowPowerReason>,
    saved: Option<Saved>,
}

impl LowPower {
    /// `detected` is [`detect`]'s answer for the adapter in use.
    #[must_use]
    pub fn new(setting: LowPowerSetting, detected: Option<LowPowerReason>) -> Self {
        Self {
            setting,
            detected,
            sustained: false,
            active: None,
            saved: None,
        }
    }

    /// The reason in force, `None` when the map is drawn normally.
    #[must_use]
    pub fn reason(&self) -> Option<LowPowerReason> {
        self.active
    }

    /// The setting in force.
    #[must_use]
    pub fn setting(&self) -> LowPowerSetting {
        self.setting
    }

    /// The reason the mode should be in, which [`LowPower::sync`] applies.
    #[must_use]
    pub fn wanted(&self) -> Option<LowPowerReason> {
        decide(self.setting, self.detected, self.sustained)
    }

    /// Changes the setting. Choosing again forgets that the governor gave
    /// up, so `Auto` after `On` or `Off` starts afresh.
    pub fn set_setting(&mut self, setting: LowPowerSetting) {
        self.setting = setting;
        self.sustained = false;
    }

    /// Feeds a governor decision: the proposal to go low-power is taken
    /// (it counts only under `Auto`). Returns whether it was one.
    pub fn on_governor(&mut self, event: GovernorEvent) -> bool {
        if event == GovernorEvent::ProposeLowPower {
            self.sustained = true;
            true
        } else {
            false
        }
    }

    /// Brings the map in line with [`LowPower::wanted`] and returns the
    /// change, if any. Entering: 2D, no bloom, no MSAA, 30 frames per
    /// second. Leaving restores what entering saved. A change of reason
    /// while on only changes the event. Mark the view dirty after a
    /// change.
    pub fn sync(&mut self, parts: &mut LowPowerParts<'_>, now_ms: f64) -> Option<LowPowerEvent> {
        let wanted = self.wanted();
        if wanted == self.active {
            return None;
        }
        match (wanted, self.saved) {
            (Some(_), None) => {
                let renderer = parts.map.renderer_mut();
                let saved = Saved {
                    quality: renderer.requested_quality(),
                    cap: parts.pacer.cap(),
                    two_d: parts.mode.is_2d(),
                };
                renderer.set_quality(QualityLevel::NoAa.limit(saved.quality));
                parts.pacer.set_cap(FrameCap::Hz30);
                let animations = parts.map.animations_mut();
                parts.mode.set_2d(true, parts.camera, animations, now_ms);
                self.saved = Some(saved);
            }
            (None, Some(saved)) => {
                parts.map.renderer_mut().set_quality(saved.quality);
                parts.pacer.set_cap(saved.cap);
                let animations = parts.map.animations_mut();
                parts
                    .mode
                    .set_2d(saved.two_d, parts.camera, animations, now_ms);
                self.saved = None;
            }
            _ => {}
        }
        self.active = wanted;
        Some(LowPowerEvent(wanted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::{Backend, DeviceType};

    fn info(device_type: DeviceType, backend: Backend) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo {
            name: "test".into(),
            vendor: 0,
            device: 0,
            device_type,
            device_pci_bus_id: String::new(),
            driver: String::new(),
            driver_info: String::new(),
            backend,
            subgroup_min_size: 0,
            subgroup_max_size: 0,
            transient_saves_memory: None,
            limit_bucket: None,
        }
    }

    #[test]
    fn detection_table() {
        use DeviceType::{Cpu, DiscreteGpu, IntegratedGpu, Other, VirtualGpu};
        let gpus = [IntegratedGpu, DiscreteGpu, VirtualGpu, Other];
        for backend in [Backend::Metal, Backend::Vulkan, Backend::Dx12] {
            for t in gpus {
                assert_eq!(detect(&info(t, backend)), None, "{t:?} on {backend:?}");
            }
            assert_eq!(
                detect(&info(Cpu, backend)),
                Some(LowPowerReason::SoftwareAdapter)
            );
        }
        assert_eq!(
            detect(&info(Cpu, Backend::Gl)),
            Some(LowPowerReason::SoftwareAdapter)
        );
        assert_eq!(
            detect(&info(IntegratedGpu, Backend::Gl)),
            Some(LowPowerReason::GlFallbackBackend)
        );
    }

    #[test]
    fn detection_ignores_names_and_vendors() {
        let mut i = info(DeviceType::DiscreteGpu, Backend::Vulkan);
        i.name = "llvmpipe (LLVM 17.0.6, 256 bits)".into();
        i.vendor = 0x10005;
        assert_eq!(detect(&i), None);
    }

    #[test]
    fn setting_parses() {
        assert_eq!(LowPowerSetting::parse("ON"), Some(LowPowerSetting::On));
        assert_eq!(LowPowerSetting::parse(" off "), Some(LowPowerSetting::Off));
        assert_eq!(LowPowerSetting::parse("auto"), Some(LowPowerSetting::Auto));
        assert_eq!(LowPowerSetting::parse("1"), None);
        assert_eq!(LowPowerSetting::default(), LowPowerSetting::Auto);
    }

    #[test]
    fn decision_table() {
        use LowPowerReason::{Forced, GlFallbackBackend, SoftwareAdapter, SustainedLowFrameRate};
        use LowPowerSetting::{Auto, Off, On};
        assert_eq!(decide(Auto, None, false), None);
        assert_eq!(
            decide(Auto, Some(SoftwareAdapter), false),
            Some(SoftwareAdapter)
        );
        assert_eq!(
            decide(Auto, Some(GlFallbackBackend), true),
            Some(GlFallbackBackend)
        );
        assert_eq!(decide(Auto, None, true), Some(SustainedLowFrameRate));
        assert_eq!(decide(On, None, false), Some(Forced));
        assert_eq!(decide(Off, Some(SoftwareAdapter), true), None);
    }

    #[test]
    fn governor_proposal_counts_only_under_auto() {
        let mut lp = LowPower::new(LowPowerSetting::Auto, None);
        assert_eq!(lp.wanted(), None);
        assert!(!lp.on_governor(GovernorEvent::StepDown(QualityLevel::NoAa)));
        assert!(lp.on_governor(GovernorEvent::ProposeLowPower));
        assert_eq!(lp.wanted(), Some(LowPowerReason::SustainedLowFrameRate));
        // Choosing a setting again starts afresh.
        lp.set_setting(LowPowerSetting::Off);
        assert_eq!(lp.wanted(), None);
        lp.set_setting(LowPowerSetting::Auto);
        assert_eq!(lp.wanted(), None);
        let mut off = LowPower::new(LowPowerSetting::Off, None);
        off.on_governor(GovernorEvent::ProposeLowPower);
        assert_eq!(off.wanted(), None);
    }

    #[test]
    fn governor_proposes_after_two_seconds_at_the_bottom_rung() {
        // Synthetic frame times: 40 ms frames (25 per second) at the bottom
        // rung, as low-power's quality leaves the governor.
        let mut g = crate::Governor::new(QualityLevel::NoAa, QualityLevel::NoAa);
        let mut now = 0.0;
        let mut proposed_at = None;
        for _ in 0..400 {
            now += 40.0;
            if g.on_frame(now, 40.0) == Some(GovernorEvent::ProposeLowPower) {
                proposed_at = Some(now);
                break;
            }
        }
        let at = proposed_at.expect("proposed");
        assert!(at >= 2000.0, "proposed after {at} ms");
        let mut lp = LowPower::new(LowPowerSetting::Auto, None);
        assert!(lp.on_governor(GovernorEvent::ProposeLowPower));
    }
}
