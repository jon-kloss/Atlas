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
//! frame) into the output folder.
//!
//! # M1 features (#118)
//!
//! `--features all|m0|<list>` ([`features::FeatureSet`]) says which of what
//! M1 added the workload has on; the default `all` is shapes, floors, labels,
//! HDR, MSAA, bloom, cross-fades, one pick per frame, and a second pass over
//! the path in the 2D map. `m0` is the M0 workload on the same build. Labels
//! come from [`atlas_scene::SyntheticLabels`], floors from stand-in symbols
//! ([`atlas_render::synthetic::synthetic_floors`]). The frame loop is
//! `MapRenderer::prepare_at` and `draw` (selection, label placement, draw)
//! plus the pick request and its answer. The renderer's quality governor is
//! fed nothing, so it stays at `full`; an observe-only copy of it is fed the
//! frame times and its would-be steps are reported. Low-power mode is never
//! entered, and the report says whether the adapter would have proposed it.
//! `--ablate` also runs, offscreen only, the workload once per switch turned
//! off, the other theme and the M0 workload, one report each
//! (`<label>-frame-<variant>.json`). Without a graphics adapter the report says
//! "skipped: no adapter", unless `ATLAS_REQUIRE_ADAPTER=1` makes that an
//! error.

pub mod features;
pub mod gate;
pub mod shell;

use std::time::Instant;

use anyhow::{Context as _, Result, bail};
use atlas_layout::SyntheticParams;
use atlas_render::synthetic::{
    LEAF_CELLS, SyntheticScene, synthetic_floors, synthetic_ribbons, synthetic_scene,
    synthetic_source,
};
use atlas_render::{
    AdapterInfo, FrameSkip, Governor, GovernorEvent, MapCamera, MapRenderer, PhysicalSize,
    PickMode, Projection, QualityLevel, RenderError, RenderQuality, RenderTarget, Renderer,
    RendererOptions, RibbonDetail,
};
use atlas_scene::ribbons::{Grain, Ribbon};
use atlas_scene::{
    DEFAULT_FRAMES, DiffBatch, FileIn, LodParams, SceneData, SceneMsg, SceneStage, SceneWorker,
    Shape, WorkerConfig, path_hash, poses,
};
use glam::DVec2;

use features::FeatureSet;
pub use gate::FrameMode;
use gate::{Adapter, Extra, Facts, FrameRun, ModeRun, Outcome, Samples};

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
    /// `--features`; the default is everything M1 added.
    pub features: FeatureSet,
    /// `--ablate`: also run each switch off, offscreen.
    pub ablate: bool,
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
            features: o.features.unwrap_or(FeatureSet::ALL),
            ablate: o.ablate,
        };
        if s.ablate && s.mode == FrameMode::Window {
            bail!(
                "--ablate compares offscreen runs (a window cannot be opened twice in one \
                 process): use --mode offscreen or --mode both"
            );
        }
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
pub fn load_map<'a>(
    renderer: Renderer,
    batches: impl IntoIterator<Item = &'a DiffBatch>,
) -> Result<MapRenderer, String> {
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
pub fn reload_map<'a>(
    map: &mut MapRenderer,
    batches: impl IntoIterator<Item = &'a DiffBatch>,
) -> Result<(), String> {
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

/// What a [`Pass`] does beyond drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PassOptions {
    /// One pick request per frame at the screen centre, answered between
    /// frames (#109).
    pub pick: bool,
    /// Feed an observe-only [`Governor`] the frame times and report what it
    /// would have done. Nothing is applied.
    pub observe_governor: bool,
}

/// Walks the path twice (warm-up, then measured) one frame per
/// [`Pass::step`], drawing through a [`MapRenderer`] that holds the scene.
pub struct Pass {
    cameras: Vec<MapCamera>,
    /// Wait for the GPU after every frame (offscreen).
    wait: bool,
    options: PassOptions,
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
    /// The observe-only governor and its clock (summed frame times), made
    /// when measuring starts.
    governor: Option<Governor>,
    governor_clock_ms: f64,
}

/// Clock step of one benchmark frame: 60 frames a second.
const FRAME_CLOCK_MS: f64 = 1000.0 / 60.0;

impl Pass {
    pub fn new(cameras: Vec<MapCamera>, wait: bool) -> Self {
        Self::with_options(cameras, wait, PassOptions::default())
    }

    pub fn with_options(cameras: Vec<MapCamera>, wait: bool, options: PassOptions) -> Self {
        let n = cameras.len();
        Self {
            cameras,
            wait,
            options,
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
                extra: Extra::default(),
            },
            governor: None,
            governor_clock_ms: 0.0,
        }
    }

    /// Starts again from the warm-up with new cameras (the surface size
    /// changed before measuring began, or the 2D pass follows).
    pub fn restart(&mut self, cameras: Vec<MapCamera>) {
        self.cameras = cameras;
        self.measuring = false;
        self.index = 0;
        self.last_start = None;
        self.forget = true;
        self.samples = Samples::default();
        self.governor = None;
        self.governor_clock_ms = 0.0;
    }

    /// True once the warm-up pass is over and frames are being recorded.
    pub fn measuring(&self) -> bool {
        self.measuring
    }

    /// Takes the recorded samples, leaving the pass empty.
    pub fn take_samples(&mut self) -> Samples {
        std::mem::take(&mut self.samples)
    }

    /// Feeds the observe-only governor the interval just measured.
    fn observe(&mut self, frame_ms: f64) {
        let Some(g) = self.governor.as_mut() else {
            return;
        };
        self.governor_clock_ms += frame_ms;
        let t = &mut self.samples.extra.governor;
        match g.on_frame(self.governor_clock_ms, frame_ms) {
            Some(GovernorEvent::StepDown(_)) => t.steps_down += 1,
            Some(GovernorEvent::StepUp(_)) => t.steps_up += 1,
            Some(GovernorEvent::Ribbons(d)) => {
                t.ribbon_steps += 1;
                let lowest = t.lowest_ribbons.as_deref().and_then(|n| {
                    [RibbonDetail::Full, RibbonDetail::Calm, RibbonDetail::Thin]
                        .into_iter()
                        .find(|x| x.name() == n)
                });
                if lowest.is_none_or(|l| d < l) {
                    t.lowest_ribbons = Some(d.name().to_string());
                }
            }
            Some(GovernorEvent::ProposeLowPower) => t.proposed_low_power = true,
            None => {}
        }
        let lowest = t
            .lowest
            .as_deref()
            .and_then(|n| QualityLevel::LADDER.into_iter().find(|l| l.name() == n));
        if lowest.is_none_or(|l| g.level() < l) {
            t.lowest = Some(g.level().name().to_string());
        }
    }

    /// Draws the next frame of the path and records it once measuring.
    pub fn step(&mut self, map: &mut MapRenderer, before_present: impl FnOnce()) -> Step {
        let start = Instant::now();
        if self.measuring
            && let Some(last) = self.last_start
        {
            let ms = (start - last).as_secs_f64() * 1e3;
            self.samples.frame_ms.push(ms);
            self.observe(ms);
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
            let ribbons = map.renderer().ribbon_count() > 0;
            self.governor = self.options.observe_governor.then(|| {
                let mut g = Governor::new(QualityLevel::Full, QualityLevel::NoAa);
                // Ribbons drawn: they would give way first (#437).
                g.set_ribbons_shown(ribbons);
                g.set_pulses_wanted(ribbons);
                g
            });
            return self.step(map, before_present);
        }
        if std::mem::take(&mut self.forget) {
            map.forget_selection();
        }
        let camera = self.cameras[self.index];
        // Selection and batching, timed by the map.
        self.clock_ms += FRAME_CLOCK_MS;
        let select_ms = map.prepare_at(&camera, self.clock_ms);
        before_present();
        let frame = map.draw(&camera, self.clock_ms);
        let stats = frame.render;
        if let Some(skip) = stats.skipped {
            // The frame is drawn again; its time would not be one frame,
            // and the path clock does not move for it.
            self.last_start = None;
            self.clock_ms -= FRAME_CLOCK_MS;
            return Step::Skipped(skip);
        }
        // One pick request per frame, asked after the frame it names was
        // drawn, and whatever answers arrived taken (they never wait for
        // the GPU).
        let mut asked = 0;
        if self.options.pick {
            let v = camera.viewport;
            map.pick(
                ((v.x / 2.0) as u32, (v.y / 2.0) as u32),
                PickMode::Hover,
                self.index as u64,
            );
            asked = 1;
        }
        let answered = map.picked().len() as u64;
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
            let labels = map.labels().len() as u32;
            let x = &mut self.samples.extra;
            x.label_ms.push(map.label_stats().elapsed_us as f64 / 1e3);
            x.labels.push(labels);
            x.text_draws.push(stats.text_draw_calls);
            x.post_draws.push(stats.post_draw_calls);
            x.bloom_draws.push(stats.bloom_draw_calls);
            x.pick_draws.push(stats.pick_draw_calls);
            let ribbons = stats.ribbons.max(map.renderer().ribbons_offered());
            x.ribbons.push(ribbons);
            x.ribbon_draws.push(stats.ribbon_draw_calls);
            x.fades.push(frame.selection.fades);
            x.fades_started += u64::from(frame.selection.fades_started);
            x.popped += u64::from(frame.selection.popped);
            x.picks_asked += asked;
            x.picks_answered += answered;
            x.picks_drawn += u64::from(stats.picks);
            // The caps are asserted on every measured frame: a violation
            // fails the run after its report is written.
            let over = [
                (
                    stats.instances > INSTANCE_CAP,
                    "instances",
                    stats.instances,
                    INSTANCE_CAP,
                ),
                (
                    stats.draw_calls > DRAW_CALL_CAP,
                    "draw calls",
                    stats.draw_calls,
                    DRAW_CALL_CAP,
                ),
                (labels > gate::LABEL_CAP, "labels", labels, gate::LABEL_CAP),
                // The renderer cuts a set to 150; what it was handed is
                // checked too, so an oversized set fails the run.
                (
                    ribbons > gate::RIBBON_CAP,
                    "ribbons",
                    ribbons,
                    gate::RIBBON_CAP,
                ),
            ];
            let broke: Vec<String> = over
                .iter()
                .filter(|(broken, ..)| *broken)
                .map(|(_, what, got, cap)| format!("{got} {what}, cap {cap}"))
                .collect();
            if !broke.is_empty() {
                x.violations += 1;
                if x.violation_examples.len() < 5 {
                    x.violation_examples.push(format!(
                        "frame {}: {}",
                        self.index,
                        broke.join(", ")
                    ));
                }
            }
        } else {
            // Warm-up answers are not counted.
        }
        self.last_start = Some(start);
        self.index += 1;
        Step::Drawn
    }
}

/// SDD 19 and decision 0004, as integers for the per-frame assertions.
const INSTANCE_CAP: u32 = 4_000;
const DRAW_CALL_CAP: u32 = 200;

/// A built city and what it was built with.
pub struct Prepared {
    pub batches: Vec<DiffBatch>,
    /// Facade floors, when the run plan needs them.
    pub floors: Vec<DiffBatch>,
    pub extent: (u32, u32),
    pub generate_ms: f64,
    pub build_ms: f64,
    pub instance_bytes: u64,
    pub shapes: bool,
    /// The seeded highways (#437), when the run plan needs them: 150
    /// district highways, as many as a frame holds.
    pub ribbons: Vec<Ribbon>,
}

impl Prepared {
    /// The batches to apply, in order: the build's, then the floors'.
    pub fn list(&self, floors: bool) -> impl Iterator<Item = &DiffBatch> {
        self.batches
            .iter()
            .chain(self.floors.iter().filter(move |_| floors))
    }
}

/// The files with every shape a tower, as M0's city had.
fn towers_only(files: &[FileIn]) -> std::sync::Arc<[FileIn]> {
    files
        .iter()
        .map(|f| FileIn {
            shape: Shape::Tower,
            ..*f
        })
        .collect()
}

/// The synthetic city with the M1 kind mix (`shapes`) or with every file a
/// tower, as in M0, built like [`synthetic_scene`], with stand-in symbols
/// for floors when asked, and the seeded highways when asked (#437).
pub fn prepare_city(
    buildings: u32,
    seed: u64,
    shapes: bool,
    floors: bool,
    ribbons: bool,
) -> Prepared {
    let mut built: SyntheticScene = if shapes {
        synthetic_scene(buildings, seed)
    } else {
        let clock = Instant::now();
        let (mut source, generate_ms) = synthetic_source(buildings, seed);
        source.files = towers_only(&source.files);
        let extent = source.city.extent;
        let mut worker = SceneWorker::new(WorkerConfig {
            leaf_cells: LEAF_CELLS,
            ..WorkerConfig::default()
        });
        let input_ms = clock.elapsed().as_secs_f64() * 1e3 - generate_ms;
        let build = Instant::now();
        let batches = worker.handle(
            SceneMsg::Build {
                input_version: 1,
                source: source.clone(),
                lens: None,
                upto: SceneStage::Measured,
            },
            0,
        );
        SyntheticScene {
            worker,
            source,
            batches,
            extent,
            generate_ms,
            build_ms: build.elapsed().as_secs_f64() * 1e3 + input_ms,
        }
    };
    let floor_batches = if floors {
        synthetic_floors(&mut built, seed)
    } else {
        Vec::new()
    };
    let ribbons = if ribbons {
        synthetic_ribbons(&built.source.city, seed, Grain::District).ribbons
    } else {
        Vec::new()
    };
    Prepared {
        ribbons,
        instance_bytes: built.worker.data().map_or(0, |d| instance_bytes(d)),
        batches: built.batches,
        floors: floor_batches,
        extent: built.extent,
        generate_ms: built.generate_ms,
        build_ms: built.build_ms,
        shapes,
    }
}

/// Sets a loaded map up as `features` ask: the theme, labels with made-up
/// names, cross-fades or cuts, and the highways with moving pulses (#437:
/// the ribbon pass's worst case, drawn on every frame of the path). The
/// quality was set when the renderer started.
pub fn configure(map: &mut MapRenderer, features: &FeatureSet, ribbons: &[Ribbon]) {
    if features.ribbons {
        map.set_ribbons(ribbons);
        map.set_ribbon_pulses(true);
    }
    map.renderer_mut().set_theme(&features.theme.theme());
    map.set_label_source(
        features
            .labels
            .then(|| Box::new(atlas_scene::SyntheticLabels) as Box<_>),
    );
    let lod = LodParams::default();
    map.set_lod(LodParams {
        fade_ms: if features.fades { lod.fade_ms } else { 0.0 },
        ..lod
    });
}

/// What the renderer was set up as, read after [`configure`].
pub fn facts_of(map: &MapRenderer) -> Facts {
    let r = map.renderer();
    Facts {
        bloom: format!("{:?}", r.quality().bloom).to_lowercase(),
        theme: r.theme().id.name().to_string(),
        rung_start: r.quality_level().name().to_string(),
        rung_end: r.quality_level().name().to_string(),
        low_power_detected: atlas_render::detect_low_power(r.adapter_info())
            .map(|reason| reason.name().to_string()),
        gpu_instance_bytes: map.instance_bytes(),
    }
}

/// The path's cameras in the 2D map: straight above, orthographic.
pub fn two_d_cameras(cams: &[MapCamera]) -> Vec<MapCamera> {
    cams.iter()
        .map(|c| MapCamera {
            projection: Projection::TopDown,
            ..*c
        })
        .collect()
}

/// Checks after a mode ran that nothing moved the quality: the renderer's
/// governor is fed nothing, so it must still be at its first rung.
pub fn close_facts(facts: &mut Facts, map: &MapRenderer, notes: &mut Vec<String>) {
    facts.rung_end = map.renderer().quality_level().name().to_string();
    if facts.rung_end != facts.rung_start {
        notes.push(format!(
            "NOT VALID: the renderer's quality rung moved from {} to {} during the run.",
            facts.rung_start, facts.rung_end
        ));
    }
}

fn run_offscreen(
    prepared: &Prepared,
    features: &FeatureSet,
    cams: Vec<MapCamera>,
    size: (u32, u32),
    asked: Option<RenderQuality>,
) -> Result<ModeRun> {
    let quality = features.quality(asked);
    let options = RendererOptions {
        gpu_timing: true,
        quality,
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
    let mut map = match load_map(renderer, prepared.list(features.floors)) {
        Ok(m) => m,
        Err(e) => return Ok(ModeRun::aborted(e)),
    };
    configure(&mut map, features, &prepared.ribbons);
    let render = Some(render_info(map.renderer(), Some(quality)));
    let mut facts = facts_of(&map);
    let mut run = ModeRun {
        adapter: Some(adapter),
        present_mode: None,
        surface: Some(size),
        borderless: false,
        timestamps,
        render,
        notes: Vec::new(),
        facts: None,
        two_d: None,
        outcome: Outcome::Aborted(String::new()),
    };
    let opts = PassOptions {
        pick: features.pick,
        observe_governor: true,
    };
    // One pass object for both passes: its animation clock carries on from
    // the 3D pass into the 2D one, as in the window run.
    let mut pass = Pass::with_options(cams.clone(), true, opts);
    let flown = |map: &mut MapRenderer, pass: &mut Pass| {
        loop {
            match pass.step(map, || {}) {
                Step::Drawn => {}
                Step::Done => break Outcome::Measured(pass.take_samples()),
                Step::Skipped(s) => {
                    break Outcome::Aborted(format!("frame skipped offscreen: {s:?}"));
                }
                Step::Failed(e) => break Outcome::Aborted(e),
            }
        }
    };
    let flat = features.two_d.then(|| two_d_cameras(&cams));
    run.outcome = flown(&mut map, &mut pass);
    if let (Some(flat), Outcome::Measured(_)) = (flat, &run.outcome) {
        map.animations_mut().set_flat(1.0);
        pass.restart(flat);
        match flown(&mut map, &mut pass) {
            Outcome::Measured(s) => run.two_d = Some(s),
            Outcome::Aborted(why) => run.notes.push(format!("2D pass not measured: {why}")),
        }
    }
    close_facts(&mut facts, &map, &mut run.notes);
    run.facts = Some(facts);
    Ok(run)
}

mod window;

/// The runs a command makes: the one asked for, then each ablation.
fn plan(s: &Settings) -> Vec<(Option<String>, FeatureSet)> {
    let mut plan = vec![(None, s.features)];
    if s.ablate {
        let mut variants = s.features.ablations(s.quality);
        // Cities with shapes first: the scene is built once for each.
        variants.sort_by_key(|(_, f)| !f.shapes);
        plan.extend(variants.into_iter().map(|(n, f)| (Some(n), f)));
    }
    plan
}

impl Suite for Frame {
    fn name(&self) -> &'static str {
        "frame"
    }

    fn file_variant(&self, ctx: &Context) -> Option<String> {
        ctx.options
            .features
            .unwrap_or(FeatureSet::ALL)
            .file_variant()
    }

    fn run(&self, ctx: &Context) -> Result<Report> {
        let s = Settings::from_context(ctx)?;
        let plan = plan(&s);
        let out_dir = ctx.options.out_dir.as_deref();
        if plan.len() > 1 && out_dir.is_none() {
            bail!("--ablate needs an output folder");
        }
        let params = SyntheticParams {
            buildings: s.buildings,
            seed: s.seed,
            ..SyntheticParams::default()
        };
        let mut city: Option<Prepared> = None;
        let mut main_report = None;
        let mut broken: Vec<String> = Vec::new();
        for (i, (ablation, features)) in plan.iter().enumerate() {
            let main = i == 0;
            let shapes = features.shapes;
            // The first run's city is the one the plan needs most; a later
            // run builds another only when its shapes setting differs.
            if city.as_ref().is_none_or(|c| c.shapes != shapes) {
                let floors = plan.iter().any(|(_, f)| f.shapes == shapes && f.floors);
                let ribbons = plan.iter().any(|(_, f)| f.shapes == shapes && f.ribbons);
                eprintln!(
                    "generating {} buildings (shapes {}, floors {})",
                    s.buildings,
                    if shapes { "on" } else { "off" },
                    if floors { "on" } else { "off" }
                );
                // Free the old city before building the next.
                drop(city.take());
                city = Some(prepare_city(s.buildings, s.seed, shapes, floors, ribbons));
            }
            let Some(built) = city.as_ref() else {
                bail!("no city");
            };
            if let Some(name) = ablation {
                eprintln!("ablation {name}: features {}", features.name());
            }
            let window = if main && s.mode.window() {
                let batches: Vec<&DiffBatch> = built.list(features.floors).collect();
                Some(window::run_window(
                    &batches,
                    &built.ribbons,
                    built.extent,
                    s.frames,
                    s.size,
                    s.quality,
                    features,
                )?)
            } else {
                None
            };
            let offscreen = if s.mode.offscreen() || !main {
                let cams = cameras(built.extent, s.size, s.frames);
                Some(run_offscreen(built, features, cams, s.size, s.quality)?)
            } else {
                None
            };
            let run = FrameRun {
                buildings: s.buildings,
                seed: s.seed,
                size: s.size,
                mode: if main { s.mode } else { FrameMode::Offscreen },
                frames: s.frames,
                extent: built.extent,
                path_hash: path_hash_of(built.extent, s.frames),
                synthetic: params.describe(),
                city_generate_s: built.generate_ms / 1e3,
                // The scene worker's build: tile tree, scene data and the
                // staged encodes of every array (#106).
                scene_build_s: built.build_ms / 1e3,
                instance_bytes: built.instance_bytes,
                features: *features,
                ablation: ablation.clone(),
                window,
                offscreen,
            };
            let report = gate::build_report(ctx, &run);
            let violations = gate::cap_violations(&run);
            if !violations.is_empty() {
                broken.extend(
                    violations.into_iter().map(|v| {
                        format!("{}: {v}", ablation.as_deref().unwrap_or(&features.name()))
                    }),
                );
            }
            let variant = ablation.clone().or_else(|| features.file_variant());
            if let Some(dir) = out_dir {
                write_csv(dir, &ctx.host_label, variant.as_deref(), &run)?;
            }
            if main {
                // Written at once: a later variant failing must not cost
                // the long run.
                if let Some(dir) = out_dir {
                    let path = report.write_variant(dir, variant.as_deref())?;
                    println!("wrote {}", path.display());
                }
                main_report = Some(report);
            } else if let Some(dir) = out_dir {
                let path = report.write_variant(dir, variant.as_deref())?;
                println!("wrote {}", path.display());
            }
        }
        let Some(report) = main_report else {
            bail!("no run was made");
        };
        if !broken.is_empty() {
            // The counts are not timings: a frame over a cap is a bug in
            // selection or the renderer, so the run fails, but its report
            // is kept to look at.
            if let Some(dir) = out_dir {
                let path = report.write_variant(dir, Frame.file_variant(ctx).as_deref())?;
                eprintln!("wrote {}", path.display());
            }
            bail!("frames over a cap (SDD 19): {}", broken.join("; "));
        }
        Ok(report)
    }
}

/// Writes `<label>-frame[-<variant>]-times.csv` into `dir`.
pub fn write_csv(
    dir: &std::path::Path,
    label: &str,
    variant: Option<&str>,
    run: &FrameRun,
) -> Result<()> {
    crate::validate_host_label(label)?;
    std::fs::create_dir_all(dir)
        .with_context(|| format!("creating output folder {}", dir.display()))?;
    let name = match variant {
        Some(v) => format!("{label}-frame-{v}-times.csv"),
        None => format!("{label}-frame-times.csv"),
    };
    let path = dir.join(name);
    std::fs::write(&path, gate::frame_csv(run))
        .with_context(|| format!("writing {}", path.display()))?;
    println!("wrote {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Options;
    use crate::gpu_lock::gpu_lock;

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
                features: FeatureSet::ALL,
                ablate: false,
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
        let _gpu = gpu_lock();
        let city = prepare_city(2_000, 7, true, true, true);
        let cams = cameras(city.extent, (64, 36), 12);
        let run = run_offscreen(&city, &FeatureSet::ALL, cams, (64, 36), None).unwrap();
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
                // The M1 counters are per frame, and no cap was broken.
                let x = &s.extra;
                assert_eq!(x.label_ms.len(), 12);
                assert_eq!(x.labels.len(), 12);
                assert!(x.labels.iter().all(|&l| l <= gate::LABEL_CAP));
                assert_eq!(x.violations, 0, "{:?}", x.violation_examples);
                assert_eq!(x.picks_asked, 12);
                assert!(x.picks_answered <= x.picks_asked);
                // HDR and bloom were in force on a device that has them.
                let r = run.render.as_ref().unwrap();
                assert!(r.bloom.is_some());
                if r.caps.hdr {
                    assert!(x.post_draws.iter().all(|&p| p >= 1));
                }
                // The 2D pass flew the same path.
                let flat = run.two_d.as_ref().expect("2d pass");
                assert_eq!(flat.frame_ms.len(), 12);
                assert_eq!(flat.extra.violations, 0);
                // Nothing moved the renderer's quality rung.
                let f = run.facts.as_ref().unwrap();
                assert_eq!(
                    (f.rung_start.as_str(), f.rung_end.as_str()),
                    ("full", "full")
                );
                assert!(run.notes.iter().all(|n| !n.contains("NOT VALID")));
            }
            Outcome::Aborted(why) => {
                assert!(why.starts_with("skipped: no adapter"), "{why}");
            }
        }
    }

    /// `--features m0` is the M0 workload: no labels, picks or post passes,
    /// every file a tower, no 2D pass.
    #[test]
    fn m0_features_draw_the_m0_workload() {
        let _gpu = gpu_lock();
        let city = prepare_city(2_000, 7, false, false, false);
        assert!(city.floors.is_empty() && !city.shapes);
        let cams = cameras(city.extent, (64, 36), 8);
        let run = run_offscreen(&city, &FeatureSet::M0, cams, (64, 36), None).unwrap();
        let Outcome::Measured(s) = &run.outcome else {
            return; // no adapter here
        };
        let x = &s.extra;
        assert!(x.labels.iter().all(|&l| l == 0));
        assert!(x.label_ms.iter().all(|&t| t == 0.0));
        assert!(x.post_draws.iter().all(|&p| p == 0));
        assert!(x.pick_draws.iter().all(|&p| p == 0));
        assert_eq!((x.picks_asked, x.picks_answered), (0, 0));
        assert!(run.two_d.is_none());
        let r = run.render.unwrap();
        assert_eq!(
            (r.hdr, r.aa.as_str(), r.bloom.as_deref()),
            (false, "off", Some("off"))
        );
        assert_eq!(run.facts.unwrap().bloom, "off");
    }

    /// The shapes switch takes the kind mix away and nothing else.
    #[test]
    fn shapes_off_is_all_towers() {
        let (source, _) = synthetic_source(3_000, 7);
        assert!(
            source.files.iter().any(|f| f.shape != Shape::Tower),
            "the M1 mix has more than towers"
        );
        let boxes = towers_only(&source.files);
        assert_eq!(boxes.len(), source.files.len());
        for (b, f) in boxes.iter().zip(source.files.iter()) {
            assert_eq!(b.shape, Shape::Tower);
            assert_eq!((b.node, b.flags, b.unit), (f.node, f.flags, f.unit));
        }
        let mixed = prepare_city(3_000, 7, true, false, false);
        let flat = prepare_city(3_000, 7, false, false, false);
        assert_eq!(mixed.extent, flat.extent, "the same city");
        assert!(mixed.floors.is_empty() && flat.floors.is_empty());
        assert!(mixed.instance_bytes > 0 && flat.instance_bytes > 0);
    }

    /// The quality asked for and the feature set meet: the tone map and the
    /// bloom passes are the only extra draws of the default over `low`.
    /// Skips without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`.
    #[test]
    fn low_quality_is_the_m0_path_and_the_report_says_so() {
        let _gpu = gpu_lock();
        let city = prepare_city(2_000, 7, true, false, false);
        let size = (64, 36);
        // HDR, MSAA and bloom on, nothing else, so the draws differ only by
        // the post passes.
        let features = FeatureSet::parse("hdr,msaa,bloom").unwrap();
        let run_at = |q: Option<RenderQuality>| {
            let cams = cameras(city.extent, size, 6);
            run_offscreen(&city, &features, cams, size, q).unwrap()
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
        assert_eq!(lr.bloom.as_deref(), Some("off"));
        assert!(lr.reduced_from.is_none());
        assert!(hr.target_bytes >= lr.target_bytes && lr.target_bytes > 0);
        assert_eq!(lr.caps, hr.caps, "the device is the same");
    }
}
