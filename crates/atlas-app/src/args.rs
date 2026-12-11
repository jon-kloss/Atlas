//! Command-line options of the shell.

use std::path::PathBuf;

use crate::input::message::TransportId;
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// Print the overlay-check facts at start-up and frame counts every few
    /// seconds, so a run on a real machine reports what it configured.
    pub overlay_check: bool,
    pub layering: Layering,
    /// Do not move the camera until the first input.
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
    /// How the page forwards input (#12).
    pub transport: TransportId,
    /// `--bench input`: measure input forwarding and write a report.
    pub bench: bool,
    pub host_label: Option<String>,
    pub out: Option<PathBuf>,
    /// Draw the tiled synthetic city with this many buildings instead of
    /// the small demo city.
    pub buildings: Option<u32>,
    pub real_secs: Option<u32>,
    pub synthetic_per_kind: Option<u32>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            overlay_check: false,
            layering: Layering::default(),
            no_orbit: false,
            help: false,
            layout: None,
            debug_opaque_page: false,
            self_test_capture: false,
            transport: TransportId::Invoke,
            bench: false,
            host_label: None,
            out: None,
            buildings: None,
            real_secs: None,
            synthetic_per_kind: None,
        }
    }
}

pub const USAGE: &str = "\
usage: atlas-app [--overlay-check] [--layering child|content] [--no-orbit]
                 [--layout auto|overlay|docked] [--debug-opaque-page]
                 [--self-test-capture]
                 [--transport invoke|post-message|websocket] [--buildings N]
       atlas-app --bench input --host-label <label> [--out <dir>]
                 [--real-secs N] [--synthetic N] [--buildings N] [--layering ...]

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
  --transport T           how the web layer forwards input: invoke (default,
                          Tauri IPC over fetch), post-message (Tauri IPC over
                          postMessage) or websocket (local socket, opt-in)
  --buildings N           draw the tiled synthetic city with N buildings
                          (default: a 20,000-building demo; 1,000,000 in bench)
  --bench input           measure input forwarding on every transport in turn
                          and write <label>-input.json
  --host-label L          report label, 1 to 32 of a-z 0-9 '-', never the
                          real hostname (bench only)
  --out DIR               report folder (default docs/reports/m0 when run in
                          the repository, else the current folder)
  --real-secs N           seconds of real input asked for per transport
                          (default 20, 0 skips it)
  --synthetic N           synthetic events per kind per transport (default
                          10000; fewer gives no verdict)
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
        let mut transport_given = false;
        let mut args = args.into_iter();
        let value = |args: &mut I::IntoIter, name: &str| -> Result<String, String> {
            args.next()
                .map(|v| v.as_ref().to_owned())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        while let Some(arg) = args.next() {
            let arg = arg.as_ref();
            match arg {
                "--transport" => {
                    transport_given = true;
                    let v = value(&mut args, arg)?;
                    options.transport = TransportId::parse(&v).ok_or_else(|| {
                        format!(
                            "unknown transport '{v}': expected invoke, post-message or websocket"
                        )
                    })?;
                }
                "--bench" => {
                    let v = value(&mut args, arg)?;
                    if v != "input" {
                        return Err(format!(
                            "unknown bench '{v}': the shell measures input only"
                        ));
                    }
                    options.bench = true;
                }
                "--host-label" => {
                    let v = value(&mut args, arg)?;
                    atlas_bench::validate_host_label(&v).map_err(|e| e.to_string())?;
                    options.host_label = Some(v);
                }
                "--out" => options.out = Some(PathBuf::from(value(&mut args, arg)?)),
                "--buildings" => options.buildings = Some(number(&value(&mut args, arg)?, arg)?),
                "--real-secs" => options.real_secs = Some(number(&value(&mut args, arg)?, arg)?),
                "--synthetic" => {
                    options.synthetic_per_kind = Some(number(&value(&mut args, arg)?, arg)?);
                }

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
                _ if arg.starts_with("-psn_") => {}
                _ => return Err(format!("unknown argument: {arg}")),
            }
        }
        if options.bench && transport_given {
            return Err("--bench input measures every transport in turn; drop --transport".into());
        }
        if options.bench && options.layout == Some(LayoutSetting::Docked) {
            return Err(
                "--bench input measures overlay layout (decision 0009); drop --layout docked"
                    .into(),
            );
        }
        if options.bench && options.host_label.is_none() {
            return Err("--bench input needs --host-label <label>".into());
        }
        if !options.bench
            && (options.host_label.is_some()
                || options.out.is_some()
                || options.real_secs.is_some()
                || options.synthetic_per_kind.is_some())
        {
            return Err(
                "--host-label, --out, --real-secs and --synthetic go with --bench input".into(),
            );
        }
        Ok(options)
    }
}

fn number(v: &str, name: &str) -> Result<u32, String> {
    v.parse()
        .map_err(|_| format!("{name} needs a whole number, got '{v}'"))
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
    fn transport_and_bench() {
        assert_eq!(parse(&[]).unwrap().transport, TransportId::Invoke);
        assert_eq!(
            parse(&["--transport", "post-message"]).unwrap().transport,
            TransportId::PostMessage
        );
        assert_eq!(
            parse(&["--transport", "websocket"]).unwrap().transport,
            TransportId::WebSocket
        );
        assert!(parse(&["--transport", "carrier-pigeon"]).is_err());
        let o = parse(&[
            "--bench",
            "input",
            "--host-label",
            "m1-mac",
            "--out",
            "x",
            "--real-secs",
            "0",
            "--synthetic",
            "500",
            "--buildings",
            "2000",
        ])
        .unwrap();
        assert!(o.bench);
        assert_eq!(o.host_label.as_deref(), Some("m1-mac"));
        assert_eq!(o.out, Some(PathBuf::from("x")));
        assert_eq!(
            (o.real_secs, o.synthetic_per_kind, o.buildings),
            (Some(0), Some(500), Some(2000))
        );
    }

    #[test]
    fn bench_input_is_checked() {
        assert!(parse(&["--bench", "input"]).is_err(), "needs a label");
        assert!(
            parse(&[
                "--bench",
                "input",
                "--host-label",
                "a",
                "--layout",
                "docked"
            ])
            .is_err()
        );
        assert!(
            parse(&[
                "--bench",
                "input",
                "--host-label",
                "a",
                "--transport",
                "websocket"
            ])
            .is_err()
        );
        assert!(parse(&["--bench", "frame", "--host-label", "a"]).is_err());
        assert!(parse(&["--bench", "input", "--host-label", "Bad Label"]).is_err());
        assert!(
            parse(&["--host-label", "a"]).is_err(),
            "label without bench"
        );
        assert!(parse(&["--real-secs", "5"]).is_err());
        assert!(parse(&["--buildings", "many"]).is_err());
        assert!(parse(&["--buildings", "-1"]).is_err());
        assert!(parse(&["--buildings"]).is_err());
        assert_eq!(parse(&["--buildings", "5"]).unwrap().buildings, Some(5));
    }

    #[test]
    fn macos_process_serial_number_is_ignored() {
        assert_eq!(parse(&["-psn_0_12345"]).unwrap(), Options::default());
    }
}
