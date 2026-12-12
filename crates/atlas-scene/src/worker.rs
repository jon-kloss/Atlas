//! The scene worker: builds and updates the scene off the main thread and
//! sends it as small diffs (SDD 18.6, 18.2, 17.3).
//!
//! [`SceneWorker::handle`] is pure and synchronous: a message and the time
//! in, diff batches out. On the desktop [`spawn`] runs it on its own thread
//! behind two channels; on the web, where `atlas-scene` has no threads, the
//! caller invokes `handle` directly.
//!
//! - A build emits one batch per stage, in order: ground, plots, buildings,
//!   measured. Each batch carries a [`SceneSnapshot`] whose spans match the
//!   arrays it replaces, so each stage is drawable by itself.
//! - A lens switch writes the new lens set into the slot not shown and
//!   tells the renderer to blend toward it. A second switch during the
//!   400 ms blend waits for the blend to end (latest switch wins).
//! - An update rebuilds the scene for the new input, replaces only the
//!   arrays whose bytes changed (length and FNV-1a checksum), and marks the
//!   changed files [`BuildingFlags::UPDATING`] for 400 ms. Both lens slots
//!   get the new values, so changed heights snap; the pulse shows the
//!   change.
//! - Inputs carry a version; an input older than the last one built is
//!   stale and dropped, so batch versions only rise.

use std::sync::Arc;

use atlas_layout::{BatchReport, City, TileTree};

use crate::data::{BlockRecord, BuildingRecord, FLAT_HEIGHT, SceneData, shape_height};
use crate::diff::{ARRAY_COUNT, ArrayId, DiffBatch, SceneDiff, SceneSnapshot, SceneStage, Slot};
use crate::input::{BuildingFlags, FileIn, SceneInput, Shape};
use crate::lens::{
    ColourSource, LensError, LensId, LensPlan, LensSet, LensValues, ThemeRamps, build_lens_set,
    unit_colour_index, unit_colour_table,
};
use crate::record::{BUILDING_RECORD_BYTES, LENS_ENTRY_BYTES, fnv1a, put_block, put_building};

/// How long changed buildings pulse, ms (SDD 4.4: data changes over 400 ms).
pub const PULSE_MS: u64 = 400;
/// How long a lens blend lasts, ms (SDD 9 "Transitions").
pub const BLEND_MS: u64 = 400;

/// Everything a scene is built from, owned so it can cross to the worker.
#[derive(Clone, Debug)]
pub struct SceneSource {
    pub city: Arc<City>,
    /// One entry per [`City::buildings`], in the same order.
    pub files: Arc<[FileIn]>,
    /// Number of units; every `FileIn::unit` is below it.
    pub unit_count: u32,
}

impl SceneSource {
    /// The borrowed input. Panics like [`SceneInput::new`] on a caller bug.
    #[must_use]
    pub fn input(&self) -> SceneInput<'_> {
        SceneInput::new(&self.city, &self.files, self.unit_count)
    }
}

/// What colours a file under an owned lens.
#[derive(Clone, Debug)]
pub enum LensColour {
    /// A category per file (the unit).
    Category(Arc<[u32]>),
    /// A value per file on a ramp.
    Sequential(Arc<[f32]>),
    /// The height values drive the colour too (the Size lens).
    Height,
}

/// A lens and its per-file values, owned. One entry per file.
#[derive(Clone, Debug)]
pub struct LensInput {
    pub id: LensId,
    pub height: Arc<[f32]>,
    pub colour: LensColour,
}

impl LensInput {
    #[must_use]
    pub fn values(&self) -> LensValues<'_> {
        LensValues {
            height: &self.height,
            colour: match &self.colour {
                LensColour::Category(c) => ColourSource::Category(c),
                LensColour::Sequential(c) => ColourSource::Sequential(c),
                LensColour::Height => ColourSource::Sequential(&self.height),
            },
        }
    }
}

/// A message to the worker.
#[derive(Clone, Debug)]
pub enum SceneMsg {
    /// Build the scene from scratch, stage by stage up to `upto`. With
    /// `lens`, the measured stage uses it; without, the city's own heights.
    Build {
        input_version: u64,
        source: SceneSource,
        lens: Option<LensInput>,
        upto: SceneStage,
    },
    /// The input changed (a layout batch or changed files). `changed` are
    /// file indices in the new source; files the `report` moved, added or
    /// resized are added to them through [`City::building_nodes`]. `lens`
    /// is the shown lens's new values, if they changed.
    Update {
        input_version: u64,
        source: SceneSource,
        changed: Vec<u32>,
        report: Option<BatchReport>,
        lens: Option<LensInput>,
    },
    /// Reach the measured stage, with a lens or the city's own heights.
    Measure(Option<LensInput>),
    /// Switch lens. Before the measured stage, the same as `Measure`.
    Lens(LensInput),
    /// Floor table words from `offset` on, and new strip references as
    /// `(file index, strip)` (#99). Strips are reset by a build or update.
    Floors {
        offset: u32,
        words: Arc<[u32]>,
        strips: Vec<(u32, u32)>,
    },
    /// Time passed: end the pulse, start a switch that waited for a blend.
    Tick,
}

/// Fixed settings of a worker.
#[derive(Clone, Copy, Debug)]
pub struct WorkerConfig {
    /// Leaf tile side in cells, for [`TileTree::build`].
    pub leaf_cells: u32,
    pub ramps: ThemeRamps,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        WorkerConfig {
            leaf_cells: 64,
            ramps: ThemeRamps::NIGHT,
        }
    }
}

/// Builds the scene and turns every change into diff batches.
#[derive(Debug)]
pub struct SceneWorker {
    config: WorkerConfig,
    /// Version of the last batch emitted.
    version: u64,
    /// Version of the last input built.
    input_version: Option<u64>,
    source: Option<SceneSource>,
    data: Option<Arc<SceneData>>,
    plan: Option<LensPlan>,
    stage: Option<SceneStage>,
    /// The lens shown (or about to be measured with).
    lens: Option<LensInput>,
    /// Lens values in each slot; `None` means the city's own values.
    slots: [Option<Arc<LensSet>>; 2],
    shown: Slot,
    blend_end: u64,
    pending: Option<LensInput>,
    /// Per file: pulsing. Empty when nothing pulses.
    updating: Vec<bool>,
    pulse_end: Option<u64>,
    /// Per file: floor strip reference. Empty when none.
    strips: Vec<u32>,
    /// Length and checksum of what the consumer holds, per array.
    sums: [Option<(usize, u64)>; ARRAY_COUNT],
    last_error: Option<LensError>,
}

/// How records are written at a stage.
struct Look<'a> {
    stage: SceneStage,
    slots: [Option<&'a LensSet>; 2],
    files: &'a [FileIn],
    unit_colours: [u32; 16],
    updating: &'a [bool],
    strips: &'a [u32],
}

impl Look<'_> {
    fn unit_colour(&self, file: u32) -> u32 {
        let u = self.files.get(file as usize).map_or(0, |f| f.unit);
        self.unit_colours[unit_colour_index(u)]
    }

    fn building(&self, out: &mut Vec<u8>, shape: usize, i: usize, r: &BuildingRecord) {
        let (a, b) = match self.stage {
            SceneStage::Ground | SceneStage::Plots => {
                let v = (r.height.min(FLAT_HEIGHT), self.unit_colour(r.file));
                (v, v)
            }
            SceneStage::Buildings => {
                let shape = Shape::from_u8(r.shape).unwrap_or(Shape::Tower);
                let v = (shape_height(shape, 1.0), self.unit_colour(r.file));
                (v, v)
            }
            SceneStage::Measured => {
                let of =
                    |s: Option<&LensSet>| s.map_or((r.height, r.color), |s| s.buildings[shape][i]);
                (of(self.slots[0]), of(self.slots[1]))
            }
        };
        let f = r.file as usize;
        let mut flags = r.flags;
        if self.updating.get(f).copied().unwrap_or(false) {
            flags |= BuildingFlags::UPDATING.0;
        }
        let strip = self.strips.get(f).copied().unwrap_or(0);
        put_building(out, r, a, b, flags, strip);
    }

    fn block(&self, out: &mut Vec<u8>, array: ArrayId, i: usize, r: &BlockRecord) {
        let (a, b) = match (self.stage, array) {
            (_, ArrayId::DistrictPlates | ArrayId::ModulePlates | ArrayId::RegionPlates) => {
                ((r.height, r.color), (r.height, r.color))
            }
            (SceneStage::Ground | SceneStage::Plots, _) => {
                let v = (r.height.min(FLAT_HEIGHT), r.color);
                (v, v)
            }
            (SceneStage::Buildings, _) => {
                let v = (r.height.min(1.0), r.color);
                (v, v)
            }
            (SceneStage::Measured, _) => {
                let of = |s: Option<&LensSet>| {
                    s.map_or((r.height, r.color), |s| match array {
                        ArrayId::ModuleBlocks => s.module_blocks[i],
                        ArrayId::RegionBlocks => s.region_blocks[i],
                        _ => s.district_blocks[i],
                    })
                };
                (of(self.slots[0]), of(self.slots[1]))
            }
        };
        put_block(out, r, a, b);
    }

    fn encode(&self, data: &SceneData, array: ArrayId) -> Vec<u8> {
        let mut out = Vec::with_capacity(record_count(data, array) * array.record_bytes());
        match array {
            ArrayId::Buildings(s) => {
                for (i, r) in data.buildings[s.index()].iter().enumerate() {
                    self.building(&mut out, s.index(), i, r);
                }
            }
            _ => {
                for (i, r) in blocks_of(data, array).iter().enumerate() {
                    self.block(&mut out, array, i, r);
                }
            }
        }
        out
    }
}

fn blocks_of(data: &SceneData, array: ArrayId) -> &[BlockRecord] {
    match array {
        ArrayId::ModuleBlocks => &data.module_blocks,
        ArrayId::DistrictBlocks => &data.district_blocks,
        ArrayId::DistrictPlates => &data.district_plates,
        ArrayId::ModulePlates => &data.module_plates,
        ArrayId::RegionBlocks => &data.region_blocks,
        ArrayId::RegionPlates => &data.region_plates,
        ArrayId::Buildings(_) => &[],
    }
}

fn record_count(data: &SceneData, array: ArrayId) -> usize {
    match array {
        ArrayId::Buildings(s) => data.buildings[s.index()].len(),
        _ => blocks_of(data, array).len(),
    }
}

/// The bytes of every array of `data` with lens slots `slots` (`None`: the
/// city's own values), by [`ArrayId::index`]: what a consumer holds after a
/// build with no pulse and no floor strips. The reference the diff streams
/// are tested against.
#[must_use]
pub fn encode_scene(data: &SceneData, slots: [Option<&LensSet>; 2]) -> [Vec<u8>; ARRAY_COUNT] {
    let look = Look {
        stage: SceneStage::Measured,
        slots,
        files: &[],
        unit_colours: [0; 16],
        updating: &[],
        strips: &[],
    };
    std::array::from_fn(|i| look.encode(data, ArrayId::ALL[i]))
}

/// The lens-set entries of `array`, or `None` for a plate array.
fn lens_bytes(set: &LensSet, array: ArrayId) -> Option<Vec<u8>> {
    let entries: &[(f32, u32)] = match array {
        ArrayId::Buildings(s) => &set.buildings[s.index()],
        ArrayId::ModuleBlocks => &set.module_blocks,
        ArrayId::DistrictBlocks => &set.district_blocks,
        ArrayId::RegionBlocks => &set.region_blocks,
        ArrayId::DistrictPlates | ArrayId::ModulePlates | ArrayId::RegionPlates => return None,
    };
    let mut out = Vec::with_capacity(entries.len() * LENS_ENTRY_BYTES);
    for &(h, c) in entries {
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&c.to_le_bytes());
    }
    Some(out)
}

/// Positions of `files` (a per-file mask) in each building array, as runs
/// `(shape, start, end)`.
fn runs_of(data: &SceneData, mask: &[bool]) -> Vec<(usize, usize, usize)> {
    let mut runs = Vec::new();
    for (s, arr) in data.buildings.iter().enumerate() {
        let mut open: Option<usize> = None;
        for (i, r) in arr.iter().enumerate() {
            let hit = mask.get(r.file as usize).copied().unwrap_or(false);
            match (hit, open) {
                (true, None) => open = Some(i),
                (false, Some(st)) => {
                    runs.push((s, st, i));
                    open = None;
                }
                _ => {}
            }
        }
        if let Some(st) = open {
            runs.push((s, st, arr.len()));
        }
    }
    runs
}

impl SceneWorker {
    #[must_use]
    pub fn new(config: WorkerConfig) -> SceneWorker {
        SceneWorker {
            config,
            version: 0,
            input_version: None,
            source: None,
            data: None,
            plan: None,
            stage: None,
            lens: None,
            slots: [None, None],
            shown: Slot::A,
            blend_end: 0,
            pending: None,
            updating: Vec::new(),
            pulse_end: None,
            strips: Vec::new(),
            sums: [None; ARRAY_COUNT],
            last_error: None,
        }
    }

    /// Sets the sequential lens ramp of later lens sets: the theme changed
    /// (#108). Lens sets already sent keep their colours; send the shown lens
    /// again (`SceneMsg::Lens`) to recolour the map.
    pub fn set_ramps(&mut self, ramps: ThemeRamps) {
        self.config.ramps = ramps;
    }

    /// The sequential lens ramp lens sets are built with.
    #[must_use]
    pub fn ramps(&self) -> ThemeRamps {
        self.config.ramps
    }

    /// Version of the last batch emitted; 0 before any.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The stage reached, if a build has started.
    #[must_use]
    pub fn stage(&self) -> Option<SceneStage> {
        self.stage
    }

    /// The lens slot shown (or being blended to).
    #[must_use]
    pub fn shown(&self) -> Slot {
        self.shown
    }

    /// The scene data of the last snapshot.
    #[must_use]
    pub fn data(&self) -> Option<&Arc<SceneData>> {
        self.data.as_ref()
    }

    /// The last lens set that could not be built, if any (its message was
    /// ignored).
    #[must_use]
    pub fn last_error(&self) -> Option<LensError> {
        self.last_error
    }

    /// When the worker next has something to do without a message, ms on
    /// the caller's clock: the end of a pulse or of a blend a switch waits
    /// for. Send [`SceneMsg::Tick`] then.
    #[must_use]
    pub fn next_deadline(&self) -> Option<u64> {
        let blend = self.pending.as_ref().map(|_| self.blend_end);
        match (blend, self.pulse_end) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Handles one message at time `now_ms` (any monotonic clock in ms) and
    /// returns the batches it produced, in order.
    pub fn handle(&mut self, msg: SceneMsg, now_ms: u64) -> Vec<DiffBatch> {
        let mut out = Vec::new();
        self.handle_with(msg, now_ms, &mut |b| out.push(b));
        out
    }

    /// Like [`SceneWorker::handle`], but hands each batch to `emit` as soon
    /// as it is ready, so a build's first stage is on its way before the
    /// later ones are computed.
    pub fn handle_with(&mut self, msg: SceneMsg, now_ms: u64, emit: &mut dyn FnMut(DiffBatch)) {
        match msg {
            SceneMsg::Build {
                input_version,
                source,
                lens,
                upto,
            } => {
                if self.fresh(input_version) {
                    self.build(source, lens, upto, emit);
                }
            }
            SceneMsg::Update {
                input_version,
                source,
                changed,
                report,
                lens,
            } => {
                if self.fresh(input_version) {
                    self.update(source, &changed, report.as_ref(), lens, now_ms, emit);
                }
            }
            SceneMsg::Measure(lens) => self.measure(lens, emit),
            SceneMsg::Lens(lens) => {
                if self.stage == Some(SceneStage::Measured) {
                    self.switch(lens, now_ms, emit);
                } else {
                    self.measure(Some(lens), emit);
                }
            }
            SceneMsg::Floors {
                offset,
                words,
                strips,
            } => self.floors(offset, words, &strips, emit),
            SceneMsg::Tick => self.tick(now_ms, emit),
        }
    }

    /// Whether an input of version `v` is newer than the last one built;
    /// records it if so.
    fn fresh(&mut self, v: u64) -> bool {
        if self.input_version.is_some_and(|last| v <= last) {
            return false;
        }
        self.input_version = Some(v);
        true
    }

    fn batch(&mut self, diffs: Vec<SceneDiff>) -> DiffBatch {
        self.version += 1;
        DiffBatch {
            version: self.version,
            diffs,
        }
    }

    fn snapshot(&self) -> SceneDiff {
        SceneDiff::Snapshot(SceneSnapshot {
            version: self.version + 1,
            data: Arc::clone(self.data.as_ref().expect("data")),
        })
    }

    /// Encodes every array at the current state and returns `Replace` for
    /// each whose length or checksum differs from what the consumer holds.
    fn replace_changed(&mut self) -> Vec<SceneDiff> {
        let Some(data) = self.data.clone() else {
            return Vec::new();
        };
        let mut diffs = Vec::new();
        let encoded: Vec<Vec<u8>> = {
            let look = self.look();
            ArrayId::ALL
                .iter()
                .map(|&a| look.encode(&data, a))
                .collect()
        };
        for (array, bytes) in ArrayId::ALL.into_iter().zip(encoded) {
            let sum = (bytes.len(), fnv1a(&bytes));
            if self.sums[array.index()] != Some(sum) {
                self.sums[array.index()] = Some(sum);
                diffs.push(SceneDiff::Replace {
                    array,
                    len: (bytes.len() / array.record_bytes()) as u32,
                    bytes: bytes.into(),
                });
            }
        }
        diffs
    }

    /// Forgets the checksums of `arrays` after writes or lens sets, so
    /// the next update replaces them whole. Cheaper than re-encoding the
    /// arrays to checksum them again.
    fn forget(&mut self, arrays: &[ArrayId]) {
        for a in arrays {
            self.sums[a.index()] = None;
        }
    }

    fn look(&self) -> Look<'_> {
        Look {
            stage: self.stage.unwrap_or(SceneStage::Ground),
            slots: [self.slots[0].as_deref(), self.slots[1].as_deref()],
            files: self.source.as_ref().map_or(&[], |s| &s.files),
            unit_colours: unit_colour_table(),
            updating: &self.updating,
            strips: &self.strips,
        }
    }

    /// The lens set of `lens` over the current data, or `None` (and the
    /// error kept) when its values do not fit.
    fn lens_set(&mut self, lens: &LensInput) -> Option<Arc<LensSet>> {
        let (Some(source), Some(data)) = (self.source.clone(), self.data.clone()) else {
            return None;
        };
        let input = source.input();
        if self.plan.is_none() {
            self.plan = Some(LensPlan::new(&input, &data));
        }
        let plan = self.plan.as_ref().expect("plan");
        match build_lens_set(&input, plan, &data, &lens.values(), self.config.ramps) {
            Ok(set) => Some(Arc::new(set)),
            Err(e) => {
                self.last_error = Some(e);
                None
            }
        }
    }

    fn build(
        &mut self,
        source: SceneSource,
        lens: Option<LensInput>,
        upto: SceneStage,
        emit: &mut dyn FnMut(DiffBatch),
    ) {
        let input = source.input();
        let tree = TileTree::build(&source.city, self.config.leaf_cells);
        let ground = SceneData::ground(&input, tree.clone());
        self.source = Some(source.clone());
        self.data = Some(Arc::new(ground));
        self.plan = None;
        self.slots = [None, None];
        self.shown = Slot::A;
        self.blend_end = 0;
        self.pending = None;
        self.updating.clear();
        self.pulse_end = None;
        self.strips.clear();
        self.sums = [None; ARRAY_COUNT];
        self.lens = lens;
        self.stage = Some(SceneStage::Ground);
        let mut diffs = self.replace_changed();
        diffs.push(self.snapshot());
        diffs.push(SceneDiff::Stage(SceneStage::Ground));
        diffs.push(SceneDiff::Show { slot: Slot::A });
        let b = self.batch(diffs);
        emit(b);
        if upto == SceneStage::Ground {
            return;
        }

        self.data = Some(Arc::new(SceneData::build(&input, tree)));
        for stage in [SceneStage::Plots, SceneStage::Buildings] {
            self.stage = Some(stage);
            let mut diffs = self.replace_changed();
            if stage == SceneStage::Plots {
                diffs.push(self.snapshot());
            }
            diffs.push(SceneDiff::Stage(stage));
            let b = self.batch(diffs);
            emit(b);
            if upto == stage {
                return;
            }
        }
        let lens = self.lens.take();
        self.measure(lens, emit);
    }

    fn measure(&mut self, lens: Option<LensInput>, emit: &mut dyn FnMut(DiffBatch)) {
        if self.data.is_none() || self.stage <= Some(SceneStage::Ground) {
            // Nothing to measure yet: the ground stage has no buildings.
            // The lens is kept for the next build or update.
            self.lens = lens;
            return;
        }
        let set = lens.as_ref().and_then(|l| self.lens_set(l));
        if lens.is_some() && set.is_none() {
            // Values that do not fit are ignored (see `last_error`).
            return;
        }
        // A measure overtakes a switch waiting for a blend: both slots get
        // the new values, so there is nothing left to blend.
        self.pending = None;
        self.blend_end = 0;
        self.slots = [set.clone(), set];
        self.lens = lens;
        self.stage = Some(SceneStage::Measured);
        let mut diffs = self.replace_changed();
        diffs.push(SceneDiff::Stage(SceneStage::Measured));
        let b = self.batch(diffs);
        emit(b);
    }

    fn switch(&mut self, lens: LensInput, now_ms: u64, emit: &mut dyn FnMut(DiffBatch)) {
        if now_ms < self.blend_end {
            // The shown slot is mid-blend: write the hidden one after.
            self.pending = Some(lens);
            return;
        }
        let Some(set) = self.lens_set(&lens) else {
            return;
        };
        let hidden = self.shown.other();
        let mut diffs = Vec::new();
        let mut arrays = Vec::new();
        for array in ArrayId::ALL {
            if let Some(bytes) = lens_bytes(&set, array) {
                arrays.push(array);
                diffs.push(SceneDiff::LensSet {
                    slot: hidden,
                    array,
                    bytes: bytes.into(),
                });
            }
        }
        diffs.push(SceneDiff::Show { slot: hidden });
        self.slots[hidden as usize] = Some(set);
        self.shown = hidden;
        self.blend_end = now_ms + BLEND_MS;
        self.lens = Some(lens);
        self.forget(&arrays);
        let b = self.batch(diffs);
        emit(b);
    }

    fn update(
        &mut self,
        source: SceneSource,
        changed: &[u32],
        report: Option<&BatchReport>,
        lens: Option<LensInput>,
        now_ms: u64,
        emit: &mut dyn FnMut(DiffBatch),
    ) {
        let Some(stage) = self.stage.filter(|&s| s >= SceneStage::Buildings) else {
            // Nothing built yet, or only the ground: build from scratch.
            let lens = lens.or_else(|| self.lens.take());
            self.build(source, lens, SceneStage::Measured, emit);
            return;
        };
        let n = source.files.len();
        let mut updating = vec![false; n];
        for &f in changed {
            if let Some(u) = updating.get_mut(f as usize) {
                *u = true;
            }
        }
        if let Some(report) = report {
            let mut ids: Vec<_> = report.moved.iter().map(|m| m.node).collect();
            ids.sort_unstable();
            for (f, id) in source.city.building_nodes.iter().enumerate() {
                if ids.binary_search(id).is_ok() {
                    updating[f] = true;
                }
            }
        }
        let input = source.input();
        let tree = TileTree::build(&source.city, self.config.leaf_cells);
        self.data = Some(Arc::new(SceneData::build(&input, tree)));
        self.source = Some(source);
        self.plan = None;
        self.strips.clear();
        // A switch waiting for a blend is overtaken: its lens is the one
        // now shown, and both slots get it. Only new values (or a stage
        // already measured) measure: a lens kept for later does not.
        let previous = self.pending.take().or_else(|| self.lens.take());
        let mut stage = stage;
        let mut set = None;
        let mut kept = None;
        if let Some(l) = lens {
            set = self.lens_set(&l);
            if set.is_some() {
                kept = Some(l);
            }
        }
        // New values that do not fit (see `last_error`) leave the previous
        // lens in place, as `measure` does.
        if set.is_none()
            && let Some(l) = previous
        {
            if stage == SceneStage::Measured {
                set = self.lens_set(&l);
                if set.is_some() {
                    kept = Some(l);
                }
            } else {
                kept = Some(l);
            }
        }
        if set.is_some() {
            stage = SceneStage::Measured;
        }
        self.lens = kept;
        self.slots = [set.clone(), set];
        self.stage = Some(stage);
        self.blend_end = 0;
        self.pulse_end = updating.contains(&true).then_some(now_ms + PULSE_MS);
        self.updating = if self.pulse_end.is_some() {
            updating
        } else {
            Vec::new()
        };
        let mut diffs = self.replace_changed();
        diffs.push(self.snapshot());
        diffs.push(SceneDiff::Stage(stage));
        diffs.push(SceneDiff::Show { slot: self.shown });
        let b = self.batch(diffs);
        emit(b);
    }

    /// `Write` diffs re-encoding the records of the files in `mask`, and
    /// the arrays they touch.
    fn rewrite(&self, mask: &[bool]) -> (Vec<SceneDiff>, Vec<ArrayId>) {
        let Some(data) = self.data.as_ref() else {
            return (Vec::new(), Vec::new());
        };
        let look = self.look();
        let mut diffs = Vec::new();
        let mut arrays: Vec<ArrayId> = Vec::new();
        for (s, start, end) in runs_of(data, mask) {
            let mut bytes = Vec::with_capacity((end - start) * BUILDING_RECORD_BYTES);
            for (i, r) in data.buildings[s][start..end].iter().enumerate() {
                look.building(&mut bytes, s, start + i, r);
            }
            let array = ArrayId::Buildings(Shape::ALL[s]);
            if !arrays.contains(&array) {
                arrays.push(array);
            }
            diffs.push(SceneDiff::Write {
                array,
                offset: start as u32,
                bytes: bytes.into(),
            });
        }
        (diffs, arrays)
    }

    fn tick(&mut self, now_ms: u64, emit: &mut dyn FnMut(DiffBatch)) {
        if self.pending.is_some() && now_ms >= self.blend_end {
            let lens = self.pending.take().expect("pending");
            self.switch(lens, now_ms, emit);
        }
        if self.pulse_end.is_some_and(|end| now_ms >= end) {
            self.pulse_end = None;
            let mask = std::mem::take(&mut self.updating);
            let (diffs, arrays) = self.rewrite(&mask);
            if !diffs.is_empty() {
                self.forget(&arrays);
                let b = self.batch(diffs);
                emit(b);
            }
        }
    }

    fn floors(
        &mut self,
        offset: u32,
        words: Arc<[u32]>,
        strips: &[(u32, u32)],
        emit: &mut dyn FnMut(DiffBatch),
    ) {
        let n = self.source.as_ref().map_or(0, |s| s.files.len());
        let mut mask = vec![false; n];
        for &(f, strip) in strips {
            let f = f as usize;
            if f < n {
                if self.strips.len() < n {
                    self.strips.resize(n, 0);
                }
                if self.strips[f] != strip {
                    self.strips[f] = strip;
                    mask[f] = true;
                }
            }
        }
        let mut diffs = vec![SceneDiff::Floors { offset, words }];
        let (writes, arrays) = self.rewrite(&mask);
        diffs.extend(writes);
        self.forget(&arrays);
        let b = self.batch(diffs);
        emit(b);
    }
}

/// The desktop thread around a [`SceneWorker`].
#[cfg(not(target_arch = "wasm32"))]
pub use thread::{SceneHandle, spawn};

#[cfg(not(target_arch = "wasm32"))]
mod thread {
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use super::{SceneMsg, SceneWorker};
    use crate::diff::{DiffReceiver, diff_channel};

    /// The main thread's side of a worker thread. Sending never blocks.
    /// Dropping it stops the thread once its queue is done.
    #[derive(Debug)]
    pub struct SceneHandle {
        tx: Option<mpsc::Sender<SceneMsg>>,
        join: Option<JoinHandle<()>>,
    }

    impl SceneHandle {
        /// Queues a message. Returns false when the thread has stopped.
        pub fn send(&self, msg: SceneMsg) -> bool {
            self.tx.as_ref().is_some_and(|tx| tx.send(msg).is_ok())
        }

        /// Stops the thread after its queue and waits for it. Not for the
        /// main thread's frame loop: call it at shutdown.
        pub fn shutdown(mut self) {
            self.stop();
        }

        fn stop(&mut self) {
            self.tx = None;
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    impl Drop for SceneHandle {
        fn drop(&mut self) {
            // Closing the channel ends the thread; do not wait for it here.
            self.tx = None;
        }
    }

    /// Runs `worker` on a new thread. Messages go in through the handle;
    /// batches come out through the receiver, which the frame loop polls
    /// with [`DiffReceiver::try_recv`]. The worker's clock is ms since the
    /// spawn.
    ///
    /// # Panics
    /// If the thread cannot be started.
    #[must_use]
    pub fn spawn(mut worker: SceneWorker) -> (SceneHandle, DiffReceiver) {
        let (tx, rx) = mpsc::channel::<SceneMsg>();
        let (out, diffs) = diff_channel();
        let start = Instant::now();
        let now = move || start.elapsed().as_millis() as u64;
        let join = std::thread::Builder::new()
            .name("atlas-scene".into())
            .spawn(move || {
                loop {
                    let msg = match worker.next_deadline() {
                        Some(d) => {
                            let t = now();
                            if d <= t {
                                SceneMsg::Tick
                            } else {
                                match rx.recv_timeout(Duration::from_millis(d - t)) {
                                    Ok(m) => m,
                                    Err(RecvTimeoutError::Timeout) => SceneMsg::Tick,
                                    Err(RecvTimeoutError::Disconnected) => break,
                                }
                            }
                        }
                        None => match rx.recv() {
                            Ok(m) => m,
                            Err(_) => break,
                        },
                    };
                    let mut alive = true;
                    worker.handle_with(msg, now(), &mut |b| alive &= out.send(b));
                    if !alive {
                        break;
                    }
                }
            })
            .expect("start the scene thread");
        (
            SceneHandle {
                tx: Some(tx),
                join: Some(join),
            },
            diffs,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_take_the_earliest() {
        let mut w = SceneWorker::new(WorkerConfig::default());
        assert_eq!(w.next_deadline(), None);
        w.pulse_end = Some(500);
        assert_eq!(w.next_deadline(), Some(500));
        w.pending = Some(LensInput {
            id: LensId::Size,
            height: Arc::from(Vec::new()),
            colour: LensColour::Height,
        });
        w.blend_end = 300;
        assert_eq!(w.next_deadline(), Some(300));
    }
}
