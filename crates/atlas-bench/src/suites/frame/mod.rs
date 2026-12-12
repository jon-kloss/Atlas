//! `frame`: flies the scripted camera path ([`atlas_scene::camera_path`])
//! over the synthetic city through tile selection and the real renderer, and
//! records frame times (SDD 19 "Frame capture", SDD 23.1, decision 0002).
//!
//! ```text
//! atlas-bench frame --host-label <l> [--buildings 1000000] [--seed S]
//!     [--size 2560x1440] [--mode window|offscreen|both] [--frames 3600]
//! ```
//!
//! Each mode renders the whole path once as warm-up, then measures a second
//! pass. City generation and scene building are timed separately and never
//! count in frame times.
//!
//! - **Window:** a winit window whose inner size must be exactly `--size` in
//!   physical pixels, presenting without vsync where the surface allows it.
//!   The present mode actually used goes into the report; `Fifo` makes the
//!   windowed verdict `fail` with a "not valid" note. If neither a decorated
//!   nor a borderless window gets the size, the run is measured at the size
//!   the surface really has, the report says so and gives no gate verdict.
//!   The run is abandoned, with a note, if the window is resized, minimised,
//!   covered or closed.
//! - **Offscreen:** a texture of `--size`; every frame waits for the GPU, so
//!   the time includes GPU work and no compositor can pace it. With
//!   timestamp queries the map pass GPU time is recorded too.
//!
//! Writes `<label>-frame.json` and `<label>-frame-times.csv` (one row per
//! frame) into the output folder. Without a graphics adapter the report says
//! "skipped: no adapter", unless `ATLAS_REQUIRE_ADAPTER=1` makes that an
//! error.

pub mod gate;
pub mod shell;

use std::time::Instant;

use anyhow::{Context as _, Result, bail};
use atlas_layout::SyntheticParams;
use atlas_render::synthetic::synthetic_scene;
use atlas_render::{
    AdapterInfo, FrameSkip, MapCamera, MapRenderer, PhysicalSize, RenderError, RenderQuality,
    RenderTarget, Renderer, RendererOptions,
};
use atlas_scene::{DEFAULT_FRAMES, DiffBatch, SceneData, path_hash, poses};
use glam::DVec2;

pub use gate::FrameMode;
use gate::{Adapter, FrameRun, ModeRun, Outcome, Samples};

use crate::quality::render_info;
use crate::{Context, Report, Suite};

pub struct Frame;

/// Parses `WIDTHxHEIGHT`, each side 1 or more.
pub fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let bad = || format!("invalid size {s:?}: use WIDTHxHEIGHT in physical pixels, e.g. 2560x1440");
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(bad)?;
    let w: u32 = w.trim().parse().map_err(|_| bad())?;
    let h: u32 = h.trim().parse().map_err(|_| bad())?;
    if w == 0 || h == 0 {
        return Err(bad());
    }
    Ok((w, h))
}

/// Parses `window`, `offscreen` or `both`.
pub fn parse_mode(s: &str) -> Result<FrameMode, String> {
    match s {
        "window" => Ok(FrameMode::Window),
        "offscreen" => Ok(FrameMode::Offscreen),
        "both" => Ok(FrameMode::Both),
        _ => Err(format!("invalid mode {s:?}: use window, offscreen or both")),
    }
}

/// The run's settings after defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub buildings: u32,
    pub seed: u64,
    pub size: (u32, u32),
    pub mode: FrameMode,
    pub frames: u32,
    /// `--quality`; `None` is the renderer's default.
    pub quality: Option<atlas_render::RenderQuality>,
}

impl Settings {
    pub fn from_context(ctx: &Context) -> Result<Self> {
        let o = &ctx.options;
        let s = Self {
            buildings: o.buildings.unwrap_or(gate::GATE_BUILDINGS),
            seed: o.seed.unwrap_or(SyntheticParams::default().seed),
            size: o.size.unwrap_or(gate::GATE_SIZE),
            mode: o.mode.unwrap_or(FrameMode::Both),
            frames: o.frames.unwrap_or(DEFAULT_FRAMES),
            quality: o.quality,
        };
        if s.frames == 0 {
            bail!("--frames must be at least 1");
        }
        if s.size.0 == 0 || s.size.1 == 0 {
            bail!("--size must be at least 1x1");
        }
        Ok(s)
    }
}

/// Adapter facts from the renderer's adapter info.
pub fn adapter_of(info: &AdapterInfo) -> Adapter {
    Adapter {
        name: info.name.clone(),
        vendor: info.vendor,
        device: info.device,
        device_type: format!("{:?}", info.device_type),
        backend: format!("{:?}", info.backend),
        driver: info.driver.clone(),
        driver_info: info.driver_info.clone(),
    }
}

fn require_adapter() -> bool {
    std::env::var("ATLAS_REQUIRE_ADAPTER").as_deref() == Ok("1")
}

/// A renderer start failure as a mode outcome, or an error when an adapter
/// is required.
fn start_failure(mode: &str, e: &RenderError) -> Result<ModeRun> {
    match e {
        RenderError::NoAdapter(_) | RenderError::RequestDevice(_) => {
            if require_adapter() {
                bail!("ATLAS_REQUIRE_ADAPTER=1 but no usable adapter ({mode}): {e}");
            }
            eprintln!("{mode}: skipped: no adapter ({e})");
            Ok(ModeRun::aborted(format!("skipped: no adapter ({e})")))
        }
        _ => Ok(ModeRun::aborted(format!("the renderer did not start: {e}"))),
    }
}

/// Hash of the scripted path for a city of `extent` and `frames` frames: the
/// value `params.path_hash` carries in every report that flew the path.
pub fn path_hash_of(extent: (u32, u32), frames: u32) -> u64 {
    path_hash(&poses(extent, frames))
}

/// The path as map cameras for a surface of `size`.
pub fn cameras(extent: (u32, u32), size: (u32, u32), frames: u32) -> Vec<MapCamera> {
    poses(extent, frames)
        .into_iter()
        .map(|p| {
            let mut c = MapCamera {
                target: DVec2::from_array(p.target),
                distance: p.distance,
                heading: p.heading,
                tilt: p.tilt,
                ..MapCamera::default()
            };
            c.set_viewport(size.0, size.1);
            c
        })
        .collect()
}

/// Bytes of every instance array of a scene on the GPU: 40 per building
/// record, 36 per block or plate (the report's `instance_bytes`).
#[must_use]
pub fn instance_bytes(scene: &SceneData) -> u64 {
    let (module_blocks, district_blocks, _) = scene.block_counts();
    let blocks =
        module_blocks + district_blocks + scene.district_plates.len() + scene.module_plates.len();
    (scene.building_count() * atlas_scene::record::BUILDING_RECORD_BYTES
        + blocks * atlas_scene::record::BLOCK_RECORD_BYTES) as u64
}

/// A map on `renderer` holding the scene the batches build.
///
/// # Errors
/// A batch the map refused (a bug in the worker or the map).
pub fn load_map(renderer: Renderer, batches: &[DiffBatch]) -> Result<MapRenderer, String> {
    let mut map = MapRenderer::new(renderer);
    for b in batches {
        map.apply(b, 0.0)
            .map_err(|e| format!("scene batch {} refused: {e}", b.version))?;
    }
    Ok(map)
}

/// Applies the batches to a map that may hold another scene (the shell's).
///
/// # Errors
/// A batch the map refused.
pub fn reload_map(map: &mut MapRenderer, batches: &[DiffBatch]) -> Result<(), String> {
    map.clear();
    for b in batches {
        map.apply(b, 0.0)
            .map_err(|e| format!("scene batch {} refused: {e}", b.version))?;
    }
    Ok(())
}

/// What one step of a pass did.
pub enum Step {
    /// A frame was drawn (or, after the last frame, its time recorded).
    Drawn,
    /// The renderer skipped the frame.
    Skipped(FrameSkip),
    /// The measured pass is complete.
    Done,
    Failed(String),
}

/// Walks the path twice (warm-up, then measured) one frame per
/// [`Pass::step`], drawing through a [`MapRenderer`] that holds the scene.
pub struct Pass {
    cameras: Vec<MapCamera>,
    /// Wait for the GPU after every frame (offscreen).
    wait: bool,
    measuring: bool,
    index: usize,
    last_start: Option<Instant>,
    /// The next frame starts without hysteresis from the previous one.
    forget: bool,
    /// Animation clock the frames are drawn at: the path as flown at 60
    /// frames a second, so cross-fades (#112) and the zoom level's minimum
    /// stay run as they do in use. Never goes back.
    clock_ms: f64,
    samples: Samples,
}

/// Clock step of one benchmark frame: 60 frames a second.
const FRAME_CLOCK_MS: f64 = 1000.0 / 60.0;

impl Pass {
    pub fn new(cameras: Vec<MapCamera>, wait: bool) -> Self {
        let n = cameras.len();
        Self {
            cameras,
            wait,
            measuring: false,
            index: 0,
            last_start: None,
            forget: true,
            clock_ms: 0.0,
            samples: Samples {
                frame_ms: Vec::with_capacity(n),
                select_ms: Vec::with_capacity(n),
                gpu_pass_ms: Vec::with_capacity(n),
                instances: Vec::with_capacity(n),
                draw_calls: Vec::with_capacity(n),
            },
        }
    }

    /// Starts again from the warm-up with new cameras (the surface size
    /// changed before measuring began).
    pub fn restart(&mut self, cameras: Vec<MapCamera>) {
        self.cameras = cameras;
        self.measuring = false;
        self.index = 0;
        self.last_start = None;
        self.forget = true;
        self.samples = Samples::default();
    }

    /// True once the warm-up pass is over and frames are being recorded.
    pub fn measuring(&self) -> bool {
        self.measuring
    }

    /// Takes the recorded samples, leaving the pass empty.
    pub fn take_samples(&mut self) -> Samples {
        std::mem::take(&mut self.samples)
    }

    /// Draws the next frame of the path and records it once measuring.
    pub fn step(&mut self, map: &mut MapRenderer, before_present: impl FnOnce()) -> Step {
        let start = Instant::now();
        if self.measuring
            && let Some(last) = self.last_start
        {
            self.samples
                .frame_ms
                .push((start - last).as_secs_f64() * 1e3);
        }
        if self.index == self.cameras.len() {
            if self.measuring {
                return Step::Done;
            }
            eprintln!("measuring {} frames", self.cameras.len());
            self.measuring = true;
            self.index = 0;
            self.forget = true;
            self.last_start = None;
            return self.step(map, before_present);
        }
        if std::mem::take(&mut self.forget) {
            map.forget_selection();
        }
        let camera = &self.cameras[self.index];
        // Selection and batching, timed by the map.
        self.clock_ms += FRAME_CLOCK_MS;
        let select_ms = map.prepare_at(camera, self.clock_ms);
        before_present();
        let stats = map.draw(camera, self.clock_ms).render;
        if let Some(skip) = stats.skipped {
            // The frame is drawn again; its time would not be one frame,
            // and the path clock does not move for it.
            self.last_start = None;
            self.clock_ms -= FRAME_CLOCK_MS;
            return Step::Skipped(skip);
        }
        let gpu_ms = if self.wait {
            match map.renderer_mut().finish_frame() {
                Ok(ms) => ms,
                Err(e) => return Step::Failed(e.to_string()),
            }
        } else {
            None
        };
        if self.measuring {
            self.samples.select_ms.push(select_ms);
            self.samples.gpu_pass_ms.push(gpu_ms);
            self.samples.instances.push(stats.instances);
            self.samples.draw_calls.push(stats.draw_calls);
        }
        self.last_start = Some(start);
        self.index += 1;
        Step::Drawn
    }
}

fn run_offscreen(
    batches: &[DiffBatch],
    cams: Vec<MapCamera>,
    size: (u32, u32),
    quality: Option<RenderQuality>,
) -> Result<ModeRun> {
    let options = RendererOptions {
        gpu_timing: true,
        quality: quality.unwrap_or_default(),
        ..RendererOptions::default()
    };
    let renderer = match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(size.0, size.1),
        options,
    ) {
        Ok(r) => r,
        Err(e) => return start_failure("offscreen", &e),
    };
    let adapter = adapter_of(renderer.adapter_info());
    eprintln!(
        "offscreen: {} ({}, {}), {}x{}",
        adapter.name, adapter.backend, adapter.device_type, size.0, size.1
    );
    let timestamps = renderer.gpu_timing_supported();
    let render = Some(render_info(&renderer, quality));
    let mut map = match load_map(renderer, batches) {
        Ok(m) => m,
        Err(e) => return Ok(ModeRun::aborted(e)),
    };
    let mut pass = Pass::new(cams, true);
    let mut run = ModeRun {
        adapter: Some(adapter),
        present_mode: None,
        surface: Some(size),
        borderless: false,
        timestamps,
        render,
        notes: Vec::new(),
        outcome: Outcome::Aborted(String::new()),
    };
    run.outcome = loop {
        match pass.step(&mut map, || {}) {
            Step::Drawn => {}
            Step::Done => break Outcome::Measured(pass.samples),
            Step::Skipped(s) => break Outcome::Aborted(format!("frame skipped offscreen: {s:?}")),
            Step::Failed(e) => break Outcome::Aborted(e),
        }
    };
    Ok(run)
}

mod window;

impl Suite for Frame {
    fn name(&self) -> &'static str {
        "frame"
    }

    fn run(&self, ctx: &Context) -> Result<Report> {
        let s = Settings::from_context(ctx)?;
        let params = SyntheticParams {
            buildings: s.buildings,
            seed: s.seed,
            ..SyntheticParams::default()
        };
        eprintln!("generating {} buildings", s.buildings);
        let built = synthetic_scene(s.buildings, s.seed);
        let instance_bytes = built.worker.data().map_or(0, |d| instance_bytes(d));
        let window = if s.mode.window() {
            Some(window::run_window(
                &built.batches,
                built.extent,
                s.frames,
                s.size,
                s.quality,
            )?)
        } else {
            None
        };
        let offscreen = if s.mode.offscreen() {
            let cams = cameras(built.extent, s.size, s.frames);
            Some(run_offscreen(&built.batches, cams, s.size, s.quality)?)
        } else {
            None
        };
        let run = FrameRun {
            buildings: s.buildings,
            seed: s.seed,
            size: s.size,
            mode: s.mode,
            frames: s.frames,
            extent: built.extent,
            path_hash: path_hash_of(built.extent, s.frames),
            synthetic: params.describe(),
            city_generate_s: built.generate_ms / 1e3,
            // The scene worker's build: tile tree, scene data and the
            // staged encodes of every array (#106).
            scene_build_s: built.build_ms / 1e3,
            instance_bytes,
            window,
            offscreen,
        };
        if let Some(dir) = &ctx.options.out_dir {
            write_csv(dir, &ctx.host_label, &run)?;
        }
        Ok(gate::build_report(ctx, &run))
    }
}

/// Writes `<label>-frame-times.csv` into `dir`.
pub fn write_csv(dir: &std::path::Path, label: &str, run: &FrameRun) -> Result<()> {
    crate::validate_host_label(label)?;
    std::fs::create_dir_all(dir)
        .with_context(|| format!("creating output folder {}", dir.display()))?;
    let path = dir.join(format!("{label}-frame-times.csv"));
    std::fs::write(&path, gate::frame_csv(run))
        .with_context(|| format!("writing {}", path.display()))?;
    println!("wrote {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Options;

    // DIAG #262 (temporary, removed before the fix is final).
    #[cfg(not(target_os = "linux"))]
    mod diag262 {
        pub fn mark(_: &str) {}
        pub fn install() {}
    }
    #[cfg(target_os = "linux")]
    #[allow(unsafe_code)]
    mod diag262 {
        use std::io::Write;
        use std::sync::Once;
        pub fn mark(what: &str) {
            let t = std::thread::current();
            let _ = writeln!(
                std::io::stderr(),
                "[diag262 {:?} {:?}] {what}",
                t.name(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
            );
        }
        unsafe extern "C" {
            fn backtrace(buf: *mut *mut libc::c_void, size: libc::c_int) -> libc::c_int;
            fn backtrace_symbols_fd(
                buf: *const *mut libc::c_void,
                size: libc::c_int,
                fd: libc::c_int,
            );
        }
        extern "C" fn on_segv(sig: libc::c_int, info: *mut libc::siginfo_t, _: *mut libc::c_void) {
            let addr = unsafe { (*info).si_addr() };
            let t = std::thread::current();
            let _ = writeln!(
                std::io::stderr(),
                "[diag262] SIGNAL {sig} at {addr:?} on thread {:?}",
                t.name()
            );
            let mut buf = [std::ptr::null_mut(); 128];
            unsafe {
                let n = backtrace(buf.as_mut_ptr(), 128);
                backtrace_symbols_fd(buf.as_ptr(), n, 2);
            }
            let _ = writeln!(std::io::stderr(), "[diag262] maps:");
            if let Ok(m) = std::fs::read_to_string("/proc/self/maps") {
                for l in m.lines().filter(|l| l.contains("r-xp")) {
                    let _ = writeln!(std::io::stderr(), "{l}");
                }
            }
            let _ = writeln!(
                std::io::stderr(),
                "[diag262] std backtrace:\n{}",
                std::backtrace::Backtrace::force_capture()
            );
            unsafe {
                libc::signal(sig, libc::SIG_DFL);
            }
        }
        pub fn install() {
            static ONCE: Once = Once::new();
            ONCE.call_once(|| unsafe {
                let mut sa: libc::sigaction = std::mem::zeroed();
                sa.sa_sigaction = on_segv as *const () as usize;
                sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                libc::sigaction(libc::SIGSEGV, &sa, std::ptr::null_mut());
                libc::sigaction(libc::SIGBUS, &sa, std::ptr::null_mut());
            });
        }
    }

    #[test]
    fn size_parsing() {
        assert_eq!(parse_size("2560x1440"), Ok((2560, 1440)));
        assert_eq!(parse_size("640X360"), Ok((640, 360)));
        for bad in ["", "2560", "0x10", "10x0", "axb", "-1x5", "1x1x1"] {
            assert!(parse_size(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn mode_parsing() {
        assert_eq!(parse_mode("both"), Ok(FrameMode::Both));
        assert_eq!(parse_mode("window"), Ok(FrameMode::Window));
        assert_eq!(parse_mode("offscreen"), Ok(FrameMode::Offscreen));
        assert!(parse_mode("Both").is_err());
    }

    #[test]
    fn defaults_are_the_gate_run() {
        let ctx = Context::new("test").unwrap();
        let s = Settings::from_context(&ctx).unwrap();
        assert_eq!(
            s,
            Settings {
                buildings: 1_000_000,
                seed: SyntheticParams::default().seed,
                size: (2560, 1440),
                mode: FrameMode::Both,
                frames: 3_600,
                quality: None,
            }
        );
        let mut ctx = ctx;
        ctx.options = Options {
            frames: Some(0),
            ..Options::default()
        };
        assert!(Settings::from_context(&ctx).is_err());
    }

    #[test]
    fn cameras_follow_the_path_at_the_surface_aspect() {
        let cams = cameras((1000, 800), (640, 360), 60);
        assert_eq!(cams.len(), 60);
        let p = atlas_scene::pose((1000, 800), 17, 60);
        assert_eq!(cams[17].target, DVec2::from_array(p.target));
        assert_eq!(cams[17].viewport, DVec2::new(640.0, 360.0));
    }

    /// Small offscreen run end to end. Skips without an adapter unless
    /// `ATLAS_REQUIRE_ADAPTER=1`. Timings are not looked at.
    #[test]
    fn offscreen_smoke() {
        diag262::install();
        let built = synthetic_scene(2_000, 7);
        let cams = cameras(built.extent, (64, 36), 12);
        diag262::mark("smoke: run_offscreen start");
        let run = run_offscreen(&built.batches, cams, (64, 36), None).unwrap();
        diag262::mark("smoke: run_offscreen end");
        match &run.outcome {
            Outcome::Measured(s) => {
                assert_eq!(s.frame_ms.len(), 12);
                assert_eq!(s.select_ms.len(), 12);
                assert_eq!(s.instances.len(), 12);
                assert!(s.draw_calls.iter().all(|&d| (1..=200).contains(&d)));
                assert!(s.instances.iter().all(|&i| i <= 4_000));
                assert!(s.frame_ms.iter().all(|t| t.is_finite() && *t >= 0.0));
                if run.timestamps {
                    assert!(s.gpu_pass_ms.iter().all(Option::is_some));
                }
            }
            Outcome::Aborted(why) => {
                assert!(why.starts_with("skipped: no adapter"), "{why}");
            }
        }
    }

    /// `--quality low` is the M0 path: no tone-map pass and no bloom (#114),
    /// so 1 + 9 draw calls fewer than the default (Night, full bloom) on the
    /// same frames, and the report says so.
    /// Skips without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`.
    #[test]
    fn low_quality_is_the_m0_path_and_the_report_says_so() {
        let built = synthetic_scene(2_000, 7);
        let size = (64, 36);
        diag262::install();
        let run_at = |q: Option<RenderQuality>| {
            let cams = cameras(built.extent, size, 6);
            diag262::mark(&format!("low: run_offscreen {q:?} start"));
            let r = run_offscreen(&built.batches, cams, size, q).unwrap();
            diag262::mark(&format!("low: run_offscreen {q:?} end"));
            r
        };
        let (high, low) = (run_at(None), run_at(Some(RenderQuality::LOW)));
        let (Outcome::Measured(h), Outcome::Measured(l)) = (&high.outcome, &low.outcome) else {
            return; // no adapter here; the required-adapter check ran in start_failure
        };
        assert_eq!(h.draw_calls.len(), l.draw_calls.len());
        for (hi, lo) in h.draw_calls.iter().zip(&l.draw_calls) {
            assert_eq!(
                *hi,
                lo + 1 + atlas_render::Bloom::Full.draw_calls(),
                "the tone map and the bloom passes are the only extra draws"
            );
        }
        let (hr, lr) = (high.render.unwrap(), low.render.unwrap());
        assert_eq!((lr.hdr, lr.aa.as_str(), lr.samples), (false, "off", 1));
        assert_eq!(lr.label(), "ldr");
        assert!(lr.reduced_from.is_none());
        assert!(hr.target_bytes >= lr.target_bytes && lr.target_bytes > 0);
        assert_eq!(lr.caps, hr.caps, "the device is the same");
    }
}
