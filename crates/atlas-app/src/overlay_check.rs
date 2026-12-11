//! The `--overlay-check` report: facts about the window, webview and surface
//! printed at start-up, and frame counts printed every few seconds.
//!
//! A cloud session cannot see the window, and the compositing self-test is a
//! later story (#13), so a run on a real machine reports what was actually
//! configured. Formatting is kept here, apart from Tauri, so it is tested.

use std::fmt::Write as _;

use atlas_render::{FrameSkip, FrameStats};

/// What the shell configured, as far as it can know. Values the platform
/// does not report back at run time are taken from the configuration and
/// marked so.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayFacts {
    pub os: &'static str,
    pub layering: &'static str,
    /// `transparent` from `tauri.conf.json`; Tauri has no run-time getter.
    pub window_transparent_config: bool,
    pub decorated: Option<bool>,
    /// The webview background as configured. Tauri has no run-time getter.
    pub webview_background_config: String,
    pub adapter: String,
    pub backend: String,
    pub device_type: String,
    pub surface_format: String,
    pub view_format: String,
    pub alpha_mode: String,
    pub present_mode: String,
    /// Surface size in physical pixels (decision 0002).
    pub surface_size: (u32, u32),
    pub scale_factor: Option<f64>,
    /// Set when the renderer could not start; the other surface fields are
    /// then "none".
    pub renderer_error: Option<String>,
}

impl OverlayFacts {
    /// One line, `key=value` pairs separated by spaces; values with spaces
    /// are quoted.
    #[must_use]
    pub fn line(&self) -> String {
        let mut out = String::from("atlas overlay-check:");
        let mut put = |key: &str, value: &str| {
            // Keep the report on one line and its quoting unambiguous.
            let value = value.replace(['\n', '\r'], " ").replace('"', "'");
            let value = value.as_str();
            if value.contains(' ') || value.is_empty() {
                let _ = write!(out, " {key}=\"{value}\"");
            } else {
                let _ = write!(out, " {key}={value}");
            }
        };
        let opt = |v: Option<bool>| v.map_or_else(|| "unknown".to_owned(), |b| b.to_string());
        put("os", self.os);
        put("layering", self.layering);
        put(
            "window.transparent(config)",
            &self.window_transparent_config.to_string(),
        );
        put("window.decorated", &opt(self.decorated));
        put(
            "webview.background(config)",
            &self.webview_background_config,
        );
        put("adapter", &self.adapter);
        put("backend", &self.backend);
        put("device_type", &self.device_type);
        put("surface.format", &self.surface_format);
        put("surface.view_format", &self.view_format);
        put("surface.alpha_mode", &self.alpha_mode);
        put("surface.present_mode", &self.present_mode);
        put(
            "surface.size_px",
            &format!("{}x{}", self.surface_size.0, self.surface_size.1),
        );
        put(
            "scale_factor",
            &self
                .scale_factor
                .map_or_else(|| "unknown".to_owned(), |s| s.to_string()),
        );
        put("renderer", self.renderer_error.as_deref().unwrap_or("ok"));
        out
    }
}

/// Frame counts between two reports.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameCounter {
    pub drawn: u32,
    pub zero_size: u32,
    pub occluded: u32,
    pub timeout: u32,
    pub reconfigured: u32,
    pub recreated: u32,
    pub surface_lost: u32,
    pub validation: u32,
    pub oversize: u32,
    pub resizes: u32,
    pub encode_ms_total: f64,
    pub last_instances: u32,
    pub last_draw_calls: u32,
}

/// The report name of a skipped frame's reason, as in the frame counts.
#[must_use]
pub fn skip_name(skip: FrameSkip) -> &'static str {
    match skip {
        FrameSkip::ZeroSize => "zero_size",
        FrameSkip::Occluded => "occluded",
        FrameSkip::Timeout => "timeout",
        FrameSkip::Reconfigured => "reconfigured",
        FrameSkip::Recreated => "recreated",
        FrameSkip::SurfaceLost => "surface_lost",
        FrameSkip::Validation => "validation",
        FrameSkip::Oversize => "oversize",
    }
}

impl FrameCounter {
    pub fn record(&mut self, stats: &FrameStats) {
        match stats.skipped {
            None => {
                self.drawn += 1;
                self.encode_ms_total += stats.cpu_encode_ms;
                self.last_instances = stats.instances;
                self.last_draw_calls = stats.draw_calls;
            }
            Some(FrameSkip::ZeroSize) => self.zero_size += 1,
            Some(FrameSkip::Occluded) => self.occluded += 1,
            Some(FrameSkip::Timeout) => self.timeout += 1,
            Some(FrameSkip::Reconfigured) => self.reconfigured += 1,
            Some(FrameSkip::Recreated) => self.recreated += 1,
            Some(FrameSkip::SurfaceLost) => self.surface_lost += 1,
            Some(FrameSkip::Validation) => self.validation += 1,
            Some(FrameSkip::Oversize) => self.oversize += 1,
        }
    }

    /// One report line for a window of `secs` seconds. Frame rate here is
    /// paced by vsync and the wake-up timer; it is not a benchmark.
    #[must_use]
    pub fn line(&self, secs: f64) -> String {
        let fps = if secs > 0.0 {
            f64::from(self.drawn) / secs
        } else {
            0.0
        };
        let encode = if self.drawn > 0 {
            self.encode_ms_total / f64::from(self.drawn)
        } else {
            0.0
        };
        format!(
            "atlas overlay-check: frames drawn={} ({fps:.1}/s over {secs:.1} s) \
             skipped zero_size={} occluded={} timeout={} reconfigured={} recreated={} \
             surface_lost={} validation={} oversize={} resizes={} instances={} draw_calls={} \
             cpu_encode_ms_avg={encode:.3}",
            self.drawn,
            self.zero_size,
            self.occluded,
            self.timeout,
            self.reconfigured,
            self.recreated,
            self.surface_lost,
            self.validation,
            self.oversize,
            self.resizes,
            self.last_instances,
            self.last_draw_calls,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> OverlayFacts {
        OverlayFacts {
            os: "macos",
            layering: "child",
            window_transparent_config: true,
            decorated: Some(true),
            webview_background_config: "transparent".into(),
            adapter: "Apple M1".into(),
            backend: "Metal".into(),
            device_type: "IntegratedGpu".into(),
            surface_format: "Bgra8UnormSrgb".into(),
            view_format: "Bgra8UnormSrgb".into(),
            alpha_mode: "Opaque".into(),
            present_mode: "Fifo".into(),
            surface_size: (2560, 1600),
            scale_factor: Some(2.0),
            renderer_error: None,
        }
    }

    #[test]
    fn facts_line_lists_every_fact() {
        let line = facts().line();
        for needle in [
            "os=macos",
            "layering=child",
            "window.transparent(config)=true",
            "window.decorated=true",
            "webview.background(config)=transparent",
            "adapter=\"Apple M1\"",
            "backend=Metal",
            "surface.format=Bgra8UnormSrgb",
            "surface.alpha_mode=Opaque",
            "surface.present_mode=Fifo",
            "surface.size_px=2560x1600",
            "scale_factor=2",
            "renderer=ok",
        ] {
            assert!(line.contains(needle), "{needle} missing from {line}");
        }
    }

    #[test]
    fn renderer_failure_is_reported() {
        let mut f = facts();
        f.renderer_error = Some("no graphics \"adapter\"\nsecond line".into());
        f.decorated = None;
        let line = f.line();
        assert!(
            line.contains("renderer=\"no graphics 'adapter' second line\""),
            "{line}"
        );
        assert!(!line.contains('\n'), "{line}");
        assert!(line.contains("window.decorated=unknown"), "{line}");
    }

    #[test]
    fn counter_sorts_frames_by_outcome() {
        let mut c = FrameCounter::default();
        let drawn = FrameStats {
            instances: 10,
            draw_calls: 3,
            cpu_encode_ms: 0.5,
            skipped: None,
            ..FrameStats::default()
        };
        c.record(&drawn);
        c.record(&drawn);
        c.record(&FrameStats {
            skipped: Some(FrameSkip::Occluded),
            ..FrameStats::default()
        });
        c.record(&FrameStats {
            skipped: Some(FrameSkip::Reconfigured),
            ..FrameStats::default()
        });
        assert_eq!((c.drawn, c.occluded, c.reconfigured), (2, 1, 1));
        let line = c.line(2.0);
        assert!(line.contains("frames drawn=2 (1.0/s"), "{line}");
        assert!(line.contains("instances=10 draw_calls=3"), "{line}");
        assert!(line.contains("cpu_encode_ms_avg=0.500"), "{line}");
    }

    #[test]
    fn empty_counter_line_has_no_nan() {
        let line = FrameCounter::default().line(0.0);
        assert!(!line.contains("NaN"), "{line}");
    }
}
