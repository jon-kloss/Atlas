//! [`MapRenderer`]: scene in, frame out (#106).
//!
//! One type holds the GPU buffer of every scene array ([`ArrayId`]: one
//! kind of one chunk, #102),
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
use std::collections::{BTreeMap, BTreeSet};

use atlas_scene::{
    ApplyError, ArrayId, ArrayKind, BatchKind, Caps, DiffBatch, LodParams, SceneData, SceneDiff,
    SceneSnapshot, SceneStage, Selection, SelectionStats, Shape, Slot, View, ViewProjection,
    ZoomLevel, ZoomProbe, ZoomState, opening_level, probe, select_faded,
};
use atlas_scene::{
    BUDGET_US_LABELS, Budget, Focus, LABEL_FADE_MS, LabelFrame, LabelSource, LabelStats,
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

/// When the cross-fades of `sel` end and its changes waiting for room
/// (`Selection::held`) are due to fade or cut, ms; `None` when it has
/// neither.
fn fades_end_ms(sel: &Selection, lod: &LodParams) -> Option<f64> {
    let fades = sel.fades.iter().map(|f| f.end_ms(lod.fade_ms));
    let held = sel.held.iter().map(|h| h.asked_ms + lod.fade_wait_ms);
    fades.chain(held).reduce(f64::max)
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
    /// Every array held; an array replaced with nothing is freed.
    arrays: BTreeMap<ArrayId, GpuArray>,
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
    /// Labels (#111), once a source is set.
    labels: Option<crate::labels::MapLabels>,
    /// Lit files per district and region while a highlight set is shown
    /// (#348): their labels carry the count.
    highlight_counts: Option<std::sync::Arc<atlas_scene::HighlightCounts>>,
    /// Counts each change of `highlight_counts`, so cached label text is
    /// fetched again.
    highlight_generation: u64,
    /// See [`MapRenderer::set_label_display_scale`].
    label_display_scale: f32,
    /// See [`MapRenderer::set_label_steps`].
    label_steps: Option<u32>,
    /// The caller's own text ([`MapRenderer::draw_text`]).
    text: Vec<crate::TextItem>,
    /// CPU copy of the floor table (#107), so floor labels sit on the
    /// bands drawn (#111).
    floor_words: Vec<u32>,
    /// Floors factor over time: 1.0 at a level that shows floors.
    floors: Tween,
    /// The latest clock time given to `apply`, `prepare_at` or a draw.
    clock_ms: f64,
    /// Moving ribbon pulses hold a continuous animation (#437).
    pulse_anim: bool,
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
    match array.kind {
        ArrayKind::Buildings(_) => None,
        ArrayKind::ModuleBlocks | ArrayKind::DistrictBlocks | ArrayKind::RegionBlocks => {
            Some(BlockRole::Merged)
        }
        ArrayKind::DistrictPlates | ArrayKind::ModulePlates | ArrayKind::RegionPlates => {
            Some(BlockRole::Plate)
        }
    }
}

/// Whether two scenes have the same tile tree: the same tiles in the same
/// places, so a selection over one names the same tiles in the other.
fn same_tiles(a: &SceneData, b: &SceneData) -> bool {
    a.tiles.len() == b.tiles.len()
        && a.tiles.iter().zip(&b.tiles).all(|(x, y)| {
            x.rect == y.rect
                && x.depth == y.depth
                && x.parent == y.parent
                && x.first_child == y.first_child
                && x.child_count == y.child_count
        })
}

/// The array a batch draws from.
fn array_of(b: &atlas_scene::SceneBatch) -> ArrayId {
    ArrayId::new(b.chunk, ArrayKind::from(b.kind))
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
            arrays: BTreeMap::new(),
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
            labels: None,
            highlight_counts: None,
            highlight_generation: 0,
            label_display_scale: 1.0,
            label_steps: None,
            text: Vec::new(),
            floor_words: Vec::new(),
            floors: Tween {
                from: 0.0,
                to: 0.0,
                start_ms: 0.0,
                end_ms: 0.0,
            },
            clock_ms: 0.0,
            pulse_anim: false,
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
        // With labels on, drawn with them each frame.
        self.text.clear();
        self.text.extend_from_slice(items);
        if self.labels.is_none() {
            self.renderer.draw_text(items);
        }
        self.prepared = None;
    }

    /// Lit files per district and region while a highlight set is shown
    /// (#348), or `None`: district and region labels then read "name · N"
    /// (`docs/research/usability-ideas.md` 5.2). The colours come with the
    /// scene's lens sets; this only changes label text.
    pub fn set_highlight_counts(
        &mut self,
        counts: Option<std::sync::Arc<atlas_scene::HighlightCounts>>,
    ) {
        if counts == self.highlight_counts {
            return;
        }
        self.highlight_counts = counts;
        self.highlight_generation += 1;
        self.prepared = None;
    }

    /// Draws `ribbons` from the next frame on ([`Renderer::set_ribbons`],
    /// #437). While any are held their two draws are kept back from
    /// selection, so the next frame selects again when the first arrive or
    /// the last go.
    pub fn set_ribbons(&mut self, ribbons: &[atlas_scene::ribbons::Ribbon]) {
        self.renderer.set_ribbons(ribbons);
        self.sync_pulses();
    }

    /// Apply a live preference change. Returns whether the caller should
    /// redraw, even when the map was idle with static arrows.
    pub fn set_reduced_motion(&mut self, on: bool) -> bool {
        if self.animations.reduced_motion() == on {
            return false;
        }
        self.animations.set_reduced_motion(on);
        if on {
            self.floors.end_ms = self.floors.start_ms;
            self.animations.cancel(FLOORS_ANIM);
            self.animations.cancel(crate::labels::LABEL_FADE);
            self.animations.cancel(FADE_ANIM);
            self.prepared = None;
        }
        self.sync_pulses();
        true
    }

    /// Direction pulses on the ribbons ([`Renderer::set_ribbon_pulses`]):
    /// while they move (outside reduced motion, while the governor keeps
    /// them) they hold a continuous animation, so the loop draws every
    /// frame; at rest, or as static arrows, the map stays idle.
    pub fn set_ribbon_pulses(&mut self, on: bool) {
        self.renderer.set_ribbon_pulses(on);
        self.sync_pulses();
    }

    /// Starts or ends the pulses' continuous animation to match what is
    /// drawn. Also run before every frame: reduced motion and the governor
    /// can stop pulses between calls.
    fn sync_pulses(&mut self) {
        let moving = self.renderer.pulses_move(&self.animations);
        if moving != self.pulse_anim {
            if moving {
                self.animations.begin_continuous();
            } else {
                self.animations.end_continuous();
            }
            self.pulse_anim = moving;
        }
    }

    /// Turns labels on with `source` for their text, ids and floors, or off
    /// with `None` (#111). With labels on, each frame places at most 60 for
    /// the zoom level in force within 0.5 ms (SDD 18.5, 19), and selection
    /// keeps two draw calls for text.
    pub fn set_label_source(&mut self, source: Option<Box<dyn LabelSource + Send>>) {
        let was_on = self.labels.take().is_some();
        match source {
            Some(source) => {
                self.labels = Some(crate::labels::MapLabels {
                    labeler: atlas_scene::Labeler::new(atlas_scene::LabelParams::default()),
                    source,
                    focus: Focus::default(),
                    stats: LabelStats::default(),
                    items: Vec::new(),
                });
            }
            // Back to the caller's own text alone.
            None if was_on => self.renderer.draw_text(&self.text),
            None => {}
        }
        self.prepared = None;
    }

    /// Physical pixels per logical pixel of the display (2.0 on a HiDPI
    /// panel): label sizes and gaps are multiplied by it, then by the
    /// renderer's text scale (SDD 17.4). Default 1.0.
    pub fn set_label_display_scale(&mut self, scale: f32) {
        self.label_display_scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
    }

    /// Bounds label placement by candidates tried instead of the frame
    /// clock: with `Some(n)`, each frame tries at most `n` candidates
    /// whatever the time taken, so the labels drawn do not depend on how
    /// fast this machine was (screenshots and tests, #286). `None`, the
    /// default, is the 0.5 ms clock budget (SDD 18.5, 19).
    pub fn set_label_steps(&mut self, steps: Option<u32>) {
        self.label_steps = steps;
    }

    /// The selected and hovered nodes, by the label source's ids: their
    /// labels go first from the next frame drawn (mark the frame dirty to
    /// draw one).
    pub fn set_label_focus(&mut self, focus: Focus) {
        if let Some(l) = &mut self.labels {
            l.focus = focus;
        }
    }

    /// What the last frame's label placement did; default with labels off.
    #[must_use]
    pub fn label_stats(&self) -> LabelStats {
        self.labels.as_ref().map(|l| l.stats).unwrap_or_default()
    }

    /// The labels the last frame placed.
    #[must_use]
    pub fn labels(&self) -> &[atlas_scene::PlacedLabel] {
        self.labels.as_ref().map_or(&[], |l| l.labeler.labels())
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
        self.arrays.get(&array).map_or(0, |a| a.len(array))
    }

    /// The renderer buffer that holds `array`, once it was uploaded: which
    /// of [`MapRenderer::batches`] draw it.
    #[must_use]
    pub fn array_buffer(&self, array: ArrayId) -> Option<BufferId> {
        self.arrays.get(&array).and_then(|a| a.id)
    }

    /// Bytes of `array` as the GPU holds it.
    #[must_use]
    pub fn array_bytes(&self, array: ArrayId) -> &[u8] {
        self.arrays.get(&array).map_or(&[], |a| a.bytes.as_slice())
    }

    /// Every array the map holds, in order.
    pub fn arrays(&self) -> impl Iterator<Item = ArrayId> + '_ {
        self.arrays.keys().copied()
    }

    /// Bytes of every instance array on the GPU (40 per building record, 36
    /// per block or plate), leaving out the one placeholder record the
    /// renderer uploads for an empty array.
    #[must_use]
    pub fn instance_bytes(&self) -> u64 {
        self.arrays.values().map(|a| a.bytes.len() as u64).sum()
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
        for (_, mut a) in std::mem::take(&mut self.arrays) {
            if let Some(id) = a.id.take() {
                self.renderer.remove_instances(id);
            }
        }
        self.snapshot = None;
        self.version = 0;
        self.stage = None;
        self.set_highlight_counts(None);
        self.previous = None;
        self.pending = None;
        self.prepared = None;
        self.batches.clear();
        self.zoom = None;
        self.zoom_probe = None;
        self.picks_clear();
        self.floor_words.clear();
        if let Some(l) = &mut self.labels {
            l.labeler.reset();
        }
        self.floors = Tween {
            from: 0.0,
            to: 0.0,
            start_ms: 0.0,
            end_ms: 0.0,
        };
        for id in [FADE_ANIM, FLOORS_ANIM, ZOOM_SETTLE_ANIM] {
            self.animations.cancel(id);
        }
        // Ribbons are drawn in the city's cells: they go with it.
        self.set_ribbons(&[]);
    }

    /// Checks a batch against what the map holds without changing anything.
    fn check(&self, batch: &DiffBatch) -> Result<(), ApplyError> {
        if batch.version <= self.version {
            return Err(ApplyError::Stale {
                have: self.version,
                got: batch.version,
            });
        }
        // Lengths after the diffs so far, where they differ from now.
        let mut lens: BTreeMap<ArrayId, usize> = BTreeMap::new();
        let len = |lens: &BTreeMap<ArrayId, usize>, a: ArrayId| {
            lens.get(&a).copied().unwrap_or_else(|| self.array_len(a))
        };
        for d in &batch.diffs {
            match d {
                SceneDiff::Replace { array, bytes, len } => {
                    if bytes.len() != *len as usize * array.record_bytes() {
                        return Err(ApplyError::BadReplace { array: *array });
                    }
                    lens.insert(*array, *len as usize);
                }
                SceneDiff::Write {
                    array,
                    offset,
                    bytes,
                } => {
                    let rb = array.record_bytes();
                    let end = *offset as usize + bytes.len() / rb;
                    if !bytes.len().is_multiple_of(rb) || end > len(&lens, *array) {
                        return Err(ApplyError::BadWrite { array: *array });
                    }
                }
                SceneDiff::LensSet { array, bytes, .. } => {
                    if array.is_plate() || bytes.len() != len(&lens, *array) * LENS_ENTRY_BYTES {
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
        // Arrays whose CPU copy changed by lens sets: written whole once at
        // the end.
        let mut rewrite: BTreeSet<ArrayId> = BTreeSet::new();
        for d in &batch.diffs {
            match d {
                SceneDiff::Replace { array, bytes, .. } => {
                    rewrite.remove(array);
                    if bytes.is_empty() {
                        // A chunk that is gone, or an array left empty.
                        if let Some(old) = self.arrays.remove(array).and_then(|a| a.id) {
                            self.renderer.remove_instances(old);
                        }
                        continue;
                    }
                    let new = match role(*array) {
                        None => self.renderer.upload_building_bytes(bytes),
                        Some(r) => self.renderer.upload_block_bytes(bytes, r),
                    }
                    .expect("checked: whole records");
                    let a = self.arrays.entry(*array).or_default();
                    if let Some(old) = a.id.replace(new) {
                        self.renderer.remove_instances(old);
                    }
                    a.bytes.clear();
                    a.bytes.extend_from_slice(bytes);
                }
                SceneDiff::Write {
                    array,
                    offset,
                    bytes,
                } => {
                    let Some(a) = self.arrays.get_mut(array) else {
                        continue;
                    };
                    let start = *offset as usize * array.record_bytes();
                    a.bytes[start..start + bytes.len()].copy_from_slice(bytes);
                    if !rewrite.contains(array)
                        && let Some(id) = a.id
                    {
                        self.renderer.write_record_bytes(id, *offset, bytes);
                    }
                }
                SceneDiff::LensSet { slot, array, bytes } => {
                    let (h, c) = array.slot_offsets(*slot);
                    let rb = array.record_bytes();
                    let Some(a) = self.arrays.get_mut(array) else {
                        continue;
                    };
                    for (rec, e) in a
                        .bytes
                        .chunks_exact_mut(rb)
                        .zip(bytes.as_chunks::<LENS_ENTRY_BYTES>().0)
                    {
                        rec[h..h + 4].copy_from_slice(&e[0..4]);
                        rec[c..c + 4].copy_from_slice(&e[4..8]);
                    }
                    rewrite.insert(*array);
                }
                SceneDiff::Show { slot } => {
                    let to = slot_blend(*slot);
                    if self.animations.lens_target() != to {
                        self.animations.start_lens_blend(now_ms, to);
                    }
                }
                SceneDiff::Floors { offset, words } => {
                    self.renderer.write_floors(*offset, words);
                    let (o, end) = (*offset as usize, *offset as usize + words.len());
                    if self.floor_words.len() < end {
                        self.floor_words.resize(end, 0);
                    }
                    self.floor_words[o..end].copy_from_slice(words);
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
                    // Hysteresis and fades carry over only to the same tile
                    // tree: an update that rebuilt chunks without changing
                    // any tile keeps them (#102); another tree would be
                    // wrong.
                    let same = self
                        .snapshot
                        .as_ref()
                        .is_some_and(|old| same_tiles(&old.data, &s.data));
                    if !same {
                        self.previous = None;
                    }
                    self.snapshot = Some(s.clone());
                }
                SceneDiff::Stage(s) => self.stage = Some(*s),
            }
        }
        for array in rewrite {
            if let Some(a) = self.arrays.get(&array)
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
                // Text, tone-map and pick draws come out of the same 200
                // (decision 0004): selection gets what they leave. With
                // labels on, text can take both font draws. A pick's draws
                // (#109) are always kept back, so hovering never changes the
                // selection.
                let reserved = match self.labels {
                    Some(_) => {
                        self.renderer.post_draw_calls()
                            + self.renderer.text_draw_calls().max(2)
                            + crate::PICK_MAX_DRAWS
                            + self.renderer.ribbon_draw_reserve()
                    }
                    None => self.renderer.reserved_draw_calls(),
                };
                let caps = Caps {
                    draw_calls: self.caps.draw_calls.saturating_sub(reserved),
                    ..self.caps
                };
                let sel = select_faded(&s.data, &view, caps, &lod, self.previous.as_ref(), now_ms);
                if self.zoom.is_some() {
                    let slot = shown_slot(&self.animations);
                    let arrays = &self.arrays;
                    let data: &SceneData = &s.data;
                    let height = |chunk: u32, shape: Shape, i: u32| {
                        lens_height(arrays, data, slot, chunk, shape, i)
                    };
                    self.zoom_probe = Some(probe(data, &view, &sel, height));
                }
                for b in sel.plates.iter().chain(&sel.batches) {
                    let Some(buffer) = self.arrays.get(&array_of(b)).and_then(|a| a.id) else {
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
        self.prepared_text_draws = self.renderer.reserved_draw_calls();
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
            || self.prepared_text_draws != self.renderer.reserved_draw_calls()
            || stale_fades
        {
            self.prepare_at(camera, now_ms);
        }
    }

    /// Places this frame's labels for the prepared selection and hands them
    /// to the text pass, with the caller's own text.
    fn update_labels(&mut self, camera: &MapCamera, now_ms: f64) {
        let Some(labels) = &mut self.labels else {
            return;
        };
        labels.items.clone_from(&self.text);
        match (&self.snapshot, &self.pending, &self.zoom) {
            (Some(s), Some(sel), Some(zoom)) => {
                let view = view_of(camera);
                let slot = shown_slot(&self.animations);
                let (arrays, data) = (&self.arrays, &*s.data);
                let height = |chunk: u32, shape: Shape, i: u32| {
                    lens_height(arrays, data, slot, chunk, shape, i)
                };
                // Floor labels follow the strips the shader draws; with no
                // floor table yet, the source's floors.
                let words = &self.floor_words;
                let drawn =
                    |chunk: u32, shape: Shape, i: u32, out: &mut Vec<atlas_scene::Floor>| {
                        let strip = building_strip(arrays, chunk, shape, i);
                        atlas_scene::floors_from_strip(words, strip, out);
                    };
                let fade = if self.animations.reduced_motion() {
                    0.0
                } else {
                    LABEL_FADE_MS
                };
                // Placement measures at the size drawn: display scale times
                // the text scale the renderer applies (SDD 17.4).
                let text_scale = self.renderer.text_scale();
                let scale = self.label_display_scale * text_scale;
                let mut params = *labels.labeler.params();
                if params.fade_ms != fade || params.scale != scale {
                    params.fade_ms = fade;
                    params.scale = scale;
                    labels.labeler.set_params(params);
                }
                let frame = LabelFrame {
                    scene: data,
                    view: &view,
                    view_proj: camera.view_proj_f64().to_cols_array_2d(),
                    selection: sel,
                    level: zoom.level(),
                    height: &height,
                    focus: labels.focus,
                    now_ms,
                    // The highlight's counts change label text too.
                    version: self.version ^ (self.highlight_generation << 40),
                    floors: (words.len() > 1).then_some(&drawn as _),
                };
                let clock = Stopwatch::start();
                let now_us = || (clock.ms() * 1000.0) as u64;
                let budget = match self.label_steps {
                    Some(n) => Budget::Steps(n),
                    None => Budget::Clock {
                        now_us: &now_us,
                        limit_us: BUDGET_US_LABELS,
                    },
                };
                let counted =
                    self.highlight_counts
                        .as_deref()
                        .map(|counts| atlas_scene::CountedLabels {
                            inner: &*labels.source,
                            counts,
                        });
                let source: &dyn atlas_scene::LabelSource = match &counted {
                    Some(c) => c,
                    None => &*labels.source,
                };
                let placed =
                    labels
                        .labeler
                        .place(&frame, source, &crate::labels::FontMeasure, budget);
                crate::labels::to_text_items(
                    placed,
                    text_scale,
                    self.renderer.theme(),
                    &mut labels.items,
                );
                labels.stats = labels.labeler.stats();
                // A step budget reads no clock: time placement here so the
                // stats still give it.
                if self.label_steps.is_some() {
                    labels.stats.elapsed_us = now_us();
                }
                if let Some(until) = labels.stats.fading_until {
                    self.animations.register(crate::labels::LABEL_FADE, until);
                }
            }
            _ => {
                labels.labeler.reset();
                labels.stats = LabelStats::default();
            }
        }
        self.renderer.draw_text(&labels.items);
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
                    let a = array_of(b);
                    self.arrays
                        .get(&a)
                        .is_none_or(|g| b.range.end as usize > g.len(a) || g.id.is_none())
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
                let previous = z.level();
                z.update(&p, now_ms, self.lod.min_dwell_ms);
                // A switch held back by the minimum stay: keep drawing until
                // the stay ends, so the level settles on a still camera.
                // A cut has no fade to keep the shell awake. Labels and
                // floors in the frame just drawn still used the old level.
                let until = if self.animations.reduced_motion() && z.level() != previous {
                    Some(now_ms.next_up())
                } else {
                    z.held_until(&p, self.lod.min_dwell_ms)
                };
                match until {
                    Some(until) => self.animations.register(ZOOM_SETTLE_ANIM, until),
                    None => self.animations.cancel(ZOOM_SETTLE_ANIM),
                }
                self.follow_floors(now_ms);
            }
            // Fades: keep drawing until a frame without any was drawn. The
            // selection may have been prepared before `now_ms`
            // ([`MapRenderer::prepare`]), so a frame drawn after the last
            // fade's end can still show it: ask for one more. A change
            // waiting for room to fade keeps the loop drawing too, so that
            // it fades or cuts on a still camera.
            match self
                .previous
                .as_ref()
                .and_then(|s| fades_end_ms(s, &self.lod))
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
        self.sync_pulses();
        self.ensure_prepared(camera, now_ms);
        self.update_labels(camera, now_ms);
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
        self.sync_pulses();
        self.ensure_prepared(camera, now_ms);
        self.update_labels(camera, now_ms);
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

/// The lens slot shown (or being blended to).
fn shown_slot(animations: &Animations) -> Slot {
    if animations.lens_target() >= 0.5 {
        Slot::B
    } else {
        Slot::A
    }
}

/// The map's GPU arrays by id.
type Arrays = BTreeMap<ArrayId, GpuArray>;

/// Lens height of building `i` of `shape` in chunk `chunk` (its key) in
/// `slot`, from the bytes on the GPU, else the scene's own.
fn lens_height(
    arrays: &Arrays,
    data: &SceneData,
    slot: Slot,
    chunk: u32,
    shape: Shape,
    i: u32,
) -> f32 {
    let array = ArrayId::new(chunk, ArrayKind::Buildings(shape));
    let at = i as usize * BUILDING_RECORD_BYTES + array.slot_offsets(slot).0;
    arrays
        .get(&array)
        .and_then(|a| a.bytes.get(at..at + 4))
        .map_or_else(
            || {
                data.chunk_index(chunk)
                    .map_or(0.0, |c| data.buildings(c as u32, shape)[i as usize].height)
            },
            |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        )
}

/// Floor strip reference of building `i` of `shape` in chunk `chunk` (its
/// key), 0 for none.
fn building_strip(arrays: &Arrays, chunk: u32, shape: Shape, i: u32) -> u32 {
    let array = ArrayId::new(chunk, ArrayKind::Buildings(shape));
    let at =
        i as usize * BUILDING_RECORD_BYTES + std::mem::offset_of!(crate::BuildingInstance, strip);
    arrays
        .get(&array)
        .and_then(|a| a.bytes.get(at..at + 4))
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Record sizes the map relies on, checked at compile time against the
/// renderer's instance types.
const _: () = {
    assert!(BUILDING_RECORD_BYTES == size_of::<crate::BuildingInstance>());
    assert!(BLOCK_RECORD_BYTES == size_of::<crate::BlockInstance>());
};

#[cfg(test)]
mod tests {

    /// A change waiting for room keeps the loop drawing until it is due to
    /// fade or cut, even with no fade running (#278).
    #[test]
    fn a_waiting_change_keeps_the_fade_animation() {
        use atlas_scene::{Fade, Held, Rep};
        let lod = LodParams::default();
        let mut sel = Selection::default();
        assert_eq!(fades_end_ms(&sel, &lod), None);
        sel.held.push(Held {
            node: 3,
            old: vec![(3, Rep::Districts)],
            new: vec![(4, Rep::Modules)],
            asked_ms: 1_000.0,
        });
        assert_eq!(fades_end_ms(&sel, &lod), Some(1_000.0 + lod.fade_wait_ms));
        sel.fades.push(Fade {
            node: 9,
            out: vec![(9, Rep::Districts)],
            inc: vec![(10, Rep::Modules)],
            start_ms: 1_100.0,
            asked_ms: 1_100.0,
        });
        assert_eq!(fades_end_ms(&sel, &lod), Some(1_100.0 + lod.fade_ms));
    }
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
