//! Command-line options of the shell.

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Print the overlay-check facts at start-up and frame counts every few
    /// seconds, so a run on a real machine reports what it configured.
    pub overlay_check: bool,
    pub layering: Layering,
    /// Do not move the camera.
    pub no_orbit: bool,
    pub help: bool,
}

pub const USAGE: &str = "\
usage: atlas-app [--overlay-check] [--layering child|content] [--no-orbit]

  --overlay-check         print window, webview and surface facts at start-up
                          and frame counts every 5 seconds (to stderr)
  --layering child        bare window, map surface first, webview added as a
                          child above it (default)
  --layering content      webview as window content, map surface attached after
  --no-orbit              keep the camera still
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
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let arg = arg.as_ref();
            match arg {
                "--overlay-check" => options.overlay_check = true,
                "--no-orbit" => options.no_orbit = true,
                "-h" | "--help" => options.help = true,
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
    fn macos_process_serial_number_is_ignored() {
        assert_eq!(parse(&["-psn_0_12345"]).unwrap(), Options::default());
    }
}
