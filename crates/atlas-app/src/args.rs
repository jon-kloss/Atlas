//! Command-line options of the shell.

use crate::bench::{BenchArgs, BenchFlags};
use crate::layout::LayoutSetting;

/// How the native map and the webview are stacked in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layering {
    /// A bare window is created, the renderer attaches its surface first, and
    /// the webview is then added as a child of the window, so the webview is
    /// created above the map's layer (macOS) or swap chain (Windows).
    #[default]
    Child,
    /// The webview is the window's content and the renderer attaches its
    /// surface to the same window afterwards (the original plan of #11).
    Content,
}

impl Layering {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Child => "child",
            Self::Content => "content",
        }
    }
}

/// Parsed command line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Print the overlay-check facts at start-up and frame counts every few
    /// seconds, so a run on a real machine reports what it configured.
    pub overlay_check: bool,
    pub layering: Layering,
    /// Do not move the camera.
    pub no_orbit: bool,
    pub help: bool,
    /// `--layout`: force a layout, or `auto` (the default when neither this
    /// nor `ATLAS_LAYOUT` is set) to decide from the self-test.
    pub layout: Option<LayoutSetting>,
    /// Make the page opaque so the self-test fails on purpose (for testers).
    pub debug_opaque_page: bool,
    /// Let the self-test attempt a capture even where it may prompt for
    /// permission (macOS screen recording). Diagnostic only.
    pub self_test_capture: bool,
    /// `--bench shell-frame`: fly the scripted camera path inside the shell
    /// and write a report instead of running interactively (#14).
    pub bench: Option<BenchArgs>,
}

pub const USAGE: &str = "\
usage: atlas-app [--overlay-check] [--layering child|content] [--no-orbit]
                 [--layout auto|overlay|docked] [--debug-opaque-page]
                 [--self-test-capture]
       atlas-app --bench shell-frame --host-label <label> [--buildings N]
                 [--seed S] [--frames N] [--out <dir>] [--layering child|content]

  --overlay-check         print window, webview and surface facts at start-up
                          and frame counts every 5 seconds (to stderr)
  --layering child        bare window, map surface first, webview added as a
                          child above it (default)
  --layering content      webview as window content, map surface attached after
  --no-orbit              keep the camera still
  --layout auto           decide overlay or docked layout from the compositing
                          self-test (default; ATLAS_LAYOUT sets it too, the
                          flag wins)
  --layout overlay        force panels over the map
  --layout docked         force the map into its own rectangle between opaque
                          panels
  --debug-opaque-page     make the page opaque so the self-test fails (testing)
  --self-test-capture     on macOS, capture the window for the self-test even
                          without screen-recording permission (may prompt;
                          diagnostic only)
  --bench shell-frame     fly the scripted camera path of `atlas-bench frame`
                          inside the shell, twice (idle web layer, then one
                          panel animating), write <label>-shell-frame.json and
                          exit. Always measures the overlay layout with vsync
                          off; no layout or self-test flag applies
  --host-label <label>    machine label for the report (1 to 32 of a-z 0-9 -);
                          never the real host name. Needed with --bench
  --buildings N           buildings in the synthetic city (default 1000000)
  --seed S                city seed, decimal or 0x hex (default: the generator's)
  --frames N              frames per pass over the path (default 3600)
  --out <dir>             report folder (default docs/reports/m0)
  -h, --help              show this help";

impl Options {
    /// Parses the arguments after the program name. Unknown arguments are an
    /// error, except those starting with `-psn_` (macOS adds one when an app
    /// bundle is opened from Finder).
    pub fn parse<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut options = Self::default();
        let mut bench = BenchFlags::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let arg = arg.as_ref();
            match arg {
                "--overlay-check" => options.overlay_check = true,
                "--no-orbit" => options.no_orbit = true,
                "-h" | "--help" => options.help = true,
                "--debug-opaque-page" => options.debug_opaque_page = true,
                "--self-test-capture" => options.self_test_capture = true,
                "--layout" => {
                    let value = args.next().ok_or_else(|| {
                        "--layout needs a value: auto, overlay or docked".to_owned()
                    })?;
                    options.layout = Some(LayoutSetting::parse(value.as_ref())?);
                }
                _ if arg.starts_with("--layout=") => {
                    options.layout = Some(LayoutSetting::parse(&arg["--layout=".len()..])?);
                }
                "--layering" => {
                    let value = args
                        .next()
                        .ok_or_else(|| "--layering needs a value: child or content".to_owned())?;
                    options.layering = parse_layering(value.as_ref())?;
                }
                _ if arg.starts_with("--layering=") => {
                    options.layering = parse_layering(&arg["--layering=".len()..])?;
                }
                _ if bench.take(arg, &mut args)? => {}
                _ if arg.starts_with("-psn_") => {}
                _ => return Err(format!("unknown argument: {arg}")),
            }
        }
        if !options.help {
            options.bench = bench.finish(&options)?;
        }
        Ok(options)
    }
}

fn parse_layering(value: &str) -> Result<Layering, String> {
    match value {
        "child" => Ok(Layering::Child),
        "content" => Ok(Layering::Content),
        other => Err(format!(
            "unknown layering '{other}': expected child or content"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        Options::parse(args.iter().copied())
    }

    #[test]
    fn defaults() {
        let o = parse(&[]).unwrap();
        assert_eq!(o, Options::default());
        assert_eq!(o.layering, Layering::Child);
        assert!(!o.overlay_check);
    }

    #[test]
    fn flags_and_layering() {
        let o = parse(&["--overlay-check", "--layering", "content", "--no-orbit"]).unwrap();
        assert!(o.overlay_check && o.no_orbit);
        assert_eq!(o.layering, Layering::Content);
        assert_eq!(
            parse(&["--layering=child"]).unwrap().layering,
            Layering::Child
        );
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(parse(&["--layering"]).is_err());
        assert!(parse(&["--layering", "sideways"]).is_err());
        assert!(parse(&["--frobnicate"]).is_err());
        assert!(parse(&["extra"]).is_err());
    }

    #[test]
    fn layout_and_self_test_flags() {
        let o = parse(&["--layout", "docked", "--debug-opaque-page"]).unwrap();
        assert_eq!(o.layout, Some(LayoutSetting::Docked));
        assert!(o.debug_opaque_page && !o.self_test_capture);
        let o = parse(&["--layout=auto", "--self-test-capture"]).unwrap();
        assert_eq!(o.layout, Some(LayoutSetting::Auto));
        assert!(o.self_test_capture);
        assert_eq!(parse(&[]).unwrap().layout, None);
        assert!(parse(&["--layout"]).is_err());
        assert!(parse(&["--layout", "floating"]).is_err());
    }

    #[test]
    fn macos_process_serial_number_is_ignored() {
        assert_eq!(parse(&["-psn_0_12345"]).unwrap(), Options::default());
    }
}
