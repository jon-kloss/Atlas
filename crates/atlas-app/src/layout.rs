//! Which interface layout the shell uses (SDD 18.8, 17.3, 17.5) and why.
//!
//! - **Overlay**: the map fills the window and the web panels float over it
//!   in one transparent webview.
//! - **Docked**: the map has its own rectangle and opaque panels sit beside
//!   it, for systems where the transparent layer does not composite.
//!
//! The choice is made once at start-up from the user's setting, the
//! compositing self-test ([`crate::selftest`]) and, when the test cannot
//! measure anything, facts about the platform. Everything here is pure so it
//! is unit-tested; the Tauri glue lives in `shell.rs`.

use std::fmt;

/// The layout in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutMode {
    Overlay,
    Docked,
}

impl LayoutMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Overlay => "overlay",
            Self::Docked => "docked",
        }
    }
}

/// The user's layout setting: "automatic, overlay or docked" (SDD 17.5). In
/// M0 it comes from `--layout` or `ATLAS_LAYOUT`; the settings file is M1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutSetting {
    /// Decide from the self-test.
    #[default]
    Auto,
    Overlay,
    Docked,
}

impl LayoutSetting {
    /// Parses `auto`, `overlay` or `docked` (ASCII case-insensitive, spaces
    /// around the value ignored).
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" | "automatic" => Ok(Self::Auto),
            "overlay" => Ok(Self::Overlay),
            "docked" => Ok(Self::Docked),
            _ => Err(format!(
                "unknown layout '{value}': expected auto, overlay or docked"
            )),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Overlay => "overlay",
            Self::Docked => "docked",
        }
    }
}

/// Where a forced setting came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingSource {
    /// Nothing was set; the setting is the default (`auto`).
    Default,
    /// `--layout` on the command line.
    Flag,
    /// The `ATLAS_LAYOUT` environment variable.
    Env,
}

/// The effective setting, where it came from, and a warning to print when
/// the environment variable held something unusable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSetting {
    pub setting: LayoutSetting,
    pub source: SettingSource,
    pub warning: Option<String>,
}

/// Name of the environment variable that forces a layout in M0.
pub const LAYOUT_ENV: &str = "ATLAS_LAYOUT";

/// Combines `--layout` and `ATLAS_LAYOUT`. The flag wins. A bad environment
/// value is not fatal (it may be left over in a shell profile): it is
/// ignored with a warning. An empty value counts as unset.
#[must_use]
pub fn resolve_setting(flag: Option<LayoutSetting>, env: Option<&str>) -> ResolvedSetting {
    if let Some(setting) = flag {
        return ResolvedSetting {
            setting,
            source: SettingSource::Flag,
            warning: None,
        };
    }
    match env.map(str::trim).filter(|v| !v.is_empty()) {
        None => ResolvedSetting {
            setting: LayoutSetting::Auto,
            source: SettingSource::Default,
            warning: None,
        },
        Some(value) => match LayoutSetting::parse(value) {
            Ok(setting) => ResolvedSetting {
                setting,
                source: SettingSource::Env,
                warning: None,
            },
            Err(e) => ResolvedSetting {
                setting: LayoutSetting::Auto,
                source: SettingSource::Default,
                warning: Some(format!("{LAYOUT_ENV} ignored: {e}")),
            },
        },
    }
}

/// What the compositing self-test found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelfTestOutcome {
    /// The web layer was seen on top of the map with the map showing through.
    Passed,
    /// The web layer was seen not compositing; the detail says how.
    Failed(String),
    /// No measurement was possible on this system (no capture method, or it
    /// would need a permission prompt); the detail says why.
    Unavailable(String),
    /// Captures were taken but never showed a readable result (for example
    /// blank frames before first paint); the detail says what was seen.
    Inconclusive(String),
}

/// Platform facts for the structural check, used when the self-test could
/// not measure anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlatformFacts {
    /// `std::env::consts::OS`.
    pub os: &'static str,
    /// `transparent` from the window configuration.
    pub window_transparent: bool,
    /// The renderer started and owns a surface on the window.
    pub renderer_ok: bool,
    /// The page was made opaque on purpose (`--debug-opaque-page`).
    pub page_forced_opaque: bool,
}

/// Why a layout was chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutReason {
    SelfTestPassed,
    SelfTestFailed(String),
    /// Forced by the user; the detail names the flag or variable.
    Forced(String),
    /// Chosen from platform facts, not measured; the detail says why.
    Assumed(String),
}

impl LayoutReason {
    /// Short machine-friendly name, also sent to the web layer.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::SelfTestPassed => "self-test-passed",
            Self::SelfTestFailed(_) => "self-test-failed",
            Self::Forced(_) => "forced",
            Self::Assumed(_) => "assumed",
        }
    }

    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Self::SelfTestPassed => "",
            Self::SelfTestFailed(d) | Self::Forced(d) | Self::Assumed(d) => d,
        }
    }
}

/// The layout and the reason, logged once per start and sent to the web
/// layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutChoice {
    pub mode: LayoutMode,
    pub reason: LayoutReason,
}

impl LayoutChoice {
    /// Whether the web layer should show the one-time "transparent layer not
    /// available" notice (SDD 17.3): docked layout that the user did not ask
    /// for.
    #[must_use]
    pub fn show_notice(&self) -> bool {
        self.mode == LayoutMode::Docked && !matches!(self.reason, LayoutReason::Forced(_))
    }

    /// The log line printed on every start.
    #[must_use]
    pub fn line(&self) -> String {
        let detail = self.reason.detail().replace(['\n', '\r'], " ");
        if detail.is_empty() {
            format!(
                "atlas layout: {} (reason={})",
                self.mode.as_str(),
                self.reason.kind()
            )
        } else {
            format!(
                "atlas layout: {} (reason={}: {detail})",
                self.mode.as_str(),
                self.reason.kind()
            )
        }
    }
}

impl fmt::Display for LayoutChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.line())
    }
}

/// The choice for a forced setting, or `None` when the setting is `auto`
/// and the self-test has to run.
#[must_use]
pub fn forced_choice(resolved: &ResolvedSetting) -> Option<LayoutChoice> {
    let mode = match resolved.setting {
        LayoutSetting::Auto => return None,
        LayoutSetting::Overlay => LayoutMode::Overlay,
        LayoutSetting::Docked => LayoutMode::Docked,
    };
    let by = match resolved.source {
        SettingSource::Flag => format!("--layout {}", resolved.setting.as_str()),
        SettingSource::Env => format!("{LAYOUT_ENV}={}", resolved.setting.as_str()),
        // A forced setting always has a source; keep a readable fallback.
        SettingSource::Default => resolved.setting.as_str().to_owned(),
    };
    Some(LayoutChoice {
        mode,
        reason: LayoutReason::Forced(by),
    })
}

/// Decides the layout for the `auto` setting from the self-test outcome,
/// falling back to platform facts when nothing was measured.
#[must_use]
pub fn decide_auto(outcome: &SelfTestOutcome, facts: &PlatformFacts) -> LayoutChoice {
    match outcome {
        SelfTestOutcome::Passed => LayoutChoice {
            mode: LayoutMode::Overlay,
            reason: LayoutReason::SelfTestPassed,
        },
        SelfTestOutcome::Failed(detail) => LayoutChoice {
            mode: LayoutMode::Docked,
            reason: LayoutReason::SelfTestFailed(detail.clone()),
        },
        SelfTestOutcome::Unavailable(why) | SelfTestOutcome::Inconclusive(why) => {
            let (mode, fact) = assume(facts);
            LayoutChoice {
                mode,
                reason: LayoutReason::Assumed(format!("{fact}; not measured: {why}")),
            }
        }
    }
}

/// The full decision: a forced setting wins, otherwise [`decide_auto`].
#[must_use]
pub fn decide(
    resolved: &ResolvedSetting,
    outcome: &SelfTestOutcome,
    facts: &PlatformFacts,
) -> LayoutChoice {
    forced_choice(resolved).unwrap_or_else(|| decide_auto(outcome, facts))
}

/// The structural check: the layout that the platform facts point to, and
/// the fact that decided it.
fn assume(facts: &PlatformFacts) -> (LayoutMode, String) {
    if !facts.renderer_ok {
        // Without a map there is nothing to keep clear of the panels.
        return (
            LayoutMode::Overlay,
            "the renderer did not start, so there is no map to place".to_owned(),
        );
    }
    if facts.page_forced_opaque {
        return (
            LayoutMode::Docked,
            "the page was made opaque with --debug-opaque-page".to_owned(),
        );
    }
    if !facts.window_transparent {
        return (
            LayoutMode::Docked,
            "the window is not transparent in its configuration".to_owned(),
        );
    }
    match facts.os {
        "macos" | "windows" => (
            LayoutMode::Overlay,
            format!("transparent window and webview configured on {}", facts.os),
        ),
        "linux" => (
            LayoutMode::Docked,
            "the overlay is known not to work on Linux (docs/reports/m0/overlay-linux.md)"
                .to_owned(),
        ),
        other => (
            LayoutMode::Docked,
            format!("no overlay result exists for {other}"),
        ),
    }
}

/// Logical (CSS) pixel widths of the docked panels. The inspector width is
/// the SDD's 420 px (17.1).
pub const RAIL_WIDTH: f64 = 72.0;
pub const INSPECTOR_WIDTH: f64 = 420.0;
/// The narrowest map the docked layout keeps before it narrows the panels.
pub const MIN_MAP_WIDTH: f64 = 240.0;

/// A rectangle in physical pixels, origin top left of the window's client
/// area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PxRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PxRect {
    #[must_use]
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= f64::from(self.x)
            && y >= f64::from(self.y)
            && x < f64::from(self.x) + f64::from(self.width)
            && y < f64::from(self.y) + f64::from(self.height)
    }

    #[must_use]
    pub fn centre(&self) -> (f64, f64) {
        (
            f64::from(self.x) + f64::from(self.width) * 0.5,
            f64::from(self.y) + f64::from(self.height) * 0.5,
        )
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// The three docked regions (SDD 17.1): tool rail left, inspector right, map
/// between them, all full height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DockedRects {
    pub rail: PxRect,
    pub map: PxRect,
    pub inspector: PxRect,
}

/// Splits a client area of `width` by `height` physical pixels at `scale`
/// (physical per logical pixel). When the window is too narrow for both
/// panels and [`MIN_MAP_WIDTH`], the inspector gives way first, then the
/// rail. The three rectangles always tile the width exactly.
#[must_use]
pub fn docked_rects(width: u32, height: u32, scale: f64) -> DockedRects {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let px = |logical: f64| (logical * scale).round().max(0.0) as u32;
    let min_map = px(MIN_MAP_WIDTH).min(width);
    let spare = width - min_map;
    let rail_w = px(RAIL_WIDTH).min(spare);
    let inspector_w = px(INSPECTOR_WIDTH).min(spare - rail_w);
    let map_w = width - rail_w - inspector_w;
    DockedRects {
        rail: PxRect {
            x: 0,
            y: 0,
            width: rail_w,
            height,
        },
        map: PxRect {
            x: rail_w,
            y: 0,
            width: map_w,
            height,
        },
        inspector: PxRect {
            x: rail_w + map_w,
            y: 0,
            width: inspector_w,
            height,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: PlatformFacts = PlatformFacts {
        os: "macos",
        window_transparent: true,
        renderer_ok: true,
        page_forced_opaque: false,
    };

    fn auto() -> ResolvedSetting {
        resolve_setting(None, None)
    }

    #[test]
    fn setting_parses_and_rejects() {
        assert_eq!(LayoutSetting::parse("auto"), Ok(LayoutSetting::Auto));
        assert_eq!(LayoutSetting::parse(" Docked "), Ok(LayoutSetting::Docked));
        assert_eq!(LayoutSetting::parse("OVERLAY"), Ok(LayoutSetting::Overlay));
        assert_eq!(LayoutSetting::parse("automatic"), Ok(LayoutSetting::Auto));
        assert!(LayoutSetting::parse("floating").is_err());
        assert!(LayoutSetting::parse("").is_err());
    }

    #[test]
    fn flag_beats_environment() {
        let r = resolve_setting(Some(LayoutSetting::Overlay), Some("docked"));
        assert_eq!(
            (r.setting, r.source),
            (LayoutSetting::Overlay, SettingSource::Flag)
        );
        let r = resolve_setting(None, Some("docked"));
        assert_eq!(
            (r.setting, r.source),
            (LayoutSetting::Docked, SettingSource::Env)
        );
        assert!(r.warning.is_none());
    }

    #[test]
    fn bad_or_empty_environment_means_auto() {
        let r = resolve_setting(None, Some("sideways"));
        assert_eq!(r.setting, LayoutSetting::Auto);
        assert!(r.warning.as_deref().unwrap().contains(LAYOUT_ENV));
        let r = resolve_setting(None, Some("  "));
        assert_eq!(
            (r.setting, r.source),
            (LayoutSetting::Auto, SettingSource::Default)
        );
        assert!(r.warning.is_none());
    }

    #[test]
    fn forced_settings_skip_the_self_test() {
        let flag = resolve_setting(Some(LayoutSetting::Docked), None);
        let c = decide(&flag, &SelfTestOutcome::Passed, &MAC);
        assert_eq!(c.mode, LayoutMode::Docked);
        assert_eq!(c.reason, LayoutReason::Forced("--layout docked".into()));
        assert!(!c.show_notice(), "a forced docked layout needs no notice");

        let env = resolve_setting(None, Some("overlay"));
        let c = decide(&env, &SelfTestOutcome::Failed("opaque".into()), &MAC);
        assert_eq!(c.mode, LayoutMode::Overlay);
        assert_eq!(
            c.reason,
            LayoutReason::Forced("ATLAS_LAYOUT=overlay".into())
        );
        assert!(forced_choice(&auto()).is_none());
    }

    #[test]
    fn self_test_result_decides_auto() {
        let c = decide(&auto(), &SelfTestOutcome::Passed, &MAC);
        assert_eq!(
            c,
            LayoutChoice {
                mode: LayoutMode::Overlay,
                reason: LayoutReason::SelfTestPassed
            }
        );
        assert!(!c.show_notice());

        let c = decide(
            &auto(),
            &SelfTestOutcome::Failed("webview opaque".into()),
            &MAC,
        );
        assert_eq!(c.mode, LayoutMode::Docked);
        assert_eq!(
            c.reason,
            LayoutReason::SelfTestFailed("webview opaque".into())
        );
        assert!(c.show_notice());
    }

    #[test]
    fn unmeasured_self_test_is_assumed_from_platform_facts() {
        let unavailable = SelfTestOutcome::Unavailable("screen capture not permitted".into());
        let c = decide(&auto(), &unavailable, &MAC);
        assert_eq!(c.mode, LayoutMode::Overlay);
        let LayoutReason::Assumed(detail) = &c.reason else {
            panic!("{c:?}")
        };
        assert!(detail.contains("macos") && detail.contains("screen capture not permitted"));

        let windows = PlatformFacts {
            os: "windows",
            ..MAC
        };
        let blank = SelfTestOutcome::Inconclusive("blank captures".into());
        assert_eq!(decide(&auto(), &blank, &windows).mode, LayoutMode::Overlay);

        let linux = PlatformFacts { os: "linux", ..MAC };
        let c = decide(&auto(), &unavailable, &linux);
        assert_eq!(c.mode, LayoutMode::Docked);
        assert!(c.show_notice());
        assert_eq!(c.reason.kind(), "assumed");

        let other = PlatformFacts {
            os: "freebsd",
            ..MAC
        };
        assert_eq!(
            decide(&auto(), &unavailable, &other).mode,
            LayoutMode::Docked
        );
    }

    #[test]
    fn assumed_path_honours_opaque_page_window_and_renderer() {
        let unavailable = SelfTestOutcome::Unavailable("no capture".into());
        let opaque = PlatformFacts {
            page_forced_opaque: true,
            ..MAC
        };
        let c = decide(&auto(), &unavailable, &opaque);
        assert_eq!(c.mode, LayoutMode::Docked);
        assert!(c.reason.detail().contains("--debug-opaque-page"));

        let solid_window = PlatformFacts {
            window_transparent: false,
            ..MAC
        };
        assert_eq!(
            decide(&auto(), &unavailable, &solid_window).mode,
            LayoutMode::Docked
        );

        let no_renderer = PlatformFacts {
            renderer_ok: false,
            ..opaque
        };
        let c = decide(&auto(), &unavailable, &no_renderer);
        assert_eq!(c.mode, LayoutMode::Overlay);
        assert!(c.reason.detail().contains("renderer"));
    }

    #[test]
    fn log_line_names_mode_and_reason() {
        let c = LayoutChoice {
            mode: LayoutMode::Docked,
            reason: LayoutReason::SelfTestFailed("webview opaque:\nwhite".into()),
        };
        assert_eq!(
            c.line(),
            "atlas layout: docked (reason=self-test-failed: webview opaque: white)"
        );
        let c = LayoutChoice {
            mode: LayoutMode::Overlay,
            reason: LayoutReason::SelfTestPassed,
        };
        assert_eq!(
            c.to_string(),
            "atlas layout: overlay (reason=self-test-passed)"
        );
    }

    #[test]
    fn docked_rects_tile_the_window() {
        let r = docked_rects(2560, 1600, 2.0);
        assert_eq!(
            r.rail,
            PxRect {
                x: 0,
                y: 0,
                width: 144,
                height: 1600
            }
        );
        assert_eq!(r.inspector.width, 840);
        assert_eq!(r.map.x, 144);
        assert_eq!(r.map.width, 2560 - 144 - 840);
        assert_eq!(r.inspector.x, r.map.x + r.map.width);
        assert_eq!(r.inspector.x + r.inspector.width, 2560);
        assert!(r.map.contains(1000.0, 10.0));
        assert!(!r.map.contains(100.0, 10.0));
        assert!(!r.map.contains(2559.0, 10.0));
    }

    #[test]
    fn narrow_windows_shrink_the_inspector_then_the_rail() {
        // 72 + 240 + 100 logical: the inspector keeps 100.
        let r = docked_rects(412, 600, 1.0);
        assert_eq!(
            (r.rail.width, r.map.width, r.inspector.width),
            (72, 240, 100)
        );
        let r = docked_rects(280, 600, 1.0);
        assert_eq!((r.rail.width, r.map.width, r.inspector.width), (40, 240, 0));
        let r = docked_rects(100, 600, 1.0);
        assert_eq!((r.rail.width, r.map.width, r.inspector.width), (0, 100, 0));
        let r = docked_rects(0, 0, 1.0);
        assert!(r.map.is_empty());
        for w in [0, 1, 239, 240, 311, 312, 731, 732, 733, 1280, 5120] {
            for s in [1.0, 1.25, 1.5, 2.0, 0.0, f64::NAN] {
                let r = docked_rects(w, 10, s);
                assert_eq!(r.rail.width + r.map.width + r.inspector.width, w, "{w} {s}");
            }
        }
    }
}
