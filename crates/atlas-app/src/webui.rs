//! What the shell tells the web layer, as JavaScript it runs in each webview
//! (read by `ui/src/shell.ts`).
//!
//! - Before the page loads: an initialization script sets
//!   `window.__ATLAS_SHELL__`.
//! - Later (the self-test finished): `Webview::eval` merges an update into it
//!   and dispatches an `atlas-shell` event.
//!
//! Both run as the shell's own scripts, so the page needs no IPC permission
//! and the content security policy stays as it is.

use atlas_api::Theme;
use serde_json::json;

use crate::layout::{LayoutChoice, LayoutMode};

/// The region of the window one webview shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    /// The single transparent webview over the whole window (overlay).
    Full,
    /// The top bar above the map and both columns (docked, #128).
    TopBar,
    /// The tool rail left of the map (docked).
    Rail,
    /// The inspector right of the map (docked).
    Inspector,
}

impl Region {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::TopBar => "top",
            Self::Rail => "rail",
            Self::Inspector => "inspector",
        }
    }

    /// The webview label used for this region. The full-window webview keeps
    /// the window's label from `tauri.conf.json`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Full => "main",
            Self::TopBar => "topbar",
            Self::Rail => "rail",
            Self::Inspector => "inspector",
        }
    }
}

/// Everything the page is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageConfig {
    pub layout: LayoutMode,
    pub region: Region,
    pub self_test: bool,
    pub opaque_page: bool,
    /// `--bench shell-frame`: one panel animates continuously (#14).
    pub bench_busy: bool,
    /// Show the M0 sample panels ("Translucent panel", "Opaque panel") over
    /// the map: `--overlay-check` and `--bench shell-frame` rely on them
    /// (#127). A normal start shows the real regions only.
    pub sample_panels: bool,
    /// The colour theme the first paint uses (#126); later changes arrive as
    /// `ThemeChanged` events.
    pub theme: Theme,
    /// `None` while the layout is still being decided.
    pub choice: Option<LayoutChoice>,
}

impl PageConfig {
    /// The page shown while the self-test runs: overlay, test patch only.
    #[must_use]
    pub const fn self_test(opaque_page: bool) -> Self {
        Self {
            layout: LayoutMode::Overlay,
            region: Region::Full,
            self_test: true,
            opaque_page,
            bench_busy: false,
            sample_panels: false,
            theme: Theme::Night,
            choice: None,
        }
    }

    /// The page for a decided layout and one region of it.
    #[must_use]
    pub fn decided(choice: &LayoutChoice, region: Region, opaque_page: bool) -> Self {
        Self {
            layout: choice.mode,
            region,
            self_test: false,
            opaque_page,
            bench_busy: false,
            sample_panels: false,
            theme: Theme::Night,
            choice: Some(choice.clone()),
        }
    }

    /// The same page with the start-up colour theme set.
    #[must_use]
    pub const fn with_theme(mut self, theme: Theme) -> Self {
        self.theme = theme;
        self
    }

    /// The same page with the M0 sample panels on or off.
    #[must_use]
    pub const fn with_sample_panels(mut self, on: bool) -> Self {
        self.sample_panels = on;
        self
    }

    /// The same page with the bench's animated panel on or off.
    #[must_use]
    pub const fn with_bench_busy(mut self, busy: bool) -> Self {
        self.bench_busy = busy;
        self
    }

    /// The configuration as a JSON object literal.
    #[must_use]
    pub fn json(&self) -> String {
        let (reason, detail, notice) = match &self.choice {
            Some(c) => (c.reason.kind(), c.reason.detail(), c.show_notice()),
            None => ("pending", "", false),
        };
        json!({
            "layout": self.layout.as_str(),
            "region": self.region.as_str(),
            "selfTest": self.self_test,
            "opaquePage": self.opaque_page,
            "benchBusy": self.bench_busy,
            "samplePanels": self.sample_panels,
            "motionOverride": crate::session::motion_override(),
            "theme": match self.theme {
                Theme::Night => "night",
                Theme::Blueprint => "blueprint",
            },
            "reason": reason,
            "detail": detail,
            "notice": notice,
        })
        .to_string()
    }

    /// The initialization script that sets the configuration before the
    /// page's own scripts run.
    #[must_use]
    pub fn init_script(&self) -> String {
        format!("window.__ATLAS_SHELL__ = {};", self.json())
    }

    /// The script that replaces the configuration in a loaded page and
    /// tells it so.
    #[must_use]
    pub fn update_script(&self) -> String {
        format!(
            "window.__ATLAS_SHELL__ = {}; window.dispatchEvent(new Event(\"atlas-shell\"));",
            self.json()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::LayoutReason;

    fn parse(script: &str) -> serde_json::Value {
        let start = script.find('{').unwrap();
        let end = script.find("};").unwrap() + 1;
        serde_json::from_str(&script[start..end]).unwrap()
    }

    #[test]
    fn self_test_page() {
        let v = parse(&PageConfig::self_test(true).init_script());
        assert_eq!(v["layout"], "overlay");
        assert_eq!(v["region"], "full");
        assert_eq!(v["selfTest"], true);
        assert_eq!(v["opaquePage"], true);
        assert_eq!(v["reason"], "pending");
        assert_eq!(v["notice"], false);
    }

    #[test]
    fn docked_pages_carry_reason_and_notice() {
        let choice = LayoutChoice {
            mode: LayoutMode::Docked,
            reason: LayoutReason::SelfTestFailed("the webview is \"opaque\"\n</script>".into()),
        };
        let script = PageConfig::decided(&choice, Region::Rail, false).update_script();
        assert!(script.starts_with("window.__ATLAS_SHELL__ = {"));
        assert!(script.ends_with("window.dispatchEvent(new Event(\"atlas-shell\"));"));
        let v = parse(&script);
        assert_eq!(v["layout"], "docked");
        assert_eq!(v["region"], "rail");
        assert_eq!(v["selfTest"], false);
        assert_eq!(v["reason"], "self-test-failed");
        assert_eq!(v["detail"], "the webview is \"opaque\"\n</script>");
        assert_eq!(v["notice"], true);
    }

    #[test]
    fn forced_docked_has_no_notice() {
        let choice = LayoutChoice {
            mode: LayoutMode::Docked,
            reason: LayoutReason::Forced("--layout docked".into()),
        };
        let v = parse(&PageConfig::decided(&choice, Region::Inspector, false).init_script());
        assert_eq!(v["reason"], "forced");
        assert_eq!(v["notice"], false);
    }

    #[test]
    fn theme_is_night_unless_set() {
        let choice = LayoutChoice {
            mode: LayoutMode::Overlay,
            reason: LayoutReason::Forced("--layout overlay".into()),
        };
        let page = PageConfig::decided(&choice, Region::Full, false);
        assert_eq!(parse(&page.init_script())["theme"], "night");
        assert_eq!(
            parse(&PageConfig::self_test(false).init_script())["theme"],
            "night"
        );
        let blue = page.with_theme(Theme::Blueprint);
        assert_eq!(parse(&blue.init_script())["theme"], "blueprint");
        assert_eq!(parse(&blue.update_script())["theme"], "blueprint");
    }

    #[test]
    fn bench_busy_is_off_unless_asked() {
        let choice = LayoutChoice {
            mode: LayoutMode::Overlay,
            reason: LayoutReason::Forced("--bench shell-frame".into()),
        };
        let page = PageConfig::decided(&choice, Region::Full, false);
        assert_eq!(parse(&page.init_script())["benchBusy"], false);
        assert_eq!(
            parse(&PageConfig::self_test(false).init_script())["benchBusy"],
            false
        );
        let busy = page.with_bench_busy(true).update_script();
        assert_eq!(parse(&busy)["benchBusy"], true);
        assert_eq!(parse(&busy)["layout"], "overlay");
    }

    #[test]
    fn sample_panels_are_off_unless_asked() {
        let choice = LayoutChoice {
            mode: LayoutMode::Overlay,
            reason: LayoutReason::Forced("--overlay-check".into()),
        };
        let page = PageConfig::decided(&choice, Region::Full, false);
        assert_eq!(parse(&page.init_script())["samplePanels"], false);
        assert_eq!(
            parse(&PageConfig::self_test(false).init_script())["samplePanels"],
            false
        );
        let on = page.with_sample_panels(true);
        assert_eq!(parse(&on.init_script())["samplePanels"], true);
        assert_eq!(parse(&on.update_script())["samplePanels"], true);
    }

    #[test]
    fn labels_are_distinct() {
        let regions = [
            Region::Full,
            Region::TopBar,
            Region::Rail,
            Region::Inspector,
        ];
        assert_eq!(
            regions.map(Region::label),
            ["main", "topbar", "rail", "inspector"]
        );
        assert_eq!(
            regions.map(Region::as_str),
            ["full", "top", "rail", "inspector"]
        );
    }

    #[test]
    fn the_top_bar_page_names_its_region() {
        let choice = LayoutChoice {
            mode: LayoutMode::Docked,
            reason: LayoutReason::Forced("--layout docked".into()),
        };
        let v = parse(&PageConfig::decided(&choice, Region::TopBar, false).init_script());
        assert_eq!(v["layout"], "docked");
        assert_eq!(v["region"], "top");
        assert_eq!(v["notice"], false);
    }
}
