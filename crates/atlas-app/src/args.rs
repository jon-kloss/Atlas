//! Command-line options of the shell.

use std::path::{Path, PathBuf};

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

/// What `--bench` measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchKind {
    /// Input forwarding and latency (#12).
    Input,
    /// The scripted camera path inside the shell (#14).
    ShellFrame,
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
    /// `--no-map`: start without the renderer (#124), for testing the
    /// interface where the map would hide the webviews.
    pub no_map: bool,
    /// `--show-frame-rate`: the status area shows the map's frame rate,
    /// updated once a second (#136). Without it no frame-rate event is sent.
    pub show_frame_rate: bool,
    pub help: bool,
    /// `--layout`: force a layout, or `auto` (the default when neither this
    /// nor `ATLAS_LAYOUT` is set) to decide from the self-test.
    pub layout: Option<LayoutSetting>,
    /// `--theme`: the start-up colour theme (#126). `ATLAS_THEME` sets it
    /// too; the shell stores the resolved choice here before it runs.
    pub theme: Option<atlas_api::Theme>,
    /// Make the page opaque so the self-test fails on purpose (for testers).
    pub debug_opaque_page: bool,
    /// Let the self-test attempt a capture even where it may prompt for
    /// permission (macOS screen recording). Diagnostic only.
    pub self_test_capture: bool,
    /// How the page forwards input (#12).
    pub transport: TransportId,
    /// `--bench input` or `--bench shell-frame`: measure and write a report.
    pub bench: Option<BenchKind>,
    pub host_label: Option<String>,
    pub out: Option<PathBuf>,
    /// Draw the tiled synthetic city with this many buildings instead of
    /// the small demo city.
    pub buildings: Option<u32>,
    pub real_secs: Option<u32>,
    pub synthetic_per_kind: Option<u32>,
    /// City seed (`--bench shell-frame`).
    pub seed: Option<u64>,
    /// Frames per pass over the path (`--bench shell-frame`).
    pub frames: Option<u32>,
    /// `--quality high|hdr|msaa|low` (`--bench shell-frame`, #228); `None` is
    /// the renderer's default.
    pub quality: Option<atlas_render::RenderQuality>,
    /// `--input-present-mode` (`--bench input` only, diagnostic, #50).
    pub input_present_mode: InputPresentMode,
    /// The swap-chain thread (#50, decision 0025): acquire and present the
    /// map's surface on their own thread, so the main thread never waits for
    /// the display. `None` is the default (on); `--no-surface-thread` gives
    /// `Some(false)` (diagnostic), `--surface-thread` `Some(true)` (the
    /// default, still accepted).
    pub surface_thread: Option<bool>,
    /// `--synthetic-rate N`: synthetic events per second (`--bench input`,
    /// diagnostic when not the default, #50).
    pub synthetic_rate: Option<u32>,
    /// `--no-catch-up`: the generator never sends overdue events in one
    /// burst (`--bench input`, diagnostic, #50).
    pub no_catch_up: bool,
    /// The folder to open (`atlas-app <folder>`, SDD 18.7 `atlas [path]`),
    /// as given: [`crate::repo::validate_root`] checks and canonicalises it.
    pub repo: Option<PathBuf>,
    /// `--editor <id>`: the editor "Open in editor" starts (#146).
    /// `ATLAS_EDITOR` sets it too; the flag wins. Validated at parse time.
    pub editor: Option<String>,
    /// `--scip <file>`: a SCIP index for the folder (#457), checked to be a
    /// readable file and made absolute at parse time. Needs the folder; it
    /// is remembered for that repository in the cache folder.
    pub scip: Option<PathBuf>,
}

/// How the map presents during `--bench input` (#50). `Vsync` is the
/// product's mode and the only one a gate run uses; `NoVsync` is a diagnostic
/// that shows whether waiting for the display delays forwarded input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputPresentMode {
    #[default]
    Vsync,
    NoVsync,
}

impl InputPresentMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vsync => "vsync",
            Self::NoVsync => "no-vsync",
        }
    }

    fn parse(v: &str) -> Result<Self, String> {
        match v {
            "vsync" => Ok(Self::Vsync),
            "no-vsync" => Ok(Self::NoVsync),
            other => Err(format!(
                "unknown input present mode '{other}': expected vsync or no-vsync"
            )),
        }
    }
}

impl Options {
    /// Whether the map acquires and presents on the swap-chain thread: the
    /// default (decision 0025) unless `--no-surface-thread`.
    #[must_use]
    pub fn uses_surface_thread(&self) -> bool {
        self.surface_thread.unwrap_or(true)
    }

    /// The non-default options of an input bench run, one slug each (#50).
    /// A run with any is a diagnostic run, never a gate run.
    #[must_use]
    pub fn diagnostic_slugs(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.uses_surface_thread() {
            out.push("nosurf".to_owned());
        }
        if self.input_present_mode != InputPresentMode::Vsync {
            out.push(self.input_present_mode.as_str().to_owned());
        }
        if let Some(rate) = self
            .synthetic_rate
            .filter(|r| *r != crate::input::bench::SYNTHETIC_RATE_HZ)
        {
            out.push(format!("r{rate}"));
        }
        if self.no_catch_up {
            out.push("nocatchup".to_owned());
        }
        out
    }

    /// True for `--bench input`.
    #[must_use]
    pub fn input_bench(&self) -> bool {
        self.bench == Some(BenchKind::Input)
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            overlay_check: false,
            layering: Layering::default(),
            no_orbit: false,
            no_map: false,
            show_frame_rate: false,
            help: false,
            layout: None,
            theme: None,
            debug_opaque_page: false,
            self_test_capture: false,
            transport: TransportId::Invoke,
            bench: None,
            host_label: None,
            out: None,
            buildings: None,
            real_secs: None,
            synthetic_per_kind: None,
            seed: None,
            frames: None,
            quality: None,
            input_present_mode: InputPresentMode::Vsync,
            surface_thread: None,
            synthetic_rate: None,
            no_catch_up: false,
            repo: None,
            editor: None,
            scip: None,
        }
    }
}

pub const USAGE: &str = "\
usage: atlas-app [<folder>] [--overlay-check] [--layering child|content]
                 [--no-orbit] [--no-map] [--show-frame-rate]
                 [--layout auto|overlay|docked] [--theme night|blueprint]
                 [--debug-opaque-page]
                 [--self-test-capture]
                 [--transport invoke|post-message|websocket] [--buildings N]
                 [--no-surface-thread] [--editor <id>] [--scip <file>]
       atlas-app --bench input --host-label <label> [--out <dir>]
                 [--real-secs N] [--synthetic N] [--buildings N] [--layering ...]
                 [--input-present-mode vsync|no-vsync] [--no-surface-thread]
                 [--synthetic-rate N] [--no-catch-up]
       atlas-app --bench shell-frame --host-label <label> [--buildings N]
                 [--seed S] [--frames N] [--quality high|hdr|msaa|low] [--out <dir>]
                 [--layering child|content]
       atlas-app --bench webmap-frame --host-label <label> [--buildings N]
                 [--seed S] [--frames N] [--size WxH] [--quality high|hdr|msaa|low]
                 [--out <dir>]

  <folder>                open this folder as a repository: index it in the
                          background and show it as a city (the cache folder
                          holds the index; nothing in the folder is written).
                          Not with --bench or --buildings
  --overlay-check         print window, webview and surface facts at start-up
                          and frame counts every 5 seconds (to stderr)
  --layering child        bare window, map surface first, webview added as a
                          child above it (default)
  --layering content      webview as window content, map surface attached after
  --no-orbit              keep the camera still
  --no-map                start without the map renderer: the page and its
                          commands only, in the overlay layout unless
                          --layout says otherwise (for testing the interface
                          where the map hides the webviews)
  --show-frame-rate       show the frame rate in the status area, updated once a
                          second
  --layout auto           decide overlay or docked layout from the compositing
                          self-test (default; ATLAS_LAYOUT sets it too, the
                          flag wins)
  --layout overlay        force panels over the map
  --layout docked         force the map into its own rectangle between opaque
                          panels
  --theme night|blueprint start with this colour theme (default night;
                          ATLAS_THEME sets it too, the flag wins)
  --editor <id>           the editor \"Open in editor\" starts (overrides settings;
                          ATLAS_EDITOR sets it too, the flag wins; an unknown
                          id exits 2 and lists the ids)
  --scip <file>           a SCIP index of the folder: the files it covers get
                          exact connections; remembered for the folder in the
                          cache folder, never in the folder (needs <folder>;
                          a file that cannot be read exits 2; the index is only
                          read, no indexer runs)
  --debug-opaque-page     make the page opaque so the self-test fails (testing)
  --self-test-capture     on macOS, capture the window for the self-test even
                          without screen-recording permission (may prompt;
                          diagnostic only)
  --transport T           how the web layer forwards input: invoke (default,
                          Tauri IPC over fetch), post-message (Tauri IPC over
                          postMessage) or websocket (local socket, opt-in)
  --no-surface-thread     get and present the map's frames on the main
                          thread instead of their own thread (diagnostic: by
                          default a swap-chain thread does it so the main
                          thread, which receives the forwarded input, never
                          waits for the display, #50; with --bench input the
                          report is a diagnostic run,
                          <label>-input-nosurf.json, which the gate
                          ignores). --surface-thread, the default, is still
                          accepted
  --buildings N           draw the tiled synthetic city with N buildings, at
                          most 100,000,000 (default: a 20,000-building demo;
                          1,000,000 in bench)
  --bench input           measure input forwarding on every transport in turn
                          and write <label>-input.json
  --bench shell-frame     fly the scripted camera path of `atlas-bench frame`
                          inside the shell, twice (idle web layer, then one
                          panel animating), write <label>-shell-frame.json and
                          exit. Always the overlay layout with vsync off; no
                          layout, transport or self-test flag applies
  --seed S                city seed, decimal or 0x hex (shell-frame; default:
                          the generator's)
  --frames N              frames per pass over the path, at most 10,000,000
                          (shell-frame; 3600)
  --quality Q             render quality: high (default), hdr, msaa or low, the M0
                          path (shell-frame, webmap-frame)
  --host-label L          report label, 1 to 32 of a-z 0-9 '-', never the
                          real hostname (bench only)
  --out DIR               report folder (default docs/reports/m0 when run in
                          the repository, else the current folder)
  --real-secs N           seconds of real input asked for per transport
                          (default 20, 0 skips it)
  --synthetic N           synthetic events per kind per transport (default
                          10000; fewer gives no verdict)
  --synthetic-rate N      input bench only: synthetic events per second,
                          1 to 10000 (default 1000; any other value is a
                          diagnostic run the gate ignores)
  --no-catch-up           input bench only: a late generator tick sends one
                          event and drops the overdue ones (counted) instead
                          of sending them all at once (diagnostic run)
  --input-present-mode M  input bench only: vsync (default, the gate run) or
                          no-vsync (diagnostic: present without waiting for
                          the display; the report is marked as a diagnostic
                          run, written as <label>-input-no-vsync.json, and
                          the gate ignores it)
  -h, --help              show this help";

impl Options {
    /// [`Options::parse`] over the raw arguments. An argument that is not
    /// valid UTF-8 can only be the folder (SDD 21: paths are bytes), so it
    /// is taken as the folder unchanged.
    pub fn parse_os(args: Vec<std::ffi::OsString>) -> Result<Self, String> {
        // The raw argument is parsed as a placeholder; it must land as the
        // folder, not as some flag's value.
        const RAW: &str = "\u{0}atlas-raw-folder";
        let mut raw = None;
        let mut text = Vec::with_capacity(args.len());
        for a in args {
            match a.into_string() {
                Ok(s) => text.push(s),
                Err(os) if raw.is_none() => {
                    raw = Some(PathBuf::from(os));
                    text.push(RAW.to_owned());
                }
                Err(_) => return Err("more than one folder given: open one at a time".into()),
            }
        }
        let mut options = Self::parse(text)?;
        // The editor choice is process-wide: the flag, else ATLAS_EDITOR.
        // Bench runs open no editor, so a stray ATLAS_EDITOR does not stop them.
        let env = std::env::var(crate::editor::EDITOR_ENV)
            .ok()
            .filter(|_| options.bench.is_none());
        let id = crate::editor::resolve_id(options.editor.as_deref(), env.as_deref())?;
        if options.editor.is_some() || env.is_some_and(|v| !v.trim().is_empty()) {
            options.editor = Some(id);
        }
        if let Some(path) = raw {
            if options.repo.as_deref() != Some(std::path::Path::new(RAW)) {
                return Err(
                    "an argument that is not valid UTF-8 is accepted only as the folder".into(),
                );
            }
            options.repo = Some(path);
        }
        // The SCIP index goes to the folder's first live index (#457),
        // which remembers it. A folder that cannot be read is reported by
        // the open itself.
        if let (Some(scip), Some(folder)) = (&options.scip, &options.repo)
            && let Ok(root) = crate::repo::validate_root(folder)
        {
            crate::repo::scip::request(Some(root), Some(scip.clone()));
        }
        Ok(options)
    }

    /// Parses the arguments after the program name. Unknown flags are an
    /// error, except those starting with `-psn_` (macOS adds one when an app
    /// bundle is opened from Finder). One argument that is not a flag is the
    /// folder to open.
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
                    if options.bench.is_some() {
                        return Err("--bench given twice: one bench per run".into());
                    }
                    options.bench = Some(match v.as_str() {
                        "input" => BenchKind::Input,
                        "shell-frame" => BenchKind::ShellFrame,
                        _ => {
                            return Err(format!(
                                "unknown bench '{v}': known benches are input, shell-frame and webmap-frame"
                            ));
                        }
                    });
                }
                "--host-label" => {
                    let v = value(&mut args, arg)?;
                    atlas_bench::validate_host_label(&v).map_err(|e| e.to_string())?;
                    options.host_label = Some(v);
                }
                "--out" => options.out = Some(PathBuf::from(value(&mut args, arg)?)),
                "--seed" => {
                    options.seed = Some(atlas_bench::parse_seed(&value(&mut args, arg)?)?);
                }
                "--frames" => {
                    let n = number(&value(&mut args, arg)?, arg)?;
                    options.frames = Some(capped(arg, n, atlas_bench::MAX_FRAMES)?);
                }
                "--quality" => {
                    options.quality = Some(atlas_bench::quality::parse_quality(&value(
                        &mut args, arg,
                    )?)?);
                }
                "--buildings" => {
                    let n = number(&value(&mut args, arg)?, arg)?;
                    options.buildings = Some(capped(arg, n, atlas_bench::MAX_BUILDINGS)?);
                }
                "--input-present-mode" => {
                    options.input_present_mode = InputPresentMode::parse(&value(&mut args, arg)?)?;
                }
                "--real-secs" => options.real_secs = Some(number(&value(&mut args, arg)?, arg)?),
                "--synthetic" => {
                    options.synthetic_per_kind = Some(number(&value(&mut args, arg)?, arg)?);
                }

                "--overlay-check" => options.overlay_check = true,
                "--surface-thread" | "--no-surface-thread" => {
                    let on = arg == "--surface-thread";
                    if options.surface_thread.is_some_and(|was| was != on) {
                        return Err(
                            "--surface-thread and --no-surface-thread contradict each other".into(),
                        );
                    }
                    options.surface_thread = Some(on);
                }
                "--no-catch-up" => options.no_catch_up = true,
                "--synthetic-rate" => {
                    let n = number(&value(&mut args, arg)?, arg)?;
                    options.synthetic_rate = Some(capped(arg, n, 10_000)?);
                }
                "--no-orbit" => options.no_orbit = true,
                "--no-map" => options.no_map = true,
                "--show-frame-rate" => options.show_frame_rate = true,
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
                "--theme" => {
                    let value = args
                        .next()
                        .ok_or_else(|| "--theme needs a value: night or blueprint".to_owned())?;
                    options.theme = Some(crate::theme::parse_theme(value.as_ref())?);
                }
                _ if arg.starts_with("--theme=") => {
                    options.theme = Some(crate::theme::parse_theme(&arg["--theme=".len()..])?);
                }
                "--scip" => {
                    let v = value(&mut args, arg)?;
                    options.scip = Some(crate::repo::scip::check_file(Path::new(&v))?);
                }
                _ if arg.starts_with("--scip=") => {
                    let v = &arg["--scip=".len()..];
                    options.scip = Some(crate::repo::scip::check_file(Path::new(v))?);
                }
                "--editor" => {
                    let v = value(&mut args, arg)?;
                    options.editor = Some(crate::editor::check_id(&v)?);
                }
                _ if arg.starts_with("--editor=") => {
                    options.editor = Some(crate::editor::check_id(&arg["--editor=".len()..])?);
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
                _ if arg.starts_with('-') => return Err(format!("unknown argument: {arg}")),
                _ => {
                    if options.repo.is_some() {
                        return Err("more than one folder given: open one at a time".into());
                    }
                    options.repo = Some(PathBuf::from(arg));
                }
            }
        }
        check_bench(&options, transport_given)?;
        check_repo(&options)?;
        Ok(options)
    }
}

/// Refuses a folder with the flags that draw something else.
fn check_repo(options: &Options) -> Result<(), String> {
    if options.repo.is_none() {
        if options.scip.is_some() {
            return Err(
                "--scip needs the folder it indexes: atlas-app <folder> --scip <file>".into(),
            );
        }
        return Ok(());
    }
    if options.bench.is_some() {
        return Err("a folder does not go with --bench: the benches draw their own city".into());
    }
    if options.buildings.is_some() {
        return Err("a folder does not go with --buildings: the city is the folder's".into());
    }
    Ok(())
}

/// Refuses flag combinations the chosen bench cannot honour.
fn check_bench(options: &Options, transport_given: bool) -> Result<(), String> {
    let Some(kind) = options.bench else {
        if options.input_present_mode != InputPresentMode::Vsync
            || options.synthetic_rate.is_some()
            || options.no_catch_up
        {
            return Err(
                "--input-present-mode, --synthetic-rate and --no-catch-up go with --bench input"
                    .into(),
            );
        }
        if options.host_label.is_some()
            || options.out.is_some()
            || options.real_secs.is_some()
            || options.synthetic_per_kind.is_some()
            || options.seed.is_some()
            || options.frames.is_some()
            || options.quality.is_some()
        {
            return Err(
                "--host-label, --out, --real-secs, --synthetic, --seed, --frames and --quality \
                 go with --bench"
                    .into(),
            );
        }
        return Ok(());
    };
    let name = match kind {
        BenchKind::Input => "input",
        BenchKind::ShellFrame => "shell-frame",
    };
    if options.no_map {
        return Err(format!("--bench {name} measures the map; drop --no-map"));
    }
    if options.host_label.is_none() {
        return Err(format!("--bench {name} needs --host-label <label>"));
    }
    if options.layout == Some(LayoutSetting::Docked) {
        return Err(format!(
            "--bench {name} measures overlay layout (decision 0009); drop --layout docked"
        ));
    }
    match kind {
        BenchKind::Input => {
            if transport_given {
                return Err(
                    "--bench input measures every transport in turn; drop --transport".into(),
                );
            }
            if options.seed.is_some() || options.frames.is_some() || options.quality.is_some() {
                return Err("--seed, --frames and --quality go with --bench shell-frame".into());
            }
        }
        BenchKind::ShellFrame => {
            if options.layout == Some(LayoutSetting::Auto) {
                return Err(
                    "--bench shell-frame measures the overlay layout: drop --layout, \
                            or use --layout overlay"
                        .into(),
                );
            }
            for (flag, set) in [
                ("--transport", transport_given),
                ("--debug-opaque-page", options.debug_opaque_page),
                ("--self-test-capture", options.self_test_capture),
                ("--no-orbit", options.no_orbit),
                ("--real-secs", options.real_secs.is_some()),
                ("--synthetic", options.synthetic_per_kind.is_some()),
                (
                    "--input-present-mode",
                    options.input_present_mode != InputPresentMode::Vsync,
                ),
                (
                    "--surface-thread or --no-surface-thread",
                    options.surface_thread.is_some(),
                ),
                ("--synthetic-rate", options.synthetic_rate.is_some()),
                ("--no-catch-up", options.no_catch_up),
            ] {
                if set {
                    return Err(format!("{flag} does not apply with --bench shell-frame"));
                }
            }
            if options.buildings == Some(0) {
                return Err("--buildings must be at least 1".into());
            }
            if options.frames == Some(0) {
                return Err("--frames must be at least 1".into());
            }
        }
    }
    Ok(())
}

/// Refuses a count outside `1..=max`, with the bounds in the message (#46).
fn capped(name: &str, n: u32, max: u32) -> Result<u32, String> {
    if !(1..=max).contains(&n) {
        Err(format!("{name} must be 1 to {max}, got {n}"))
    } else {
        Ok(n)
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
    fn input_present_mode() {
        assert_eq!(
            parse(&["--bench", "input", "--host-label", "m"])
                .unwrap()
                .input_present_mode,
            InputPresentMode::Vsync
        );
        let o = parse(&[
            "--bench",
            "input",
            "--host-label",
            "m",
            "--input-present-mode",
            "no-vsync",
        ])
        .unwrap();
        assert_eq!(o.input_present_mode, InputPresentMode::NoVsync);
        assert_eq!(o.input_present_mode.as_str(), "no-vsync");
        assert_eq!(o.diagnostic_slugs(), vec!["no-vsync".to_owned()]);
        assert!(Options::default().diagnostic_slugs().is_empty());
        let vsync = [
            "--bench",
            "input",
            "--host-label",
            "m",
            "--input-present-mode",
            "vsync",
        ];
        assert_eq!(
            parse(&vsync).unwrap().input_present_mode,
            InputPresentMode::Vsync
        );
        let bad = [
            "--bench",
            "input",
            "--host-label",
            "m",
            "--input-present-mode",
            "fast",
        ];
        assert!(
            parse(&bad)
                .unwrap_err()
                .contains("expected vsync or no-vsync")
        );
        assert!(parse(&["--input-present-mode", "no-vsync"]).is_err());
        let shell = [
            "--bench",
            "shell-frame",
            "--host-label",
            "m",
            "--input-present-mode",
            "no-vsync",
        ];
        assert!(parse(&shell).is_err());
    }

    #[test]
    fn synthetic_pacing_options() {
        let base = ["--bench", "input", "--host-label", "m"];
        let with = |extra: &[&str]| {
            let mut v = base.to_vec();
            v.extend_from_slice(extra);
            parse(&v)
        };
        let o = with(&["--synthetic-rate", "120", "--no-catch-up"]).unwrap();
        assert_eq!(o.synthetic_rate, Some(120));
        assert!(o.no_catch_up);
        assert_eq!(o.diagnostic_slugs(), ["r120", "nocatchup"]);
        // The default rate given explicitly is still a gate run.
        let o = with(&["--synthetic-rate", "1000"]).unwrap();
        assert!(o.diagnostic_slugs().is_empty());
        assert!(with(&["--synthetic-rate", "0"]).is_err());
        assert!(with(&["--synthetic-rate", "10001"]).is_err());
        assert!(parse(&["--no-catch-up"]).is_err());
        assert!(parse(&["--synthetic-rate", "120"]).is_err());
        assert!(
            parse(&[
                "--bench",
                "shell-frame",
                "--host-label",
                "m",
                "--no-catch-up"
            ])
            .is_err()
        );
    }

    /// Every combination of diagnostic options gives a file name the report
    /// writer accepts (a run must not fail only when it writes, #50).
    #[test]
    fn the_longest_diagnostic_file_name_is_valid() {
        let o = parse(&[
            "--bench",
            "input",
            "--host-label",
            "m",
            "--no-surface-thread",
            "--input-present-mode",
            "no-vsync",
            "--synthetic-rate",
            "10000",
            "--no-catch-up",
        ])
        .unwrap();
        let variant = o.diagnostic_slugs().join("-");
        assert_eq!(variant, "nosurf-no-vsync-r10000-nocatchup");
        let mut r = atlas_bench::Context::new("m").unwrap().new_report("input");
        r.host_label = "m".into();
        let dir = std::env::temp_dir().join(format!("atlas-args-variant-{}", std::process::id()));
        let path = r.write_variant(&dir, Some(&variant)).unwrap();
        assert!(path.ends_with("m-input-nosurf-no-vsync-r10000-nocatchup.json"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn surface_thread_is_the_default_and_can_be_turned_off() {
        let d = Options::default();
        assert!(d.uses_surface_thread());
        assert!(d.diagnostic_slugs().is_empty());
        let bench = ["--bench", "input", "--host-label", "m"];
        let with = |extra: &[&str]| {
            let mut v = bench.to_vec();
            v.extend_from_slice(extra);
            parse(&v)
        };
        // The default run is the gate run.
        let o = with(&[]).unwrap();
        assert!(o.uses_surface_thread());
        assert!(o.diagnostic_slugs().is_empty());
        // --surface-thread is still accepted and changes nothing.
        let o = with(&["--surface-thread"]).unwrap();
        assert!(o.uses_surface_thread());
        assert!(o.diagnostic_slugs().is_empty());
        // Turned off: a diagnostic run.
        let o = with(&["--no-surface-thread", "--input-present-mode", "no-vsync"]).unwrap();
        assert!(!o.uses_surface_thread());
        assert_eq!(o.diagnostic_slugs(), ["nosurf", "no-vsync"]);
        assert!(
            !parse(&["--no-surface-thread"])
                .unwrap()
                .uses_surface_thread()
        );
        assert!(
            parse(&["--surface-thread", "--no-surface-thread"])
                .unwrap_err()
                .contains("contradict")
        );
        // The shell-frame bench never uses it, so neither flag applies.
        for flag in ["--surface-thread", "--no-surface-thread"] {
            assert!(parse(&["--bench", "shell-frame", "--host-label", "m", flag]).is_err());
        }
        // Not a bench-only flag.
        assert!(parse(&["--surface-thread", "--overlay-check"]).is_ok());
    }

    #[test]
    fn show_frame_rate() {
        assert!(!parse(&[]).unwrap().show_frame_rate);
        assert!(parse(&["--show-frame-rate"]).unwrap().show_frame_rate);
        assert!(USAGE.contains("--show-frame-rate"));
    }

    #[test]
    fn no_map() {
        assert!(!parse(&[]).unwrap().no_map);
        let o = parse(&["--no-map"]).unwrap();
        assert!(o.no_map);
        assert!(parse(&["--no-map", "--layout", "docked"]).unwrap().no_map);
        assert!(USAGE.contains("--no-map"));
        for bench in ["input", "shell-frame"] {
            let err = parse(&["--bench", bench, "--host-label", "m", "--no-map"]).unwrap_err();
            assert!(err.contains("--no-map"), "{err}");
        }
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
        // One folder is the repository to open (#125); a second is refused.
        assert!(parse(&["one", "two"]).is_err());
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
        assert_eq!(o.bench, Some(BenchKind::Input));
        assert_eq!(o.host_label.as_deref(), Some("m1-mac"));
        assert_eq!(o.out, Some(PathBuf::from("x")));
        assert_eq!(
            (o.real_secs, o.synthetic_per_kind, o.buildings),
            (Some(0), Some(500), Some(2000))
        );
    }

    #[test]
    fn unknown_bench_names_every_known_bench() {
        let e = parse(&["--bench", "nosuch", "--host-label", "a"]).unwrap_err();
        for name in ["'nosuch'", "input", "shell-frame", "webmap-frame"] {
            assert!(e.contains(name), "{e}");
        }
        assert!(USAGE.contains("--bench webmap-frame"));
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
    fn bench_shell_frame_is_checked() {
        let ok = ["--bench", "shell-frame", "--host-label", "a"];
        let o = parse(&ok).unwrap();
        assert_eq!(o.bench, Some(BenchKind::ShellFrame));
        let o = parse(&[
            "--bench",
            "shell-frame",
            "--host-label",
            "a",
            "--seed",
            "0x2a",
            "--frames",
            "120",
            "--buildings",
            "2000",
            "--layout",
            "overlay",
        ])
        .unwrap();
        assert_eq!(
            (o.seed, o.frames, o.buildings),
            (Some(42), Some(120), Some(2000))
        );
        let bad: &[&[&str]] = &[
            &["--bench", "shell-frame"],
            &["--bench", "shell-frame", "--host-label", "My Mac"],
            &[
                "--bench",
                "shell-frame",
                "--host-label",
                "a",
                "--frames",
                "0",
            ],
            &[
                "--bench",
                "shell-frame",
                "--host-label",
                "a",
                "--frames",
                "-1",
            ],
            &[
                "--bench",
                "shell-frame",
                "--host-label",
                "a",
                "--buildings",
                "0",
            ],
            &[
                "--bench",
                "shell-frame",
                "--host-label",
                "a",
                "--seed",
                "zz",
            ],
            &[
                "--bench",
                "shell-frame",
                "--host-label",
                "a",
                "--layout",
                "docked",
            ],
            &[
                "--bench",
                "shell-frame",
                "--host-label",
                "a",
                "--layout",
                "auto",
            ],
            &[
                "--bench",
                "shell-frame",
                "--host-label",
                "a",
                "--debug-opaque-page",
            ],
            &[
                "--bench",
                "shell-frame",
                "--host-label",
                "a",
                "--self-test-capture",
            ],
            &["--bench", "shell-frame", "--host-label", "a", "--no-orbit"],
            &[
                "--bench",
                "shell-frame",
                "--host-label",
                "a",
                "--transport",
                "invoke",
            ],
            &[
                "--bench",
                "shell-frame",
                "--host-label",
                "a",
                "--real-secs",
                "1",
            ],
            &["--bench", "input", "--host-label", "a", "--frames", "5"],
            &["--seed", "1"],
            &["--frames", "5"],
        ];
        for args in bad {
            assert!(parse(args).is_err(), "{args:?} should be refused");
        }
    }

    #[test]
    fn two_bench_flags_are_a_usage_error() {
        for args in [
            &[
                "--bench",
                "input",
                "--bench",
                "shell-frame",
                "--host-label",
                "x",
            ][..],
            &[
                "--bench",
                "shell-frame",
                "--bench",
                "input",
                "--host-label",
                "x",
            ],
            &["--bench", "input", "--bench", "input", "--host-label", "x"],
        ] {
            let e = parse(args).unwrap_err();
            assert!(e.contains("twice"), "{args:?}: {e}");
        }
    }

    #[test]
    fn huge_counts_name_the_bound() {
        let ok = ["--bench", "shell-frame", "--host-label", "a"];
        for (flag, max) in [("--buildings", "100000000"), ("--frames", "10000000")] {
            let mut a = ok.to_vec();
            a.extend([flag, max]);
            assert!(parse(&a).is_ok(), "{flag} at the cap");
            for bad in ["4294967295", "100000001"] {
                let mut a = ok.to_vec();
                a.extend([flag, bad]);
                let e = parse(&a).unwrap_err();
                assert!(e.contains(" to ") && e.contains(flag), "{e}");
            }
        }
        assert!(parse(&["--buildings", "4294967295"]).is_err());
        assert!(parse(&["--buildings", "0"]).is_err());
        assert!(parse(&["--frames", "0"]).is_err());
        assert!(USAGE.contains("100,000,000") && USAGE.contains("10,000,000"));
    }

    #[test]
    fn macos_process_serial_number_is_ignored() {
        assert_eq!(parse(&["-psn_0_12345"]).unwrap(), Options::default());
    }

    #[test]
    fn scip_takes_a_readable_file_and_needs_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("index.scip");
        std::fs::write(&f, b"x").unwrap();
        let fs = f.to_str().unwrap();
        let o = parse(&["some/folder", "--scip", fs]).unwrap();
        assert_eq!(o.scip, Some(f.canonicalize().unwrap()));
        let o = parse(&[&format!("--scip={fs}"), "some/folder"]).unwrap();
        assert_eq!(o.scip, Some(f.canonicalize().unwrap()));
        let e = parse(&["--scip", fs]).unwrap_err();
        assert!(e.contains("needs the folder"), "{e}");
        let missing = dir.path().join("none.scip");
        let e = parse(&["some/folder", "--scip", missing.to_str().unwrap()]).unwrap_err();
        assert!(e.contains("cannot read the SCIP index"), "{e}");
        let e = parse(&["some/folder", "--scip", dir.path().to_str().unwrap()]).unwrap_err();
        assert!(e.contains("not a file"), "{e}");
        assert!(parse(&["some/folder", "--scip"]).is_err());
        assert!(USAGE.contains("--scip <file>"));
    }

    #[test]
    fn a_folder_is_the_repository_to_open() {
        let o = parse(&["some/folder", "--no-map"]).unwrap();
        assert_eq!(o.repo, Some(PathBuf::from("some/folder")));
        assert!(o.no_map);
        let o = parse(&["--no-orbit", "."]).unwrap();
        assert_eq!(o.repo, Some(PathBuf::from(".")));
        assert_eq!(parse(&[]).unwrap().repo, None);
        // A word that looks like a flag is still a flag.
        assert!(parse(&["-x"]).is_err());
    }

    #[test]
    fn a_folder_with_a_bench_or_synthetic_city_is_refused() {
        let e = parse(&["r", "--bench", "input", "--host-label", "m"]).unwrap_err();
        assert!(e.contains("--bench"), "{e}");
        let e = parse(&["r", "--buildings", "10"]).unwrap_err();
        assert!(e.contains("--buildings"), "{e}");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_need_not_be_utf8() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        let raw = OsString::from_vec(b"caf\xe9".to_vec());
        let o = Options::parse_os(vec![raw.clone(), OsString::from("--no-map")]).unwrap();
        assert_eq!(o.repo, Some(PathBuf::from(raw.clone())));
        assert!(o.no_map);
        assert!(Options::parse_os(vec![raw.clone(), OsString::from("x")]).is_err());
        // Never a flag's value.
        let e = Options::parse_os(vec![
            OsString::from("--bench"),
            OsString::from("input"),
            OsString::from("--host-label"),
            OsString::from("m"),
            OsString::from("--out"),
            raw.clone(),
        ])
        .unwrap_err();
        assert!(e.contains("only as the folder"), "{e}");
        assert!(
            Options::parse_os(vec![
                raw,
                OsString::from("--buildings"),
                OsString::from("5")
            ])
            .is_err()
        );
    }

    #[test]
    fn editor_flag_takes_a_known_row_only() {
        assert_eq!(
            Options::parse(["--editor", "zed"])
                .unwrap()
                .editor
                .as_deref(),
            Some("zed")
        );
        assert_eq!(
            Options::parse(["--editor=Cursor"])
                .unwrap()
                .editor
                .as_deref(),
            Some("cursor")
        );
        let e = Options::parse(["--editor", "notepad"]).unwrap_err();
        assert!(e.contains("vscode") && e.contains("zed"), "{e}");
        assert!(Options::parse(["--editor"]).is_err());
        assert_eq!(Options::parse(["--no-map"]).unwrap().editor, None);
    }
}
