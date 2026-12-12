//! [`MapRenderer`]: scene in, frame out (#106).
//!
//! One type holds the GPU buffer of every scene array ([`ArrayId`]),
//! applies [`DiffBatch`]es from the scene worker between frames (SDD 18.6:
//! the frame loop never waits for the worker), runs tile selection against
//! the current [`SceneSnapshot`] within the caps (SDD 18.5, 19, decision
//! 0004), and draws. The viewer, the desktop shell, the frame benchmark and
//! the WebAssembly build all draw the map through it.
//!
//! A batch is applied whole or not at all, always between frames, so the
//! spans selection reads and the instance buffers the batches name always
//! belong to the same scene version.

use atlas_scene::record::{BLOCK_RECORD_BYTES, BUILDING_RECORD_BYTES, LENS_ENTRY_BYTES};
use atlas_scene::{
    ARRAY_COUNT, ApplyError, ArrayId, BatchKind, Caps, DiffBatch, LodParams, SceneData, SceneDiff,
    SceneSnapshot, SceneStage, Selection, SelectionStats, Shape, Slot, View, ViewProjection,
    ZoomLevel, ZoomProbe, ZoomState, opening_level, probe, select_faded,
};
use glam::DVec3;

mod pick;

pub use pick::{PickResult, pick_batches, scene_height};

use crate::renderer::Stopwatch;
use crate::{
    AcquiredSurface, AnimId, Animations, BlockRole, BufferId, BuildingBatch, FrameStats, MapCamera,
    PresentFrame, Projection, Renderer, Tween,
};

/// Timed animation of the level-of-detail cross-fades (#112): registered
/// until the last running fade ends.
pub const FADE_ANIM: AnimId = AnimId(0xFADE);
/// Timed animation of the floors fading in or out at the Files to Symbols
/// switch.
pub const FLOORS_ANIM: AnimId = AnimId(0xF100);
/// Timed animation that keeps the loop drawing while a zoom-level switch
/// waits for the 200 ms minimum stay (decision 0031) to end.
pub const ZOOM_SETTLE_ANIM: AnimId = AnimId(0x200E);

/// What the camera sees, for selection.
#[must_use]
pub fn view_of(camera: &MapCamera) -> View {
    View::from_view_proj(
        camera.view_proj_f64().to_cols_array_2d(),
        camera.eye().to_array(),
        camera.viewport.y,
        camera.fov_y,
        match camera.projection {
            Projection::Perspective => ViewProjection::Perspective,
            Projection::TopDown => ViewProjection::Orthographic,
        },
    )
}

/// What one map frame did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapFrameStats {
    /// The renderer's own counts and timings.
    pub render: FrameStats,
    /// Time spent in tile selection and turning it into batches, ms.
    pub select_ms: f64,
    /// What selection planned. The renderer's counts equal these unless a
    /// batch named a range its buffer does not hold, which
    /// [`MapFrameStats::mismatched`] counts.
    pub selection: SelectionStats,
    /// Batches selection planned that the GPU arrays could not draw: a span
    /// past the end of its array. Always 0 while snapshot and arrays agree.
    pub mismatched: u32,
    /// Scene version drawn: the last batch applied, 0 before any.
    pub version: u64,
    /// Lens blend drawn, 0.0 (slot A) to 1.0 (slot B).
    pub lens_blend: f32,
    /// Floors shown, 0.0 (none) to 1.0 (at Symbols and Code), fading over
    /// 200 ms at the switch ([`MapRenderer::floors_factor`]).
    pub floors: f32,
}

/// One scene array on the GPU and its CPU copy.
#[derive(Default)]
struct GpuArray {
    /// `None` before the first `Replace` of the array.
    id: Option<BufferId>,
    /// The bytes the GPU buffer holds, kept so a lens set (two fields per
    /// record) is one buffer write rather than one per record.
    bytes: Vec<u8>,
}

impl GpuArray {
    fn len(&self, array: ArrayId) -> usize {
        self.bytes.len() / array.record_bytes()
    }
}

/// Scene in, frame out: the GPU side of the map.
pub struct MapRenderer {
    renderer: Renderer,
    arrays: [GpuArray; ARRAY_COUNT],
    snapshot: Option<SceneSnapshot>,
    version: u64,
    stage: Option<SceneStage>,
    /// Last frame drawn's selection, fed back for hysteresis.
    previous: Option<Selection>,
    /// Selection made by [`MapRenderer::prepare`], not drawn yet.
    pending: Option<Selection>,
    /// Version `pending` and `batches` were made for.
    prepared: Option<u64>,
    /// Text draws the prepared selection left room for: a text change made
    /// through [`MapRenderer::renderer_mut`] selects again.
    prepared_text_draws: u32,
    /// Clock time `pending` was selected at.
    prepared_ms: f64,
    select_ms: f64,
    batches: Vec<BuildingBatch>,
    caps: Caps,
    lod: LodParams,
    animations: Animations,
    stats: MapFrameStats,
    /// Zoom level in force, once a snapshot with buildings arrived; never
    /// coarser than the project's opening level (SDD 4.2).
    zoom: Option<ZoomState>,
    /// The view measured by the last [`MapRenderer::prepare`], applied to
    /// the zoom level when that frame is drawn.
    zoom_probe: Option<ZoomProbe>,
    /// Picks and the highlight (#109).
    picks: pick::MapPicks,
    /// Floors factor over time: 1.0 at a level that shows floors.
    floors: Tween,
    /// The latest clock time given to `apply`, `prepare_at` or a draw.
    clock_ms: f64,
}

impl std::fmt::Debug for MapRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapRenderer")
            .field("renderer", &self.renderer)
            .field("version", &self.version)
            .field("stage", &self.stage)
            .finish_non_exhaustive()
    }
}

fn role(array: ArrayId) -> Option<BlockRole> {
    match array {
        ArrayId::Buildings(_) => None,
        ArrayId::ModuleBlocks | ArrayId::DistrictBlocks | ArrayId::RegionBlocks => {
            Some(BlockRole::Merged)
        }
        ArrayId::DistrictPlates | ArrayId::ModulePlates | ArrayId::RegionPlates => {
            Some(BlockRole::Plate)
        }
    }
}

fn array_of(kind: BatchKind) -> ArrayId {
    match kind {
        BatchKind::Buildings(shape) => ArrayId::Buildings(shape),
        BatchKind::ModuleBlocks => ArrayId::ModuleBlocks,
        BatchKind::DistrictBlocks => ArrayId::DistrictBlocks,
        BatchKind::DistrictPlates => ArrayId::DistrictPlates,
        BatchKind::ModulePlates => ArrayId::ModulePlates,
        BatchKind::RegionBlocks => ArrayId::RegionBlocks,
        BatchKind::RegionPlates => ArrayId::RegionPlates,
    }
}

const fn slot_blend(slot: Slot) -> f32 {
    match slot {
        Slot::A => 0.0,
        Slot::B => 1.0,
    }
}

impl MapRenderer {
    /// Takes over `renderer`. The map is empty (ground only) until batches
    /// are applied.
    #[must_use]
    pub fn new(renderer: Renderer) -> Self {
        Self {
            renderer,
            arrays: Default::default(),
            snapshot: None,
            version: 0,
            stage: None,
            previous: None,
            pending: None,
            prepared: None,
            prepared_text_draws: 0,
            prepared_ms: 0.0,
            select_ms: 0.0,
            batches: Vec::new(),
            caps: Caps::default(),
            lod: LodParams::default(),
            animations: Animations::new(),
            stats: MapFrameStats::default(),
            zoom: None,
            zoom_probe: None,
            picks: pick::MapPicks::default(),
            floors: Tween {
                from: 0.0,
                to: 0.0,
                start_ms: 0.0,
                end_ms: 0.0,
            },
            clock_ms: 0.0,
        }
    }

    #[must_use]
    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    /// The renderer, for resizing, surface handling and solid frames. Its
    /// instance buffers belong to the map: do not remove them.
    pub fn renderer_mut(&mut self) -> &mut Renderer {
        &mut self.renderer
    }

    /// Sets the text drawn over the map from the next frame on
    /// ([`Renderer::draw_text`]). Text draws count in the frame's draw calls
    /// (at most one per font) but not in its building instances.
    /// Selection leaves room for those draws.
    pub fn draw_text(&mut self, items: &[crate::TextItem]) {
        self.renderer.draw_text(items);
        self.prepared = None;
    }

    /// Gives the renderer back, with the map's buffers freed.
    #[must_use]
    pub fn into_renderer(mut self) -> Renderer {
        self.clear();
        self.renderer
    }

    /// Every map animation; the lens blend is started by
    /// [`SceneDiff::Show`].
    #[must_use]
    pub fn animations(&self) -> &Animations {
        &self.animations
    }

    pub fn animations_mut(&mut self) -> &mut Animations {
        &mut self.animations
    }

    /// Caps selection keeps to (SDD 19 by default).
    pub fn set_caps(&mut self, caps: Caps) {
        self.caps = caps;
        self.prepared = None;
    }

    pub fn set_lod(&mut self, lod: LodParams) {
        self.lod = lod;
        self.prepared = None;
    }

    /// Version of the last batch applied; 0 before any.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The stage the scene has reached, once a batch named one.
    #[must_use]
    pub fn stage(&self) -> Option<SceneStage> {
        self.stage
    }

    /// The scene data selection reads, once a batch carried one.
    #[must_use]
    pub fn snapshot(&self) -> Option<&SceneSnapshot> {
        self.snapshot.as_ref()
    }

    /// Records in `array` as the GPU holds it.
    #[must_use]
    pub fn array_len(&self, array: ArrayId) -> usize {
        self.arrays[array.index()].len(array)
    }

    /// The renderer buffer that holds `array`, once it was uploaded: which
    /// of [`MapRenderer::batches`] draw it.
    #[must_use]
    pub fn array_buffer(&self, array: ArrayId) -> Option<BufferId> {
        self.arrays[array.index()].id
    }

    /// Bytes of `array` as the GPU holds it.
    #[must_use]
    pub fn array_bytes(&self, array: ArrayId) -> &[u8] {
        &self.arrays[array.index()].bytes
    }

    /// Bytes of every instance array on the GPU (40 per building record, 36
    /// per block or plate), leaving out the one placeholder record the
    /// renderer uploads for an empty array.
    #[must_use]
    pub fn instance_bytes(&self) -> u64 {
        self.arrays.iter().map(|a| a.bytes.len() as u64).sum()
    }

    /// Zoom level in force (SDD 4.2): the view is measured with each
    /// selection and the level updated when that frame is drawn
    /// ([`atlas_scene::ZoomState`], with the zoom fields of the
    /// [`LodParams`]); `None` until the scene has buildings. A project opens at [`opening_level`] and never
    /// goes coarser than it.
    #[must_use]
    pub fn zoom_level(&self) -> Option<ZoomLevel> {
        self.zoom.map(|z| z.level())
    }

    /// How strongly facade floors are drawn, 0.0 to 1.0, at the latest
    /// clock time the map was given: 1.0 at Symbols and Code level
    /// (SDD 4.2), 0.0 coarser or with no scene, fading over the cross-fade
    /// length at the switch (#112) and cutting with reduced motion. Each
    /// draw hands it to the renderer.
    #[must_use]
    pub fn floors_factor(&self) -> f32 {
        self.floors.value(self.clock_ms)
    }

    /// The last frame's stats.
    #[must_use]
    pub fn last_stats(&self) -> MapFrameStats {
        self.stats
    }

    /// Forgets the last frame's selection, so the next one has no
    /// hysteresis (the frame benchmark does this at the start of a pass).
    pub fn forget_selection(&mut self) {
        self.previous = None;
        self.prepared = None;
    }

    /// Empties the map: every buffer freed, version 0, no snapshot. The
    /// next batch may start again from version 1.
    pub fn clear(&mut self) {
        for a in &mut self.arrays {
            if let Some(id) = a.id.take() {
                self.renderer.remove_instances(id);
            }
            a.bytes = Vec::new();
        }
        self.snapshot = None;
        self.version = 0;
        self.stage = None;
        self.previous = None;
        self.pending = None;
        self.prepared = None;
        self.batches.clear();
        self.zoom = None;
        self.zoom_probe = None;
        self.picks_clear();
        self.floors = Tween {
            from: 0.0,
            to: 0.0,
            start_ms: 0.0,
            end_ms: 0.0,
        };
        for id in [FADE_ANIM, FLOORS_ANIM, ZOOM_SETTLE_ANIM] {
            self.animations.cancel(id);
        }
    }

    /// Checks a batch against what the map holds without changing anything.
    fn check(&self, batch: &DiffBatch) -> Result<(), ApplyError> {
        if batch.version <= self.version {
            return Err(ApplyError::Stale {
                have: self.version,
                got: batch.version,
            });
        }
        let mut lens: [usize; ARRAY_COUNT] =
            std::array::from_fn(|i| self.arrays[i].len(ArrayId::ALL[i]));
        for d in &batch.diffs {
            match d {
                SceneDiff::Replace { array, bytes, len } => {
                    if bytes.len() != *len as usize * array.record_bytes() {
                        return Err(ApplyError::BadReplace { array: *array });
                    }
                    lens[array.index()] = *len as usize;
                }
                SceneDiff::Write {
                    array,
                    offset,
                    bytes,
                } => {
                    let rb = array.record_bytes();
                    let end = *offset as usize + bytes.len() / rb;
                    if !bytes.len().is_multiple_of(rb) || end > lens[array.index()] {
                        return Err(ApplyError::BadWrite { array: *array });
                    }
                }
                SceneDiff::LensSet { array, bytes, .. } => {
                    if array.is_plate() || bytes.len() != lens[array.index()] * LENS_ENTRY_BYTES {
                        return Err(ApplyError::BadLensSet { array: *array });
                    }
                }
                SceneDiff::Show { .. }
                | SceneDiff::Floors { .. }
                | SceneDiff::Snapshot(_)
                | SceneDiff::Stage(_) => {}
            }
        }
        Ok(())
    }

    /// Applies a whole batch from the scene worker at clock time `now_ms`
    /// (the clock the frames are drawn with), or nothing when it is stale or
    /// malformed. Call between frames; the next frame selects against the
    /// new snapshot and draws from the new buffers.
    ///
    /// A `Replace` uploads a new buffer and frees the old one at once: no
    /// frame is being encoded, and wgpu keeps a dropped buffer alive until
    /// the work already submitted with it has finished. A `Show` starts the
    /// lens blend toward its slot. `Floors` writes its words into the
    /// renderer's floor table (#107).
    ///
    /// # Errors
    /// [`ApplyError`] says why the batch was refused.
    pub fn apply(&mut self, batch: &DiffBatch, now_ms: f64) -> Result<(), ApplyError> {
        self.check(batch)?;
        let old_data = self.snapshot.as_ref().map(|s| s.data.clone());
        self.clock_ms = now_ms;
        let mut rewrite = [false; ARRAY_COUNT];
        for d in &batch.diffs {
            match d {
                SceneDiff::Replace { array, bytes, .. } => {
                    let new = match role(*array) {
                        None => self.renderer.upload_building_bytes(bytes),
                        Some(r) => self.renderer.upload_block_bytes(bytes, r),
                    }
                    .expect("checked: whole records");
                    let a = &mut self.arrays[array.index()];
                    if let Some(old) = a.id.replace(new) {
                        self.renderer.remove_instances(old);
                    }
                    a.bytes.clear();
                    a.bytes.extend_from_slice(bytes);
                    rewrite[array.index()] = false;
                }
                SceneDiff::Write {
                    array,
                    offset,
                    bytes,
                } => {
                    let a = &mut self.arrays[array.index()];
                    let start = *offset as usize * array.record_bytes();
                    a.bytes[start..start + bytes.len()].copy_from_slice(bytes);
                    if !rewrite[array.index()]
                        && let Some(id) = a.id
                    {
                        self.renderer.write_record_bytes(id, *offset, bytes);
                    }
                }
                SceneDiff::LensSet { slot, array, bytes } => {
                    let (h, c) = array.slot_offsets(*slot);
                    let rb = array.record_bytes();
                    let a = &mut self.arrays[array.index()];
                    for (rec, e) in a
                        .bytes
                        .chunks_exact_mut(rb)
                        .zip(bytes.as_chunks::<LENS_ENTRY_BYTES>().0)
                    {
                        rec[h..h + 4].copy_from_slice(&e[0..4]);
                        rec[c..c + 4].copy_from_slice(&e[4..8]);
                    }
                    rewrite[array.index()] = true;
                }
                SceneDiff::Show { slot } => {
                    let to = slot_blend(*slot);
                    if self.animations.lens_target() != to {
                        self.animations.start_lens_blend(now_ms, to);
                    }
                }
                SceneDiff::Floors { offset, words } => {
                    self.renderer.write_floors(*offset, words);
                }
                SceneDiff::Snapshot(s) => {
                    let files = s.data.building_count();
                    if files > 0 {
                        let opening = opening_level(files);
                        match &mut self.zoom {
                            Some(z) => z.set_floor(opening),
                            None => self.zoom = Some(ZoomState::new(opening)),
                        }
                        self.follow_floors(now_ms);
                    }
                    self.snapshot = Some(s.clone());
                    // Hysteresis from another tile tree would be wrong.
                    self.previous = None;
                }
                SceneDiff::Stage(s) => self.stage = Some(*s),
            }
        }
        for (i, a) in self.arrays.iter().enumerate() {
            if rewrite[i]
                && let Some(id) = a.id
            {
                self.renderer.write_record_bytes(id, 0, &a.bytes);
            }
        }
        self.version = batch.version;
        self.prepared = None;
        self.picks_after_apply(old_data);
        Ok(())
    }

    /// Whether the loop should draw a frame at `now_ms`: something changed
    /// (`dirty`: input, resize, a batch applied) or an animation runs
    /// (SDD 18.5 "Idle").
    #[must_use]
    pub fn needs_frame(&self, now_ms: f64, dirty: bool) -> bool {
        // The zoom level is updated after a frame is drawn: when that turned
        // floors on or off, one more frame shows it (#107).
        // A pick waiting for a frame of the current scene version (#109)
        // asks for that frame, so it never waits on an idle loop.
        self.renderer.needs_frame(&self.animations, now_ms, dirty)
            || self.floors_factor() != self.renderer.floors_factor()
            || self.picks_want_frame()
    }

    /// [`MapRenderer::prepare_at`] at the latest clock time the map was
    /// given (by `apply` or a draw). If that selection has cross-fades and
    /// the frame is then drawn at another time, the draw selects again at
    /// its own time.
    pub fn prepare(&mut self, camera: &MapCamera) -> f64 {
        self.prepare_at(camera, self.clock_ms)
    }

    /// Selects what `camera` sees at clock time `now_ms` and turns it into
    /// renderer batches, ready for [`MapRenderer::draw`]. Returns the time
    /// it took, ms. Calling it is optional: `draw` prepares if nothing
    /// current was.
    ///
    /// Changes of level of detail cross-fade over [`LodParams::fade_ms`]
    /// within the caps ([`atlas_scene::select_faded`]); with reduced motion
    /// they cut.
    pub fn prepare_at(&mut self, camera: &MapCamera, now_ms: f64) -> f64 {
        let clock = Stopwatch::start();
        self.clock_ms = now_ms;
        self.batches.clear();
        let lod = LodParams {
            fade_ms: if self.animations.reduced_motion() {
                0.0
            } else {
                self.lod.fade_ms
            },
            ..self.lod
        };
        let selection = match &self.snapshot {
            Some(s) => {
                let view = view_of(camera);
                // Text and pick draws come out of the same 200 (decision
                // 0004): selection gets what the text pass and a pick
                // (#109, always kept back so hovering never changes the
                // selection) leave.
                let caps = Caps {
                    draw_calls: self
                        .caps
                        .draw_calls
                        .saturating_sub(self.renderer.text_draw_calls())
                        .saturating_sub(crate::PICK_MAX_DRAWS),
                    ..self.caps
                };
                let sel = select_faded(&s.data, &view, caps, &lod, self.previous.as_ref(), now_ms);
                if self.zoom.is_some() {
                    let slot = if self.animations.lens_target() >= 0.5 {
                        Slot::B
                    } else {
                        Slot::A
                    };
                    let arrays = &self.arrays;
                    let data: &SceneData = &s.data;
                    let height = |shape: Shape, i: u32| {
                        let array = ArrayId::Buildings(shape);
                        let at = i as usize * BUILDING_RECORD_BYTES + array.slot_offsets(slot).0;
                        arrays[array.index()]
                            .bytes
                            .get(at..at + 4)
                            .map_or(data.buildings[shape.index()][i as usize].height, |b| {
                                f32::from_le_bytes([b[0], b[1], b[2], b[3]])
                            })
                    };
                    self.zoom_probe = Some(probe(data, &view, &sel, height));
                }
                for b in sel.plates.iter().chain(&sel.batches) {
                    let Some(buffer) = self.arrays[array_of(b.kind).index()].id else {
                        continue;
                    };
                    self.batches.push(BuildingBatch {
                        buffer,
                        origin: DVec3::from_array(b.origin),
                        instances: b.range.start..b.range.end,
                        shape: match b.kind {
                            BatchKind::Buildings(shape) => shape,
                            _ => Shape::Tower,
                        },
                        fade: b.fade,
                    });
                }
                Some(sel)
            }
            None => None,
        };
        self.pending = selection;
        self.prepared = Some(self.version);
        self.prepared_text_draws = self.renderer.text_draw_calls();
        self.prepared_ms = now_ms;
        self.select_ms = clock.ms();
        self.select_ms
    }

    /// Batches planned by the last [`MapRenderer::prepare`].
    #[must_use]
    pub fn batches(&self) -> &[BuildingBatch] {
        &self.batches
    }

    fn ensure_prepared(&mut self, camera: &MapCamera, now_ms: f64) {
        // A selection with fades made at another clock time (`prepare`
        // without one, after an idle spell) is made again, so fades start
        // and progress at the time the frame is drawn.
        let stale_fades = self.prepared_ms != now_ms
            && self.pending.as_ref().is_some_and(|s| !s.fades.is_empty());
        if self.prepared != Some(self.version)
            || self.prepared_text_draws != self.renderer.text_draw_calls()
            || stale_fades
        {
            self.prepare_at(camera, now_ms);
        }
    }

    /// Starts the floors fading toward what the zoom level in force shows.
    fn follow_floors(&mut self, now_ms: f64) {
        let to = match self.zoom {
            Some(z) if z.level().content().floors => 1.0,
            _ => 0.0,
        };
        if self.floors.to == to {
            return;
        }
        let length = if self.animations.reduced_motion() {
            0.0
        } else {
            self.lod.fade_ms.max(0.0)
        };
        self.floors = Tween {
            from: self.floors.value(now_ms),
            to,
            start_ms: now_ms,
            end_ms: now_ms + length,
        };
        self.animations.register(FLOORS_ANIM, self.floors.end_ms);
    }

    /// Bookkeeping after the renderer ran.
    fn finish(&mut self, render: FrameStats, now_ms: f64, camera: &MapCamera) -> MapFrameStats {
        let selection = self.pending.as_ref().map(|s| s.stats).unwrap_or_default();
        let mismatched = self.pending.as_ref().map_or(0, |s| {
            s.plates
                .iter()
                .chain(&s.batches)
                .filter(|b| {
                    let a = array_of(b.kind);
                    b.range.end as usize > self.arrays[a.index()].len(a)
                        || self.arrays[a.index()].id.is_none()
                })
                .count()
        }) as u32;
        let stats = MapFrameStats {
            render,
            select_ms: self.select_ms,
            selection,
            mismatched,
            version: self.version,
            lens_blend: self.renderer.lens_blend(),
            floors: self.floors.value(now_ms),
        };
        // A selection is drawn once: the next frame selects again, also
        // after a skipped frame (the camera may have moved meanwhile).
        self.prepared = None;
        if render.skipped.is_none() {
            if let Some(sel) = self.pending.take() {
                self.previous = Some(sel);
            }
            if let (Some(z), Some(p)) = (&mut self.zoom, self.zoom_probe.take()) {
                z.update(&p, now_ms, self.lod.min_dwell_ms);
                // A switch held back by the minimum stay: keep drawing until
                // the stay ends, so the level settles on a still camera.
                match z.held_until(&p, self.lod.min_dwell_ms) {
                    Some(until) => self.animations.register(ZOOM_SETTLE_ANIM, until),
                    None => self.animations.cancel(ZOOM_SETTLE_ANIM),
                }
                self.follow_floors(now_ms);
            }
            // Fades: keep drawing until a frame without any was drawn. The
            // selection may have been prepared before `now_ms`
            // ([`MapRenderer::prepare`]), so a frame drawn after the last
            // fade's end can still show it: ask for one more.
            let fade_ms = self.lod.fade_ms;
            match self
                .previous
                .as_ref()
                .and_then(|s| s.fades.iter().map(|f| f.end_ms(fade_ms)).reduce(f64::max))
            {
                Some(end) => self
                    .animations
                    .register(FADE_ANIM, end.max(now_ms.next_up())),
                None => self.animations.cancel(FADE_ANIM),
            }
            self.animations.frame_drawn(now_ms);
            self.picks_after_frame(camera);
        }
        self.stats = stats;
        stats
    }

    /// Draws the prepared frame with the renderer's own acquire and present.
    /// `now_ms` samples the animations. A skipped frame keeps the previous
    /// selection and leaves the animations running.
    pub fn draw(&mut self, camera: &MapCamera, now_ms: f64) -> MapFrameStats {
        self.clock_ms = now_ms;
        self.ensure_prepared(camera, now_ms);
        self.renderer.apply_animations(&self.animations, now_ms);
        self.renderer.set_floors_factor(self.floors_factor());
        let render = self.renderer.render(camera, &self.batches);
        self.finish(render, now_ms, camera)
    }

    /// Like [`MapRenderer::draw`], into a texture the swap-chain thread
    /// acquired (decision 0025); the frame comes back to be presented
    /// there.
    pub fn draw_acquired(
        &mut self,
        acquired: AcquiredSurface,
        camera: &MapCamera,
        now_ms: f64,
    ) -> (MapFrameStats, Option<PresentFrame>) {
        self.clock_ms = now_ms;
        self.ensure_prepared(camera, now_ms);
        self.renderer.apply_animations(&self.animations, now_ms);
        self.renderer.set_floors_factor(self.floors_factor());
        let (render, frame) = self
            .renderer
            .render_acquired(acquired, camera, &self.batches);
        (self.finish(render, now_ms, camera), frame)
    }

    /// Selects and draws one frame: [`MapRenderer::prepare`] then
    /// [`MapRenderer::draw`].
    pub fn frame(&mut self, camera: &MapCamera, now_ms: f64) -> MapFrameStats {
        self.prepare_at(camera, now_ms);
        self.draw(camera, now_ms)
    }

    /// Selects and draws one frame into an acquired texture.
    pub fn frame_acquired(
        &mut self,
        camera: &MapCamera,
        now_ms: f64,
        acquired: AcquiredSurface,
    ) -> (MapFrameStats, Option<PresentFrame>) {
        self.prepare_at(camera, now_ms);
        self.draw_acquired(acquired, camera, now_ms)
    }
}

/// Record sizes the map relies on, checked at compile time against the
/// renderer's instance types.
const _: () = {
    assert!(BUILDING_RECORD_BYTES == size_of::<crate::BuildingInstance>());
    assert!(BLOCK_RECORD_BYTES == size_of::<crate::BlockInstance>());
};

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec2;

    /// Selection sees the 2D camera as orthographic, with the camera's own
    /// scale everywhere, and the 3D camera as before.
    #[test]
    fn view_of_follows_the_projection() {
        let mut c = MapCamera {
            target: DVec2::new(5_000.0, -3_000.0),
            distance: 420.0,
            heading: 1.1,
            tilt: 0.8,
            ..MapCamera::default()
        };
        c.set_viewport(2560, 1440);
        let v3 = view_of(&c);
        assert!(!v3.is_orthographic());
        c.projection = Projection::TopDown;
        let v2 = view_of(&c);
        assert!(v2.is_orthographic());
        let px = 1.0 / c.cells_per_pixel();
        for d in [1.0, 420.0, 1e6] {
            assert!((v2.px_per_cell(d) / px - 1.0).abs() < 1e-9, "{d}");
        }
        assert!((v2.scale_distance().unwrap() / c.distance - 1.0).abs() < 1e-9);
        let g = v2.ground_centre().unwrap();
        assert!((g[0] - c.target.x).abs() < 1e-6 && (g[1] - c.target.y).abs() < 1e-6);
        assert!((v2.viewport[0] - 2560.0).abs() < 1e-6);
        // Straight down everywhere.
        assert!((v2.sight_cos([c.target.x + 300.0, c.target.y, 10.0]) - 1.0).abs() < 1e-12);
    }
}
