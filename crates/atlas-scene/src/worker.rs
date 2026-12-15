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
//! - An update finds the anchor chunks whose files changed (a per-file
//!   compare of the old and new input), rebuilds only those chunks and the
//!   lens values of the chunks whose files or values changed (#102),
//!   replaces only the arrays whose bytes changed (length and FNV-1a
//!   checksum), and marks the changed files [`BuildingFlags::UPDATING`] for
//!   400 ms. Both lens slots get the new values, so changed heights snap;
//!   the pulse shows the change. A city that outgrows its root square, or
//!   whose containers change in structure, is built again whole; so is
//!   every lens value when a change moves a lens's 99th percentile.
//! - Records carry stable building ids ([`BuildingIds`], #234), not file
//!   indices. An update matches the new files to the old ones by node id
//!   ([`City::building_nodes`]; by index for a city without node ids), so
//!   adding or removing a file rebuilds only the chunk it is in, however
//!   far the indices of the later files shift.
//! - Inputs carry a version; an input older than the last one built is
//!   stale and dropped, so batch versions only rise.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use atlas_layout::{BatchReport, City, Container};

use crate::data::{
    BlockRecord, BuildingRecord, FLAT_HEIGHT, Grid, SceneData, TOP_CHUNK, shape_height,
};
use crate::diff::{ArrayId, ArrayKind, DiffBatch, SceneDiff, SceneSnapshot, SceneStage, Slot};
use crate::highlight::HighlightSet;
use crate::ids::{BuildingIds, FREE};
use crate::input::{BuildingFlags, FileIn, SceneInput, Shape};
use crate::lens::{
    ClassDef, ColourSource, LensError, LensId, LensPlan, LensSet, LensValues, Reuse, ThemeRamps,
    rebuild_lens_set_tiered, unit_colour_index, unit_colour_table,
};
use crate::paged::Paged;
use crate::record::{
    BLOCK_RECORD_BYTES, BUILDING_RECORD_BYTES, LENS_ENTRY_BYTES, put_block, put_building,
};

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
    /// A value per file on the two-hue ramp.
    TwoHue(Arc<[f32]>),
    /// A class per file, an index into the classes.
    Classes(Arc<[u8]>, &'static [ClassDef]),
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
                LensColour::TwoHue(c) => ColourSource::TwoHue(c),
                LensColour::Classes(c, classes) => ColourSource::Classes(c, classes),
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
    /// Light a set of files and dim the rest (#348), or `None` to light
    /// everything again. Once measured, the map blends to it like a lens
    /// switch; the set is kept across lens switches and updates.
    Highlight(Option<HighlightSet>),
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
    /// The files pulsing, as a list.
    pulsing: Vec<u32>,
    pulse_end: Option<u64>,
    /// Per file: floor strip reference. Empty when none.
    strips: Vec<u32>,
    /// Length and checksum of every chunk array the consumer holds; `None`
    /// when held but changed since (by writes or lens sets).
    sums: BTreeMap<ArrayId, Option<(usize, u64)>>,
    /// The bytes the consumer holds of every array of the top (plates and
    /// blocks above the anchor depth), kept up to date with every batch, so
    /// an update sends only the records that changed: the root's blocks
    /// alone are one per module.
    top_held: BTreeMap<ArrayKind, Vec<u8>>,
    /// What `top_held` was last encoded from: an update then encodes only
    /// the pages of the top that changed since.
    top_basis: Option<TopBasis>,
    /// Top arrays the consumer may hold from an earlier build, with
    /// unknown bytes: the next diff replaces or frees them.
    top_stale: BTreeSet<ArrayKind>,
    last_error: Option<LensError>,
    /// What the last update did, for measurement.
    last_update: UpdateStats,
    /// The highlight set, and its mask over `source` (one per file).
    highlight: Option<HighlightSet>,
    lit: Option<Arc<[bool]>>,
    /// The highlight's tiers over `source` (#449), for a tiered set.
    tiers: Option<Arc<[u8]>>,
}

/// The 99th percentiles (height, colour) a lens set may keep.
type Percentiles = Option<(f32, f32)>;

/// The state the consumer's top arrays were last encoded from.
#[derive(Debug)]
struct TopBasis {
    data: Arc<SceneData>,
    slots: [Option<Arc<LensSet>>; 2],
    stage: Option<SceneStage>,
}

/// A checksum of an array's bytes: FNV-1a over 64-bit words (the tail
/// bytes one by one). Only compared with itself, so the word form is free
/// to differ from [`crate::record::fnv1a`]; it is eight times fewer steps.
fn checksum(bytes: &[u8]) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01B3;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let (words, tail) = bytes.as_chunks::<8>();
    for w in words {
        h ^= u64::from_le_bytes(*w);
        h = h.wrapping_mul(PRIME);
    }
    for &b in tail {
        h ^= u64::from(b);
        h = h.wrapping_mul(PRIME);
    }
    h
}

/// Index of a top block kind in [`crate::TopBlocks::records`].
fn top_kind(kind: ArrayKind) -> Option<usize> {
    match kind {
        ArrayKind::ModuleBlocks => Some(0),
        ArrayKind::DistrictBlocks => Some(1),
        ArrayKind::RegionBlocks => Some(2),
        _ => None,
    }
}

/// Sorted, joined ranges.
fn join(mut v: Vec<std::ops::Range<usize>>) -> Vec<std::ops::Range<usize>> {
    v.sort_unstable_by_key(|r| r.start);
    let mut out: Vec<std::ops::Range<usize>> = Vec::with_capacity(v.len());
    for r in v {
        match out.last_mut() {
            Some(l) if r.start <= l.end => l.end = l.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// What one [`SceneMsg::Update`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdateStats {
    /// Chunks after the update.
    pub chunks: u32,
    /// Chunks whose buildings were rebuilt.
    pub rebuilt: u32,
    /// Chunks whose arrays were encoded again (rebuilt, new lens values,
    /// pulse or floor strips).
    pub encoded: u32,
    /// The whole scene was built again: the city outgrew its root square,
    /// or its containers changed in structure.
    pub full: bool,
    /// Bytes of the `Replace` and `Write` diffs emitted: what is uploaded.
    pub replaced_bytes: u64,
}

/// How records are written at a stage.
struct Look<'a> {
    stage: SceneStage,
    slots: [Option<&'a LensSet>; 2],
    files: &'a [FileIn],
    /// The ids of the data encoded: record id to file index.
    ids: &'a BuildingIds,
    unit_colours: [u32; 16],
    updating: &'a [bool],
    strips: &'a [u32],
}

/// A plain or a paged sequence.
#[derive(Clone, Copy)]
enum Seq<'a, T: Clone> {
    Slice(&'a [T]),
    Paged(&'a Paged<T>),
}

impl<'a, T: Clone> Seq<'a, T> {
    fn len(self) -> usize {
        match self {
            Seq::Slice(s) => s.len(),
            Seq::Paged(p) => p.len(),
        }
    }

    fn get(self, i: usize) -> Option<&'a T> {
        match self {
            Seq::Slice(s) => s.get(i),
            Seq::Paged(p) => p.get(i),
        }
    }

    fn each(self, range: std::ops::Range<usize>, mut f: impl FnMut(usize, &T)) {
        let start = range.start;
        match self {
            Seq::Slice(s) => s[range]
                .iter()
                .enumerate()
                .for_each(|(i, r)| f(start + i, r)),
            Seq::Paged(p) => p
                .range(range)
                .enumerate()
                .for_each(|(i, r)| f(start + i, r)),
        }
    }
}

/// The lens values of one array in each slot.
#[derive(Clone, Copy)]
enum SlotVals<'a> {
    /// The city's own values.
    Own,
    Values(Seq<'a, (f32, u32)>),
}

impl SlotVals<'_> {
    fn get(self, i: usize, own: (f32, u32)) -> (f32, u32) {
        match self {
            SlotVals::Own => own,
            SlotVals::Values(v) => v.get(i).copied().unwrap_or(own),
        }
    }
}

/// The lens entries of `array` in `set`, or `None` for a plate array or a
/// chunk the set does not have.
fn lens_entries(set: &LensSet, array: ArrayId) -> Option<Seq<'_, (f32, u32)>> {
    if array.chunk == TOP_CHUNK {
        return match array.kind {
            ArrayKind::ModuleBlocks => Some(Seq::Paged(&set.top.module_blocks)),
            ArrayKind::DistrictBlocks => Some(Seq::Paged(&set.top.district_blocks)),
            ArrayKind::RegionBlocks => Some(Seq::Paged(&set.top.region_blocks)),
            _ => None,
        };
    }
    let c = set.chunk(array.chunk)?;
    Some(Seq::Slice(match array.kind {
        ArrayKind::Buildings(s) => &c.buildings[s.index()],
        ArrayKind::ModuleBlocks => &c.module_blocks,
        ArrayKind::DistrictBlocks => &c.district_blocks,
        ArrayKind::RegionBlocks => &c.region_blocks,
        _ => return None,
    }))
}

impl Look<'_> {
    fn unit_colour(&self, file: u32) -> u32 {
        let u = self.files.get(file as usize).map_or(0, |f| f.unit);
        self.unit_colours[unit_colour_index(u)]
    }

    fn vals(&self, array: ArrayId) -> [SlotVals<'_>; 2] {
        self.slots.map(|s| match s {
            None => SlotVals::Own,
            Some(set) => lens_entries(set, array).map_or(SlotVals::Own, SlotVals::Values),
        })
    }

    fn building(&self, out: &mut Vec<u8>, vals: [SlotVals<'_>; 2], i: usize, r: &BuildingRecord) {
        let file = self.ids.file(r.id).unwrap_or(FREE);
        let (a, b) = match self.stage {
            SceneStage::Ground | SceneStage::Plots => {
                let v = (r.height.min(FLAT_HEIGHT), self.unit_colour(file));
                (v, v)
            }
            SceneStage::Buildings => {
                let shape = Shape::from_u8(r.shape).unwrap_or(Shape::Tower);
                let v = (shape_height(shape, 1.0), self.unit_colour(file));
                (v, v)
            }
            SceneStage::Measured => {
                let own = (r.height, r.color);
                (vals[0].get(i, own), vals[1].get(i, own))
            }
        };
        let f = file as usize;
        let mut flags = r.flags;
        if self.updating.get(f).copied().unwrap_or(false) {
            flags |= BuildingFlags::UPDATING.0;
        }
        let strip = self.strips.get(f).copied().unwrap_or(0);
        put_building(out, r, a, b, flags, strip);
    }

    fn block(
        &self,
        out: &mut Vec<u8>,
        kind: ArrayKind,
        vals: [SlotVals<'_>; 2],
        i: usize,
        r: &BlockRecord,
    ) {
        let (a, b) = match (self.stage, kind) {
            (_, ArrayKind::DistrictPlates | ArrayKind::ModulePlates | ArrayKind::RegionPlates) => {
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
                let own = (r.height, r.color);
                (vals[0].get(i, own), vals[1].get(i, own))
            }
        };
        put_block(out, r, a, b);
    }

    fn encode(&self, data: &SceneData, array: ArrayId) -> Vec<u8> {
        let vals = self.vals(array);
        match array.kind {
            ArrayKind::Buildings(s) => {
                let Some(c) = data.chunk_index(array.chunk) else {
                    return Vec::new();
                };
                let recs = &data.chunks[c].buildings[s.index()];
                let mut out = Vec::with_capacity(recs.len() * BUILDING_RECORD_BYTES);
                for (i, r) in recs.iter().enumerate() {
                    self.building(&mut out, vals, i, r);
                }
                out
            }
            _ => {
                let recs = blocks_of(data, array);
                self.encode_blocks(array, vals, recs, 0..recs.len())
            }
        }
    }

    /// Block records `range` of a block or plate array.
    fn encode_blocks(
        &self,
        array: ArrayId,
        vals: [SlotVals<'_>; 2],
        recs: Seq<'_, BlockRecord>,
        range: std::ops::Range<usize>,
    ) -> Vec<u8> {
        let mut out = Vec::with_capacity(range.len() * BLOCK_RECORD_BYTES);
        recs.each(range, |i, r| self.block(&mut out, array.kind, vals, i, r));
        out
    }
}

/// The block records of a block or plate array.
fn blocks_of(data: &SceneData, array: ArrayId) -> Seq<'_, BlockRecord> {
    if array.chunk == TOP_CHUNK {
        return match array.kind {
            ArrayKind::ModuleBlocks => Seq::Paged(&data.top.module_blocks),
            ArrayKind::DistrictBlocks => Seq::Paged(&data.top.district_blocks),
            ArrayKind::RegionBlocks => Seq::Paged(&data.top.region_blocks),
            ArrayKind::DistrictPlates => Seq::Slice(&data.district_plates),
            ArrayKind::ModulePlates => Seq::Slice(&data.module_plates),
            ArrayKind::RegionPlates => Seq::Slice(&data.region_plates),
            ArrayKind::Buildings(_) => Seq::Slice(&[]),
        };
    }
    let Some(c) = data.chunk_index(array.chunk) else {
        return Seq::Slice(&[]);
    };
    let c = &data.chunks[c];
    Seq::Slice(match array.kind {
        ArrayKind::ModuleBlocks => &c.module_blocks,
        ArrayKind::DistrictBlocks => &c.district_blocks,
        ArrayKind::RegionBlocks => &c.region_blocks,
        _ => &[],
    })
}

/// The bytes of every non-empty array of `data` with lens slots `slots`
/// (`None`: the city's own values): what a consumer holds after a build
/// with no pulse and no floor strips. The reference the diff streams are
/// tested against.
#[must_use]
pub fn encode_scene(data: &SceneData, slots: [Option<&LensSet>; 2]) -> BTreeMap<ArrayId, Vec<u8>> {
    let look = Look {
        stage: SceneStage::Measured,
        slots,
        files: &[],
        ids: &data.ids,
        unit_colours: [0; 16],
        updating: &[],
        strips: &[],
    };
    ArrayId::all(data)
        .into_iter()
        .map(|a| (a, look.encode(data, a)))
        .filter(|(_, b)| !b.is_empty())
        .collect()
}

/// The lens-set entries of `array` as bytes, or `None` for a plate array.
fn lens_bytes(set: &LensSet, array: ArrayId) -> Option<Vec<u8>> {
    let entries = lens_entries(set, array)?;
    let mut out = Vec::with_capacity(entries.len() * LENS_ENTRY_BYTES);
    entries.each(0..entries.len(), |_, &(h, c)| {
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&c.to_le_bytes());
    });
    Some(out)
}

/// Positions of `files` (a per-file mask) in each building array of each
/// chunk, as runs `(chunk index, shape, start, end)`. Only chunks in
/// `chunks` (indices) are looked at.
fn runs_of(data: &SceneData, mask: &[bool], chunks: &[usize]) -> Vec<(usize, usize, usize, usize)> {
    let mut runs = Vec::new();
    for &c in chunks {
        for (s, arr) in data.chunks[c].buildings.iter().enumerate() {
            let mut open: Option<usize> = None;
            for (i, r) in arr.iter().enumerate() {
                let hit = data
                    .file_of(r.id)
                    .is_some_and(|f| mask.get(f as usize).copied().unwrap_or(false));
                match (hit, open) {
                    (true, None) => open = Some(i),
                    (false, Some(st)) => {
                        runs.push((c, s, st, i));
                        open = None;
                    }
                    _ => {}
                }
            }
            if let Some(st) = open {
                runs.push((c, s, st, arr.len()));
            }
        }
    }
    runs
}

/// Keys of the anchors that hold `files`, in `city`.
fn keys_of_list(city: &City, grid: &Grid, files: &[u32], out: &mut BTreeSet<u32>) {
    for &f in files {
        if let Some(b) = city.buildings.get(f as usize) {
            out.insert(grid.anchor_key(b.col, b.row));
        }
    }
}

/// Keys of the anchors that hold the files set in `mask`, in `city`.
fn keys_of_mask(city: &City, grid: &Grid, mask: &[bool], out: &mut BTreeSet<u32>) {
    for (f, &m) in mask.iter().enumerate() {
        if m && let Some(b) = city.buildings.get(f) {
            out.insert(grid.anchor_key(b.col, b.row));
        }
    }
}

/// Whether the containers of two cities have the same structure: the same
/// counts, parents and nodes. Their rectangles may differ.
fn same_structure(a: &City, b: &City) -> bool {
    let same = |x: &[Container], y: &[Container]| {
        x.len() == y.len() && x.iter().zip(y).all(|(p, q)| p.parent == q.parent)
    };
    same(&a.regions, &b.regions)
        && same(&a.districts, &b.districts)
        && same(&a.modules, &b.modules)
        && a.region_nodes == b.region_nodes
        && a.district_nodes == b.district_nodes
        && a.module_nodes == b.module_nodes
}

/// Whether the containers' rectangles differ (with the same structure).
fn rects_differ(a: &City, b: &City) -> bool {
    let differ = |x: &[Container], y: &[Container]| x.iter().zip(y).any(|(p, q)| p.rect != q.rect);
    differ(&a.regions, &b.regions)
        || differ(&a.districts, &b.districts)
        || differ(&a.modules, &b.modules)
}

/// No ids: the encoder's table before any build.
static NO_IDS: BuildingIds = BuildingIds::EMPTY;

/// Per new file, its index in `old`, or [`FREE`] for a file `old` does
/// not have; `None` when every file kept its index. With it, whether the
/// two cities' [`City::building_nodes`] are equal. Files are matched by
/// [`City::building_nodes`], walking both lists in their (module, node)
/// order; a city without node ids is matched by index. Only equal node ids
/// are ever matched, so a file the walk passes over (a module that moved
/// in the order) is counted as removed and added: more to rebuild, never a
/// wrong match.
fn align(old: &City, new: &City) -> (Option<Vec<u32>>, bool) {
    let (a, b) = (&old.building_nodes, &new.building_nodes);
    let (n_old, n_new) = (old.buildings.len(), new.buildings.len());
    let same = a == b;
    if a.len() != n_old || b.len() != n_new {
        // No node ids: by index.
        let map = (n_old != n_new).then(|| {
            (0..n_new as u32)
                .map(|j| if (j as usize) < n_old { j } else { FREE })
                .collect()
        });
        return (map, same);
    }
    if same {
        return (None, true);
    }
    let mut out = vec![FREE; n_new];
    let (mut i, mut j) = (0usize, 0usize);
    while i < n_old && j < n_new {
        if a[i] == b[j] {
            out[j] = i as u32;
            i += 1;
            j += 1;
        } else if (old.buildings[i].module, a[i]) < (new.buildings[j].module, b[j]) {
            i += 1;
        } else {
            j += 1;
        }
    }
    (Some(out), false)
}

/// How the files of an update follow from the files before it.
struct Follow {
    /// The ids of the new files.
    ids: Arc<BuildingIds>,
    /// [`align`]: per new file, its old index.
    map: Option<Vec<u32>>,
    /// The node ids of the files did not change.
    same_nodes: bool,
    /// Ids (ascending) of the files added, removed or changed in anything
    /// a chunk is built from: place, size, module, height, shape, flags or
    /// unit.
    changed: Vec<u32>,
}

/// The ids of `new`'s files, following `ids` (of `old`'s), and the files
/// that changed.
fn follow(old: &SceneSource, ids: &Arc<BuildingIds>, new: &SceneSource) -> Follow {
    if Arc::ptr_eq(&old.city, &new.city) && Arc::ptr_eq(&old.files, &new.files) {
        return Follow {
            ids: Arc::clone(ids),
            map: None,
            same_nodes: true,
            changed: Vec::new(),
        };
    }
    let (map, same_nodes) = align(&old.city, &new.city);
    let new_ids = match &map {
        None => Arc::clone(ids),
        Some(m) => Arc::new(ids.follow(m)),
    };
    let (oc, nc) = (&old.city, &new.city);
    let n_old = oc.buildings.len().min(old.files.len());
    let n_new = nc.buildings.len().min(new.files.len());
    let mut changed = Vec::new();
    match &map {
        None => {
            // Every file at its old index: compare in place, skipping what
            // is shared.
            let mut mask = vec![false; n_old.max(n_new)];
            if !Arc::ptr_eq(oc, nc) {
                for (m, (a, b)) in mask.iter_mut().zip(oc.buildings.iter().zip(&nc.buildings)) {
                    *m = a != b;
                }
            }
            if !Arc::ptr_eq(&old.files, &new.files) {
                for (m, (a, b)) in mask.iter_mut().zip(old.files.iter().zip(new.files.iter())) {
                    *m |= a != b;
                }
            }
            for m in &mut mask[n_old.min(n_new)..] {
                *m = true;
            }
            changed.extend(
                mask.iter()
                    .enumerate()
                    .filter(|(_, m)| **m)
                    .map(|(f, _)| new_ids.id(f as u32)),
            );
        }
        Some(m) => {
            let mut kept = vec![false; n_old];
            for (j, &i) in m.iter().enumerate().take(n_new) {
                let i = i as usize;
                if i >= n_old {
                    changed.push(new_ids.id(j as u32));
                    continue;
                }
                kept[i] = true;
                if oc.buildings[i] != nc.buildings[j] || old.files[i] != new.files[j] {
                    changed.push(new_ids.id(j as u32));
                }
            }
            for (i, k) in kept.iter().enumerate() {
                if !k {
                    changed.push(ids.id(i as u32));
                }
            }
        }
    }
    changed.sort_unstable();
    changed.dedup();
    Follow {
        ids: new_ids,
        map,
        same_nodes,
        changed,
    }
}

/// Anchors (on `grid`) that held or hold a file with an id in `changed`:
/// the old file of the id in `old` (with `old_ids`) and the new one in
/// `new` (with `ids`).
fn anchors_of(
    changed: &[u32],
    old: &City,
    old_ids: &BuildingIds,
    new: &City,
    ids: &BuildingIds,
    grid: &Grid,
) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    for &id in changed {
        for (city, ids) in [(old, old_ids), (new, ids)] {
            if let Some(b) = ids.file(id).and_then(|f| city.buildings.get(f as usize)) {
                out.insert(grid.anchor_key(b.col, b.row));
            }
        }
    }
    out
}

/// Whether the 99th percentiles `p` (height, colour) of a lens still hold
/// after the values of the files in `changed` changed from `old` to `new`
/// (the same files, at the same indices, counting for metrics): every
/// changed value stayed strictly on its side of the percentile, so the
/// sorted values keep the same entry at its rank.
fn percentiles_hold(
    old: &LensInput,
    new: &LensInput,
    changed: &[u32],
    files: &[FileIn],
    p: (f32, f32),
) -> bool {
    let clean = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    let side = |a: f32, b: f32, p: f32| {
        let (a, b) = (clean(a), clean(b));
        (a < p && b < p) || (a > p && b > p)
    };
    let get = |v: &[f32], i: usize| v.get(i).copied().unwrap_or(0.0);
    for &i in changed {
        let i = i as usize;
        if files.get(i).is_none_or(|f| f.shape == Shape::Ghost) {
            continue;
        }
        if !side(get(&old.height, i), get(&new.height, i), p.0) {
            return false;
        }
        if let (LensColour::Sequential(a), LensColour::Sequential(b))
        | (LensColour::TwoHue(a), LensColour::TwoHue(b)) = (&old.colour, &new.colour)
            && !side(get(a, i), get(b, i), p.1)
        {
            return false;
        }
    }
    true
}

/// Whether `p` (height, colour) are still the 99th percentiles of `lens`
/// over `input`'s files, counted: for a change that added or removed files
/// or turned one into a ghost.
fn percentiles_are(input: &SceneInput<'_>, lens: &LensInput, p: (f32, f32)) -> bool {
    crate::lens::p99_is(input, &lens.height, p.0)
        && match &lens.colour {
            LensColour::Sequential(c) | LensColour::TwoHue(c) => crate::lens::p99_is(input, c, p.1),
            LensColour::Category(_) | LensColour::Classes(..) | LensColour::Height => true,
        }
}

/// New files (ascending indices) whose lens values differ between two lens
/// inputs of the same lens, or that are new; `None` when they cannot be
/// compared (another lens, another colour source). `map` gives the old
/// index of each new file ([`FREE`] for an added one), `None` when every
/// file kept its index.
fn lens_changes(
    old: &LensInput,
    new: &LensInput,
    n: usize,
    map: Option<&[u32]>,
) -> Option<Vec<u32>> {
    if old.id != new.id {
        return None;
    }
    /// Pushes the new indices whose value differs from the old file's,
    /// that have no old file, or that are past the new values.
    fn mark<T>(
        a: &[T],
        b: &[T],
        n: usize,
        map: Option<&[u32]>,
        same: impl Fn(&T, &T) -> bool,
        out: &mut Vec<u32>,
    ) {
        match map {
            None => {
                for (j, (x, y)) in a.iter().zip(b).enumerate().take(n) {
                    if !same(x, y) {
                        out.push(j as u32);
                    }
                }
                out.extend(a.len().min(b.len()).min(n) as u32..n as u32);
            }
            Some(m) => {
                for (j, (y, &i)) in b.iter().zip(m).enumerate().take(n) {
                    if i == FREE || a.get(i as usize).is_none_or(|x| !same(x, y)) {
                        out.push(j as u32);
                    }
                }
                out.extend(b.len().min(m.len()).min(n) as u32..n as u32);
            }
        }
    }
    let shifted = map.is_some();
    let bits = |x: &f32, y: &f32| x.to_bits() == y.to_bits();
    let mut out = Vec::new();
    if shifted || !Arc::ptr_eq(&old.height, &new.height) {
        mark(&old.height, &new.height, n, map, bits, &mut out);
    }
    match (&old.colour, &new.colour) {
        (LensColour::Height, LensColour::Height) => {}
        (LensColour::Sequential(a), LensColour::Sequential(b))
        | (LensColour::TwoHue(a), LensColour::TwoHue(b)) => {
            if shifted || !Arc::ptr_eq(a, b) {
                mark(a, b, n, map, bits, &mut out);
            }
        }
        (LensColour::Classes(a, ca), LensColour::Classes(b, cb)) if std::ptr::eq(*ca, *cb) => {
            if shifted || !Arc::ptr_eq(a, b) {
                mark(a, b, n, map, |x, y| x == y, &mut out);
            }
        }
        (LensColour::Category(a), LensColour::Category(b)) => {
            if shifted || !Arc::ptr_eq(a, b) {
                mark(a, b, n, map, |x, y| x == y, &mut out);
            }
        }
        _ => return None,
    }
    out.sort_unstable();
    out.dedup();
    Some(out)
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
            pulsing: Vec::new(),
            pulse_end: None,
            strips: Vec::new(),
            sums: BTreeMap::new(),
            top_held: BTreeMap::new(),
            top_basis: None,
            top_stale: BTreeSet::new(),
            last_error: None,
            last_update: UpdateStats::default(),
            highlight: None,
            lit: None,
            tiers: None,
        }
    }

    /// The highlight set in force (#348).
    #[must_use]
    pub fn highlight(&self) -> Option<&HighlightSet> {
        self.highlight.as_ref()
    }

    /// The source of the last build or update.
    #[must_use]
    pub fn source(&self) -> Option<&SceneSource> {
        self.source.as_ref()
    }

    /// The highlight's mask over the current source, one per file.
    #[must_use]
    pub fn lit(&self) -> Option<&Arc<[bool]>> {
        self.lit.as_ref()
    }

    /// The highlight's mask over `source`.
    fn mask_of(&self, source: &SceneSource) -> Option<Arc<[bool]>> {
        self.highlight.as_ref().map(|h| h.mask(&source.city).into())
    }

    /// The highlight's tiers over `source` (#449), for a tiered set.
    fn tiers_of(&self, source: &SceneSource) -> Option<Arc<[u8]>> {
        self.highlight
            .as_ref()
            .and_then(|h| h.tiers(&source.city))
            .map(Into::into)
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

    /// What the last [`SceneMsg::Update`] did.
    #[must_use]
    pub fn last_update(&self) -> UpdateStats {
        self.last_update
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
            SceneMsg::Highlight(set) => self.set_highlight(set, now_ms, emit),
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
        for d in &diffs {
            self.mirror(d);
        }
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

    /// Keeps `top_held` equal to what the consumer holds after `d`.
    fn mirror(&mut self, d: &SceneDiff) {
        match d {
            SceneDiff::Replace { array, bytes, .. } if array.chunk == TOP_CHUNK => {
                self.top_stale.remove(&array.kind);
                if bytes.is_empty() {
                    self.top_held.remove(&array.kind);
                } else {
                    self.top_held.insert(array.kind, bytes.to_vec());
                }
            }
            SceneDiff::Write {
                array,
                offset,
                bytes,
            } if array.chunk == TOP_CHUNK => {
                if let Some(h) = self.top_held.get_mut(&array.kind) {
                    let at = *offset as usize * array.record_bytes();
                    h[at..at + bytes.len()].copy_from_slice(bytes);
                }
            }
            SceneDiff::LensSet { slot, array, bytes } if array.chunk == TOP_CHUNK => {
                if let Some(h) = self.top_held.get_mut(&array.kind) {
                    let (hi, ci) = array.slot_offsets(*slot);
                    for (rec, e) in h
                        .chunks_exact_mut(array.record_bytes())
                        .zip(bytes.as_chunks::<LENS_ENTRY_BYTES>().0)
                    {
                        rec[hi..hi + 4].copy_from_slice(&e[0..4]);
                        rec[ci..ci + 4].copy_from_slice(&e[4..8]);
                    }
                }
            }
            _ => {}
        }
    }

    /// Diffs that make the consumer's copy of a top array equal `bytes`:
    /// nothing, `Write`s of the records that differ (runs closer than a few
    /// records joined), or a `Replace` when the length differs.
    fn top_diffs(&self, array: ArrayId, bytes: Vec<u8>, out: &mut Vec<SceneDiff>) {
        let rb = array.record_bytes();
        let held = self.top_held.get(&array.kind);
        match held {
            None if bytes.is_empty() && !self.top_stale.contains(&array.kind) => {}
            Some(h) if h.len() == bytes.len() => {
                const JOIN: usize = 8;
                let mut runs: Vec<(usize, usize)> = Vec::new();
                for (i, (a, b)) in h.chunks_exact(rb).zip(bytes.chunks_exact(rb)).enumerate() {
                    if a != b {
                        match runs.last_mut() {
                            Some((_, end)) if i <= *end + JOIN => *end = i + 1,
                            _ => runs.push((i, i + 1)),
                        }
                    }
                }
                for (start, end) in runs {
                    out.push(SceneDiff::Write {
                        array,
                        offset: start as u32,
                        bytes: bytes[start * rb..end * rb].to_vec().into(),
                    });
                }
            }
            _ => out.push(SceneDiff::Replace {
                array,
                len: (bytes.len() / rb) as u32,
                bytes: bytes.into(),
            }),
        }
    }

    /// Encodes the arrays in `only` (every array of the data when `None`)
    /// at the current state and returns `Replace` for each chunk array whose
    /// length or checksum differs from what the consumer holds, and the
    /// writes that bring each top array up to date. Chunk arrays the
    /// consumer holds that the data no longer has are freed (`Replace` of
    /// nothing).
    fn replace_changed(&mut self, only: Option<&BTreeSet<ArrayId>>) -> Vec<SceneDiff> {
        let Some(data) = self.data.clone() else {
            return Vec::new();
        };
        let all = ArrayId::all(&data);
        let wanted: Vec<ArrayId> = match only {
            None => all.clone(),
            Some(set) => all.iter().copied().filter(|a| set.contains(a)).collect(),
        };
        // Top blocks whose pages are all that changed since the consumer's
        // copy was encoded: only those pages are encoded and compared.
        let mut diffs = Vec::new();
        let mut wanted = wanted;
        let partial: Vec<(ArrayId, Vec<std::ops::Range<usize>>)> = wanted
            .iter()
            .filter_map(|&a| Some((a, self.top_ranges(&data, a)?)))
            .collect();
        for (array, ranges) in &partial {
            let look = self.look();
            let vals = look.vals(*array);
            let recs = blocks_of(&data, *array);
            let rb = array.record_bytes();
            let held = &self.top_held[&array.kind];
            for r in ranges {
                let bytes = look.encode_blocks(*array, vals, recs, r.clone());
                let old = &held[r.start * rb..r.end * rb];
                let mut run: Option<(usize, usize)> = None;
                let flush = |run: (usize, usize), diffs: &mut Vec<SceneDiff>| {
                    diffs.push(SceneDiff::Write {
                        array: *array,
                        offset: (r.start + run.0) as u32,
                        bytes: bytes[run.0 * rb..run.1 * rb].to_vec().into(),
                    });
                };
                for (i, (a, b)) in old.chunks_exact(rb).zip(bytes.chunks_exact(rb)).enumerate() {
                    if a != b {
                        run = match run {
                            Some((st, end)) if i <= end + 8 => Some((st, i + 1)),
                            Some(done) => {
                                flush(done, &mut diffs);
                                Some((i, i + 1))
                            }
                            None => Some((i, i + 1)),
                        };
                    }
                }
                if let Some(done) = run {
                    flush(done, &mut diffs);
                }
            }
        }
        wanted.retain(|a| !partial.iter().any(|(p, _)| p == a));
        let encoded: Vec<Vec<u8>> = {
            let look = self.look();
            wanted.iter().map(|&a| look.encode(&data, a)).collect()
        };
        for (array, bytes) in wanted.into_iter().zip(encoded) {
            if array.chunk == TOP_CHUNK {
                self.top_diffs(array, bytes, &mut diffs);
                continue;
            }
            let sum = (bytes.len(), checksum(&bytes));
            let held = self.sums.get(&array).copied();
            if bytes.is_empty() && held.is_none() {
                continue;
            }
            if held != Some(Some(sum)) {
                if bytes.is_empty() {
                    self.sums.remove(&array);
                } else {
                    self.sums.insert(array, Some(sum));
                }
                diffs.push(SceneDiff::Replace {
                    array,
                    len: (bytes.len() / array.record_bytes()) as u32,
                    bytes: bytes.into(),
                });
            }
        }
        self.top_basis = Some(TopBasis {
            data: Arc::clone(&data),
            slots: self.slots.clone(),
            stage: self.stage,
        });
        // Chunks that are gone.
        let gone: Vec<ArrayId> = self
            .sums
            .keys()
            .copied()
            .filter(|a| all.binary_search(a).is_err())
            .collect();
        for array in gone {
            self.sums.remove(&array);
            diffs.push(SceneDiff::Replace {
                array,
                len: 0,
                bytes: Vec::new().into(),
            });
        }
        diffs
    }

    /// The record ranges of top block array `array` that may differ from
    /// the consumer's copy, or `None` when it must be compared whole: the
    /// pages of its blocks and of either slot's values not shared with what
    /// the copy was encoded from.
    fn top_ranges(&self, data: &SceneData, array: ArrayId) -> Option<Vec<std::ops::Range<usize>>> {
        if array.chunk != TOP_CHUNK {
            return None;
        }
        let k = top_kind(array.kind)?;
        let basis = self.top_basis.as_ref()?;
        if basis.stage != self.stage {
            return None;
        }
        let held = self.top_held.get(&array.kind)?;
        let n = data.top.records(k).len();
        if held.len() != n * array.record_bytes() {
            return None;
        }
        let mut ranges = data
            .top
            .records(k)
            .pages_unlike(basis.data.top.records(k))?;
        for (now, then) in self.slots.iter().zip(&basis.slots) {
            match (now, then) {
                (None, None) => {}
                (Some(a), Some(b)) => {
                    ranges.extend(a.top.values(k).pages_unlike(b.top.values(k))?);
                }
                _ => return None,
            }
        }
        Some(join(ranges))
    }

    /// Forgets the checksums of `arrays` after writes or lens sets, so
    /// the next update replaces them whole. Cheaper than re-encoding the
    /// arrays to checksum them again. Top arrays are mirrored instead.
    fn forget(&mut self, arrays: &[ArrayId]) {
        for a in arrays {
            if let Some(s) = self.sums.get_mut(a) {
                *s = None;
            }
        }
    }

    fn look(&self) -> Look<'_> {
        Look {
            stage: self.stage.unwrap_or(SceneStage::Ground),
            slots: [self.slots[0].as_deref(), self.slots[1].as_deref()],
            files: self.source.as_ref().map_or(&[], |s| &s.files),
            ids: self.data.as_ref().map_or(&NO_IDS, |d| &d.ids),
            unit_colours: unit_colour_table(),
            updating: &self.updating,
            strips: &self.strips,
        }
    }

    /// The lens set of `lens` over the current data, or `None` (and the
    /// error kept) when its values do not fit. With `reuse`, chunks not in
    /// `dirty` are taken from it when its scale still holds.
    fn lens_set(&mut self, lens: &LensInput, reuse: Reuse<'_>) -> Option<Arc<LensSet>> {
        let (Some(source), Some(data)) = (self.source.clone(), self.data.clone()) else {
            return None;
        };
        let input = source.input();
        if self.plan.is_none() {
            self.plan = Some(LensPlan::new(&input, &data));
        }
        let plan = self.plan.as_ref().expect("plan");
        match rebuild_lens_set_tiered(
            reuse,
            &input,
            plan,
            &data,
            &lens.values(),
            self.lit.as_deref(),
            self.tiers.as_deref(),
            self.config.ramps,
        ) {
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
        let ground = SceneData::ground(&input, self.config.leaf_cells);
        self.lit = self.mask_of(&source);
        self.tiers = self.tiers_of(&source);
        self.source = Some(source.clone());
        self.data = Some(Arc::new(ground));
        self.plan = None;
        self.slots = [None, None];
        self.shown = Slot::A;
        self.blend_end = 0;
        self.pending = None;
        self.updating.clear();
        self.pulsing.clear();
        self.pulse_end = None;
        self.strips.clear();
        // A new build replaces every array, as if the consumer were empty;
        // chunks it no longer has are freed.
        let held: Vec<ArrayId> = self.sums.keys().copied().collect();
        self.forget(&held);
        // Top arrays held become unknown: each is replaced, or freed when
        // the new scene has none of that kind.
        let stale: Vec<ArrayKind> = self.top_held.keys().copied().collect();
        self.top_stale.extend(stale);
        self.top_held.clear();
        self.top_basis = None;
        self.lens = lens;
        self.stage = Some(SceneStage::Ground);
        let mut diffs = self.replace_changed(None);
        diffs.push(self.snapshot());
        diffs.push(SceneDiff::Stage(SceneStage::Ground));
        diffs.push(SceneDiff::Show { slot: Slot::A });
        let b = self.batch(diffs);
        emit(b);
        if upto == SceneStage::Ground {
            return;
        }

        self.data = Some(Arc::new(SceneData::build(&input, self.config.leaf_cells)));
        for stage in [SceneStage::Plots, SceneStage::Buildings] {
            self.stage = Some(stage);
            let mut diffs = self.replace_changed(None);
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
        let set = lens
            .as_ref()
            .and_then(|l| self.lens_set(l, Reuse::default()));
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
        let mut diffs = self.replace_changed(None);
        diffs.push(SceneDiff::Stage(SceneStage::Measured));
        let b = self.batch(diffs);
        emit(b);
    }

    /// Keeps `set` and blends the shown lens to it (#348). Before the
    /// measured stage, or with no lens, it is only kept for the next one.
    fn set_highlight(
        &mut self,
        set: Option<HighlightSet>,
        now_ms: u64,
        emit: &mut dyn FnMut(DiffBatch),
    ) {
        if set == self.highlight {
            return;
        }
        self.highlight = set;
        self.lit = self.source.as_ref().and_then(|s| self.mask_of(s));
        self.tiers = self.source.as_ref().and_then(|s| self.tiers_of(s));
        if self.stage != Some(SceneStage::Measured) {
            return;
        }
        // A switch waiting for a blend takes the new set when it runs.
        if self.pending.is_some() {
            return;
        }
        if let Some(lens) = self.lens.clone() {
            self.switch(lens, now_ms, emit);
        }
    }

    fn switch(&mut self, lens: LensInput, now_ms: u64, emit: &mut dyn FnMut(DiffBatch)) {
        if now_ms < self.blend_end {
            // The shown slot is mid-blend: write the hidden one after.
            self.pending = Some(lens);
            return;
        }
        let Some(set) = self.lens_set(&lens, Reuse::default()) else {
            return;
        };
        let Some(data) = self.data.clone() else {
            return;
        };
        let hidden = self.shown.other();
        let mut diffs = Vec::new();
        let mut arrays = Vec::new();
        for array in ArrayId::all(&data) {
            if let Some(bytes) = lens_bytes(&set, array) {
                if bytes.is_empty() {
                    continue;
                }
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

    #[allow(clippy::too_many_lines)]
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
        let (Some(old_source), Some(old_data)) = (self.source.clone(), self.data.clone()) else {
            return;
        };
        let n = source.files.len();
        let mut updating = vec![false; n];
        for &f in changed {
            if let Some(u) = updating.get_mut(f as usize) {
                *u = true;
            }
        }
        let mut moved_files: Vec<u32> = Vec::new();
        if let Some(report) = report
            && !report.moved.is_empty()
        {
            let mut ids: Vec<_> = report.moved.iter().map(|m| m.node).collect();
            ids.sort_unstable();
            for (f, id) in source.city.building_nodes.iter().enumerate() {
                if ids.binary_search(id).is_ok() {
                    updating[f] = true;
                    moved_files.push(f as u32);
                }
            }
        }

        // Which anchors changed, and the data with only those rebuilt.
        let input = source.input();
        let old_grid = old_data.grid();
        let structure = same_structure(&old_source.city, &source.city);
        // The files keep their building ids across the change; the ones
        // added, removed or changed dirty their anchors. Anchors are keyed
        // on the old grid; if the city outgrew it, the rebuild refuses and
        // everything is built again.
        let follow = follow(&old_source, &old_data.ids, &source);
        let mut dirty: Vec<u32> = if structure {
            anchors_of(
                &follow.changed,
                &old_source.city,
                &old_data.ids,
                &source.city,
                &follow.ids,
                &old_grid,
            )
            .into_iter()
            .collect()
        } else {
            Vec::new()
        };
        let containers = rects_differ(&old_source.city, &source.city);
        let rebuilt = if structure {
            old_data.rebuild_known(
                &input,
                &follow.ids,
                &dirty,
                containers,
                Some(&follow.changed),
                follow.same_nodes,
            )
        } else {
            None
        };
        let full = rebuilt.is_none();
        let data = rebuilt.unwrap_or_else(|| {
            SceneData::build_with_ids(&input, Arc::clone(&follow.ids), self.config.leaf_cells)
        });
        let grid = data.grid();
        if full {
            dirty = data.chunks.iter().map(|c| c.key).collect();
        }
        self.plan = Some(match &self.plan {
            Some(p) if !full => p.rebuild(&input, &data, Some(&dirty)),
            _ => LensPlan::new(&input, &data),
        });
        self.data = Some(Arc::new(data));

        // Chunks to encode again besides the rebuilt ones: those whose old
        // pulse or floor strips end now, and those whose new files pulse.
        let mut encode: BTreeSet<u32> = dirty.iter().copied().collect();
        keys_of_list(&old_source.city, &old_grid, &self.pulsing, &mut encode);
        if !self.strips.is_empty() {
            let strips: Vec<bool> = self.strips.iter().map(|&s| s != 0).collect();
            keys_of_mask(&old_source.city, &old_grid, &strips, &mut encode);
        }
        let pulsing: Vec<u32> = changed
            .iter()
            .copied()
            .chain(moved_files.iter().copied())
            .filter(|&f| (f as usize) < n)
            .collect();
        keys_of_list(&source.city, &grid, &pulsing, &mut encode);
        // The highlight's mask over the new files, and the new files whose
        // membership changed (or that are new): their chunks' lens values
        // are built again.
        // A file keeps its tier while its node id stays (a new set is a
        // fresh switch), so membership alone says which chunks change.
        let old_lit = self.lit.take();
        self.lit = self.mask_of(&source);
        self.tiers = self.tiers_of(&source);
        let lit_changed: Vec<u32> = match (&old_lit, &self.lit) {
            (Some(a), Some(b)) => b
                .iter()
                .enumerate()
                .filter(|&(j, &now)| {
                    let i = follow.map.as_ref().map_or(j as u32, |m| m[j]);
                    i == FREE || a.get(i as usize).is_none_or(|&was| was != now)
                })
                .map(|(j, _)| j as u32)
                .collect(),
            _ => Vec::new(),
        };
        self.source = Some(source);
        self.strips.clear();

        // A switch waiting for a blend is overtaken: its lens is the one
        // now shown, and both slots get it. Only new values (or a stage
        // already measured) measure: a lens kept for later does not.
        let shown_set = self.slots[self.shown as usize].clone();
        let shown_lens = if self.pending.is_none() {
            self.lens.clone()
        } else {
            None
        };
        let previous = self.pending.take().or_else(|| self.lens.take());
        let mut stage = stage;
        let mut set = None;
        let mut kept = None;
        // The lens set is rebuilt for the rebuilt chunks and for the chunks
        // of files whose lens values changed; the rest is shared with the
        // set shown, when it was built from the same lens. Its percentiles
        // are kept when no changed value crossed them.
        // The quick percentile test needs every file at its old index with
        // the same kind; otherwise the percentiles are counted again.
        let ghosts_same = follow.map.is_none()
            && old_source.files.len() == n
            && follow.changed.iter().all(|&id| {
                let new = self.source.as_ref().expect("source");
                follow.ids.file(id).is_none_or(|f| {
                    let ghost = |s: &SceneSource| s.files[f as usize].shape == Shape::Ghost;
                    ghost(&old_source) == ghost(new)
                })
            });
        let reuse_for = |l: &LensInput, src: &SceneSource| -> Option<(Vec<u32>, Percentiles)> {
            let old = shown_lens.as_ref()?;
            let mask = lens_changes(old, l, n, follow.map.as_deref())?;
            let mut keys: BTreeSet<u32> = dirty.iter().copied().collect();
            keys_of_list(&src.city, &grid, &mask, &mut keys);
            keys_of_list(&src.city, &grid, &lit_changed, &mut keys);
            let held = shown_set.as_ref().map(|s| s.percentiles()).filter(|&p| {
                (ghosts_same && percentiles_hold(old, l, &mask, &src.files, p))
                    || l.height.len() == n
                        && percentiles_are(
                            // Checked when the update began.
                            &SceneInput {
                                city: &src.city,
                                files: &src.files,
                                unit_count: src.unit_count,
                            },
                            l,
                            p,
                        )
            });
            Some((keys.into_iter().collect(), held))
        };
        let source = self.source.clone().expect("source");
        let measure = |w: &mut SceneWorker, l: &LensInput| -> Option<Arc<LensSet>> {
            match if full { None } else { reuse_for(l, &source) } {
                Some((keys, percentiles)) => w.lens_set(
                    l,
                    Reuse {
                        prev: shown_set.as_deref(),
                        dirty: &keys,
                        percentiles,
                    },
                ),
                None => w.lens_set(l, Reuse::default()),
            }
        };
        if let Some(l) = lens {
            set = measure(self, &l);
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
                set = measure(self, &l);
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
        let stage_changed = self.stage != Some(stage);
        // Chunks whose lens values are new in either slot.
        let data = self.data.clone().expect("data");
        for c in &data.chunks {
            let fresh = |slot: &Option<Arc<LensSet>>, new: &Option<Arc<LensSet>>| match (slot, new)
            {
                (None, None) => false,
                (Some(a), Some(b)) => match (a.chunk(c.key), b.chunk(c.key)) {
                    (Some(x), Some(y)) => !std::ptr::eq(x, y),
                    _ => true,
                },
                _ => true,
            };
            if fresh(&self.slots[0], &set) || fresh(&self.slots[1], &set) {
                encode.insert(c.key);
            }
        }
        self.lens = kept;
        self.slots = [set.clone(), set];
        self.stage = Some(stage);
        self.blend_end = 0;
        self.pulse_end = updating.contains(&true).then_some(now_ms + PULSE_MS);
        if self.pulse_end.is_some() {
            self.updating = updating;
            self.pulsing = pulsing;
        } else {
            self.updating = Vec::new();
            self.pulsing = Vec::new();
        }
        let only: Option<BTreeSet<ArrayId>> = if full || stage_changed {
            None
        } else {
            let mut arrays: BTreeSet<ArrayId> = ArrayKind::TOP
                .iter()
                .filter(|k| containers || !k.is_plate())
                .map(|&k| ArrayId::top(k))
                .collect();
            for &key in &encode {
                arrays.extend(ArrayKind::CHUNK.iter().map(|&k| ArrayId::new(key, k)));
            }
            Some(arrays)
        };
        let mut diffs = self.replace_changed(only.as_ref());
        let replaced_bytes = diffs
            .iter()
            .map(|d| match d {
                SceneDiff::Replace { bytes, .. } | SceneDiff::Write { bytes, .. } => {
                    bytes.len() as u64
                }
                _ => 0,
            })
            .sum();
        self.last_update = UpdateStats {
            chunks: data.chunks.len() as u32,
            rebuilt: dirty
                .iter()
                .filter(|&&k| data.chunk_index(k).is_some())
                .count() as u32,
            encoded: if only.is_none() {
                data.chunks.len() as u32
            } else {
                encode.len() as u32
            },
            full,
            replaced_bytes,
        };
        diffs.push(self.snapshot());
        diffs.push(SceneDiff::Stage(stage));
        diffs.push(SceneDiff::Show { slot: self.shown });
        let b = self.batch(diffs);
        emit(b);
    }

    /// `Write` diffs re-encoding the records of the files in `mask`, and
    /// the arrays they touch.
    fn rewrite(&self, mask: &[bool]) -> (Vec<SceneDiff>, Vec<ArrayId>) {
        let (Some(data), Some(source)) = (self.data.as_ref(), self.source.as_ref()) else {
            return (Vec::new(), Vec::new());
        };
        let grid = data.grid();
        let mut keys = BTreeSet::new();
        keys_of_mask(&source.city, &grid, mask, &mut keys);
        let chunks: Vec<usize> = keys.iter().filter_map(|&k| data.chunk_index(k)).collect();
        let look = self.look();
        let mut diffs = Vec::new();
        let mut arrays: Vec<ArrayId> = Vec::new();
        for (c, s, start, end) in runs_of(data, mask, &chunks) {
            let array = ArrayId::new(data.chunks[c].key, ArrayKind::Buildings(Shape::ALL[s]));
            let vals = look.vals(array);
            let mut bytes = Vec::with_capacity((end - start) * BUILDING_RECORD_BYTES);
            for (i, r) in data.chunks[c].buildings[s][start..end].iter().enumerate() {
                look.building(&mut bytes, vals, start + i, r);
            }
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
            self.pulsing.clear();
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
