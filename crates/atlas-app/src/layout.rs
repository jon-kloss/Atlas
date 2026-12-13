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

/// Logical (CSS) pixel sizes of the docked panels. The inspector width is
/// the SDD's 420 px (17.1).
pub const RAIL_WIDTH: f64 = 72.0;
pub const INSPECTOR_WIDTH: f64 = 420.0;
/// The docked top bar (identity bar and hover readout, #128).
pub const TOP_BAR_HEIGHT: f64 = 48.0;
/// The narrowest map the docked layout keeps before it narrows the panels.
pub const MIN_MAP_WIDTH: f64 = 240.0;
/// The shortest map the docked layout keeps before it shortens the top bar.
pub const MIN_MAP_HEIGHT: f64 = 120.0;
/// The bounds the session keeps the wanted docked widths in, logical
/// pixels. Zero on the right is a collapsed inspector. The window decides
/// the rest ([`docked_rects`]).
pub const MAX_LEFT_WIDTH: u32 = 552;
pub const MIN_RIGHT_WIDTH: u32 = 320;
pub const MAX_RIGHT_WIDTH: u32 = 1600;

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

/// The wanted widths of the two docked columns in logical pixels (#128):
/// the rail column (wider while a tool panel is open) and the inspector
/// column (zero when collapsed). [`docked_rects`] gives way when the window
/// is too narrow for them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DockedSizes {
    pub left: f64,
    pub right: f64,
}

impl Default for DockedSizes {
    fn default() -> Self {
        Self {
            left: RAIL_WIDTH,
            right: INSPECTOR_WIDTH,
        }
    }
}

impl From<atlas_api::DockedSizes> for DockedSizes {
    fn from(s: atlas_api::DockedSizes) -> Self {
        Self {
            left: f64::from(s.left),
            right: f64::from(s.right),
        }
    }
}

/// Keeps wanted docked widths inside the session's bounds: the left column
/// at least the rail, the right one collapsed or at least the inspector's
/// minimum. A field left out keeps `current`.
#[must_use]
pub fn clamp_docked(
    current: atlas_api::DockedSizes,
    left: Option<u32>,
    right: Option<u32>,
) -> atlas_api::DockedSizes {
    atlas_api::DockedSizes {
        left: left.map_or(current.left, |l| l.clamp(RAIL_WIDTH as u32, MAX_LEFT_WIDTH)),
        right: right.map_or(current.right, |r| {
            if r == 0 {
                0
            } else {
                r.clamp(MIN_RIGHT_WIDTH, MAX_RIGHT_WIDTH)
            }
        }),
    }
}

/// The four docked regions (SDD 17.1, 18.8): a top bar across the window,
/// and below it the rail column left, the inspector column right and the
/// map between them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DockedRects {
    pub top: PxRect,
    pub rail: PxRect,
    pub map: PxRect,
    pub inspector: PxRect,
}

/// Splits a client area of `width` by `height` physical pixels at `scale`
/// (physical per logical pixel). The top bar spans the width; the columns
/// start below it. When the window is too short for the bar and
/// [`MIN_MAP_HEIGHT`] the bar gives way. When it is too narrow for both
/// columns and [`MIN_MAP_WIDTH`], the inspector gives way first, then the
/// rail. The rectangles always tile the window exactly.
#[must_use]
pub fn docked_rects(width: u32, height: u32, scale: f64, sizes: DockedSizes) -> DockedRects {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let px = |logical: f64| {
        if logical.is_finite() {
            (logical * scale).round().clamp(0.0, f64::from(u32::MAX)) as u32
        } else {
            0
        }
    };
    let min_map_h = px(MIN_MAP_HEIGHT).min(height);
    let top_h = px(TOP_BAR_HEIGHT).min(height - min_map_h);
    let column_h = height - top_h;
    let min_map = px(MIN_MAP_WIDTH).min(width);
    let spare = width - min_map;
    let rail_w = px(sizes.left).min(spare);
    let inspector_w = px(sizes.right).min(spare - rail_w);
    let map_w = width - rail_w - inspector_w;
    let column = |x: u32, width: u32| PxRect {
        x,
        y: top_h,
        width,
        height: column_h,
    };
    DockedRects {
        top: PxRect {
            x: 0,
            y: 0,
            width,
            height: top_h,
        },
        rail: column(0, rail_w),
        map: column(rail_w, map_w),
        inspector: column(rail_w + map_w, inspector_w),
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

    /// The tool panel beside the rail in the docked left column; the page
    /// asks for 72 + 280 while a tool is open (`ui/src/regions/docked`).
    const TOOL_PANEL_WIDTH: f64 = 280.0;

    fn rects(w: u32, h: u32, scale: f64) -> DockedRects {
        docked_rects(w, h, scale, DockedSizes::default())
    }

    #[test]
    fn docked_rects_tile_the_window() {
        let r = rects(2560, 1600, 2.0);
        assert_eq!(
            r.top,
            PxRect {
                x: 0,
                y: 0,
                width: 2560,
                height: 96
            }
        );
        assert_eq!(
            r.rail,
            PxRect {
                x: 0,
                y: 96,
                width: 144,
                height: 1504
            }
        );
        assert_eq!(r.inspector.width, 840);
        assert_eq!(r.map.x, 144);
        assert_eq!(r.map.width, 2560 - 144 - 840);
        assert_eq!(r.inspector.x, r.map.x + r.map.width);
        assert_eq!(r.inspector.x + r.inspector.width, 2560);
        assert!(r.map.contains(1000.0, 100.0));
        assert!(!r.map.contains(1000.0, 10.0), "the top bar is not the map");
        assert!(!r.map.contains(100.0, 100.0));
        assert!(!r.map.contains(2559.0, 100.0));
    }

    /// Every rectangle tiles the window: the bar across the top, the three
    /// columns side by side below it, nothing overlapping or left over.
    fn assert_tiles(r: &DockedRects, w: u32, h: u32, what: &str) {
        assert_eq!((r.top.x, r.top.y, r.top.width), (0, 0, w), "{what}");
        for c in [r.rail, r.map, r.inspector] {
            assert_eq!(c.y, r.top.height, "{what}");
            assert_eq!(c.height + r.top.height, h, "{what}");
        }
        assert_eq!(r.rail.x, 0, "{what}");
        assert_eq!(r.map.x, r.rail.width, "{what}");
        assert_eq!(r.inspector.x, r.map.x + r.map.width, "{what}");
        assert_eq!(r.inspector.x + r.inspector.width, w, "{what}");
    }

    #[test]
    fn docked_rects_tile_common_windows_at_common_scales() {
        let panel_open = DockedSizes {
            left: RAIL_WIDTH + TOOL_PANEL_WIDTH,
            right: INSPECTOR_WIDTH,
        };
        let collapsed = DockedSizes {
            left: RAIL_WIDTH,
            right: 0.0,
        };
        let wide = DockedSizes {
            left: f64::from(MAX_LEFT_WIDTH),
            right: f64::from(MAX_RIGHT_WIDTH),
        };
        for (lw, lh) in [(1024, 640), (1280, 800), (2560, 1440)] {
            for scale in [1.0, 1.5, 2.0] {
                let (w, h) = (
                    (f64::from(lw) * scale) as u32,
                    (f64::from(lh) * scale) as u32,
                );
                for sizes in [DockedSizes::default(), panel_open, collapsed, wide] {
                    let r = docked_rects(w, h, scale, sizes);
                    let what = format!("{lw}x{lh} at {scale} with {sizes:?}");
                    assert_tiles(&r, w, h, &what);
                    assert_eq!(
                        r.top.height,
                        (TOP_BAR_HEIGHT * scale).round() as u32,
                        "{what}"
                    );
                    // The map keeps its 240 logical px even at the minimum
                    // window with every panel as wide as it can ask.
                    assert!(
                        f64::from(r.map.width) >= (MIN_MAP_WIDTH * scale).round(),
                        "{what}"
                    );
                }
                // At these sizes nothing has to give way for the defaults.
                let r = rects(w, h, scale);
                assert_eq!(r.rail.width, (RAIL_WIDTH * scale).round() as u32);
                assert_eq!(r.inspector.width, (INSPECTOR_WIDTH * scale).round() as u32);
                let r = docked_rects(w, h, scale, collapsed);
                assert_eq!(r.inspector.width, 0);
                assert_eq!(r.map.width, w - r.rail.width);
            }
        }
        // The minimum window with a tool panel open keeps both columns.
        let r = docked_rects(1024, 640, 1.0, panel_open);
        assert_eq!(
            (r.rail.width, r.map.width, r.inspector.width),
            (352, 252, 420)
        );
    }

    #[test]
    fn narrow_windows_shrink_the_inspector_then_the_rail() {
        // 72 + 240 + 100 logical: the inspector keeps 100.
        let r = rects(412, 600, 1.0);
        assert_eq!(
            (r.rail.width, r.map.width, r.inspector.width),
            (72, 240, 100)
        );
        let r = rects(280, 600, 1.0);
        assert_eq!((r.rail.width, r.map.width, r.inspector.width), (40, 240, 0));
        let r = rects(100, 600, 1.0);
        assert_eq!((r.rail.width, r.map.width, r.inspector.width), (0, 100, 0));
        let r = rects(0, 0, 1.0);
        assert!(r.map.is_empty());
        for w in [0, 1, 239, 240, 311, 312, 731, 732, 733, 1280, 5120] {
            for s in [1.0, 1.25, 1.5, 2.0, 0.0, f64::NAN] {
                let r = rects(w, 10, s);
                assert_eq!(r.rail.width + r.map.width + r.inspector.width, w, "{w} {s}");
            }
        }
    }

    #[test]
    fn short_windows_shrink_the_top_bar() {
        // 48 + 120: the bar keeps its height.
        assert_eq!(rects(800, 168, 1.0).top.height, 48);
        let r = rects(800, 150, 1.0);
        assert_eq!((r.top.height, r.map.height), (30, 120));
        let r = rects(800, 100, 1.0);
        assert_eq!((r.top.height, r.map.height), (0, 100));
        for h in [0, 1, 119, 120, 167, 168, 640, 1440] {
            for s in [1.0, 1.5, 2.0, f64::INFINITY] {
                let r = rects(800, h, s);
                assert_tiles(&r, 800, h, &format!("{h} {s}"));
            }
        }
    }

    #[test]
    fn odd_wanted_sizes_never_break_the_tiling() {
        for sizes in [
            DockedSizes {
                left: -5.0,
                right: f64::NAN,
            },
            DockedSizes {
                left: f64::INFINITY,
                right: 1e30,
            },
        ] {
            let r = docked_rects(1280, 800, 1.0, sizes);
            assert_tiles(&r, 1280, 800, &format!("{sizes:?}"));
            assert!(r.map.width >= 240);
        }
    }

    #[test]
    fn wanted_sizes_are_clamped_and_kept_per_side() {
        let start = atlas_api::DockedSizes::default();
        assert_eq!((start.left, start.right), (72, 420));
        assert_eq!(f64::from(start.left), RAIL_WIDTH);
        assert_eq!(f64::from(start.right), INSPECTOR_WIDTH);
        let s = clamp_docked(start, Some(352), None);
        assert_eq!((s.left, s.right), (352, 420));
        let s = clamp_docked(s, None, Some(0));
        assert_eq!((s.left, s.right), (352, 0), "zero collapses");
        let s = clamp_docked(s, Some(10), Some(100));
        assert_eq!((s.left, s.right), (72, MIN_RIGHT_WIDTH));
        let s = clamp_docked(s, Some(u32::MAX), Some(u32::MAX));
        assert_eq!((s.left, s.right), (MAX_LEFT_WIDTH, MAX_RIGHT_WIDTH));
        assert_eq!(clamp_docked(s, None, None), s);
    }
}
