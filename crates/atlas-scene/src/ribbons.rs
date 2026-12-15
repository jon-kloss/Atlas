//! Ribbons: file-to-file edges bundled into at most 150 highways for a view
//! (SDD 6.3, 19).
//!
//! - [`RibbonTable`] holds the edge counts per pair of modules, by kind and
//!   confidence, built once from file-grain edges ([`RibbonTable::build`])
//!   and patched per source file ([`RibbonTable::apply`]). Edges inside one
//!   module are never drawn as highways, so they are counted and not kept.
//! - [`RibbonTable::view`] turns the table into a [`RibbonSet`] for one
//!   [`Grain`]: every edge between two containers at that grain merges into
//!   one highway whose width is its count on a log scale ([`width_for`]).
//!   Past the cap ([`MAX_RIBBONS`] by default) the weakest highways merge
//!   upward into their parents' highway (`cap.rs`).
//! - Each [`Ribbon`] is routed along the containment tree (`route.rs`): up
//!   from one end through the shared exit of each container to the common
//!   container, then down to the other end. An exit is the midpoint of the
//!   plate edge that faces the parent's centre, so every highway that leaves
//!   a container toward its parent leaves through the same point, and that
//!   point is on the street ring, outside every plot.
//!
//! Possible edges are left out unless [`ViewParams::include_possible`] is
//! set (SDD 6.2), and edges that touch a hub are left out when
//! [`ViewParams::leave_out_hubs`] is set (SDD 6.3).
//!
//! Everything here is integer arithmetic or exact float arithmetic on whole
//! and half cells, and every order is fixed, so the same table and
//! parameters give the same bytes ([`RibbonSet::to_bytes`]) on every
//! platform. No dependency beyond `atlas-core` and `atlas-layout`: this
//! compiles to WebAssembly. [`graph`] (desktop only) fills and patches a
//! table from the in-memory graph.

mod cap;
pub mod focus;
#[cfg(not(target_arch = "wasm32"))]
pub mod graph;
mod route;

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use atlas_core::{Confidence, EdgeKind};
use atlas_layout::{City, NONE};

use crate::ZoomLevel;

pub use route::{crosses_sibling_plate, exit};

/// Why the cap could not merge a pair upward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Drop {
    /// Lifted, its ends met: both in one parent.
    Met,
    /// An end had no parent left (the top of the tree).
    Top,
}

/// The most ribbons a frame holds (SDD 19).
pub const MAX_RIBBONS: usize = 150;

/// The most control points of one ribbon: up to three exits on each side
/// (module, district, region).
pub const MAX_CONTROLS: usize = 6;

/// Number of edge kinds ([`EdgeKind`] values 0 to 12).
pub const KIND_COUNT: usize = 13;

/// A level of the containment tree that a ribbon can end at. Highways end
/// at containers; a focus (#536) also ends ribbons at single buildings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum ContainerLevel {
    Region = 0,
    District = 1,
    Module = 2,
    /// One building (an index into [`City::buildings`]); its parent is its
    /// module.
    Building = 3,
}

/// One container of the city: a level and an index into that level's array
/// of [`City`]. Ordered by level, then index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContainerRef(u32);

impl ContainerRef {
    const INDEX_BITS: u32 = 30;
    const INDEX_MASK: u32 = (1 << Self::INDEX_BITS) - 1;

    /// Panics if `index` does not fit in 30 bits (a city has fewer than a
    /// billion containers of one level).
    #[must_use]
    pub fn new(level: ContainerLevel, index: u32) -> ContainerRef {
        assert!(
            index <= Self::INDEX_MASK,
            "container index {index} too large"
        );
        ContainerRef((level as u32) << Self::INDEX_BITS | index)
    }

    #[must_use]
    pub fn level(self) -> ContainerLevel {
        match self.0 >> Self::INDEX_BITS {
            0 => ContainerLevel::Region,
            1 => ContainerLevel::District,
            2 => ContainerLevel::Module,
            _ => ContainerLevel::Building,
        }
    }

    #[must_use]
    pub fn index(self) -> u32 {
        self.0 & Self::INDEX_MASK
    }

    /// The packed value: level in the top two bits, index below.
    #[must_use]
    pub fn bits(self) -> u32 {
        self.0
    }

    pub(crate) fn from_bits(bits: u32) -> ContainerRef {
        ContainerRef(bits)
    }
}

/// Which containers a view's highways join.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Grain {
    /// One highway per pair of districts (Systems level).
    District,
    /// One highway per pair of modules (Modules level).
    Module,
}

impl Grain {
    /// The grain of highways at a zoom level: districts at Systems, modules
    /// at Modules, none closer in (connections there come with a focus).
    #[must_use]
    pub fn for_level(level: ZoomLevel) -> Option<Grain> {
        match level {
            ZoomLevel::Systems => Some(Grain::District),
            ZoomLevel::Modules => Some(Grain::Module),
            _ => None,
        }
    }

    fn level(self) -> ContainerLevel {
        match self {
            Grain::District => ContainerLevel::District,
            Grain::Module => ContainerLevel::Module,
        }
    }
}

/// One file-grain edge between two buildings (indexes into
/// [`City::buildings`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RibbonEdge {
    pub src: u32,
    pub dst: u32,
    pub kind: EdgeKind,
    pub confidence: Confidence,
    pub count: u32,
}

/// How a ribbon is drawn for confidence (SDD 6.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ConfidenceClass {
    /// More than half the count is Exact or Resolved, or Likely and better
    /// without a Likely majority.
    Solid = 0,
    /// Solid and thinner: more than half the count is Likely.
    Thin = 1,
    /// Dashed: at least half the count is Possible.
    Dashed = 2,
}

/// Which way a ribbon's edges run, from [`Ribbon::from`] to [`Ribbon::to`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Direction {
    Forward = 0,
    Backward = 1,
    Both = 2,
}

/// One highway, ready for the ribbon pass: the highway instance record.
///
/// Stable for stories #08 (ribbon pass) and #09 (highways from the open
/// repository): fields are only added at the end, never reordered or
/// changed in meaning, and [`RibbonSet::to_bytes`] writes them in this
/// order ([`RIBBON_RECORD_VERSION`] counts changes). Coordinates are in
/// city cells on the ground plane (x east from column 0, y south from row
/// 0); heights are the render pass's choice. The path is `ends[0]`, then
/// the used `controls`, then `ends[1]`; direction is relative to that
/// order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ribbon {
    /// The lower end ([`ContainerRef`] order).
    pub from: ContainerRef,
    /// The higher end.
    pub to: ContainerRef,
    /// Plate centres of `from` and `to`, in cells (x east, y south).
    pub ends: [[f32; 2]; 2],
    /// The shared exits on the way, from `from` to `to`; the first
    /// `control_count` are used, the rest are zero.
    pub controls: [[f32; 2]; MAX_CONTROLS],
    pub control_count: u8,
    /// The kind with the largest count (the lowest kind on a tie).
    pub kind: EdgeKind,
    pub class: ConfidenceClass,
    pub direction: Direction,
    /// Sum of the counts of the edges it stands for.
    pub count: u32,
    /// [`width_for`] of `count`.
    pub width: f32,
}

impl Ribbon {
    /// The control points in use.
    #[must_use]
    pub fn control_points(&self) -> &[[f32; 2]] {
        &self.controls[..usize::from(self.control_count)]
    }
}

/// What a view takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewParams {
    pub grain: Grain,
    /// Count Possible edges (off by default, SDD 6.2).
    pub include_possible: bool,
    /// Leave out edges that touch a hub (SDD 6.3).
    pub leave_out_hubs: bool,
    /// The most ribbons; [`MAX_RIBBONS`] by default.
    pub cap: usize,
}

impl Default for ViewParams {
    fn default() -> ViewParams {
        ViewParams {
            grain: Grain::District,
            include_possible: false,
            leave_out_hubs: false,
            cap: MAX_RIBBONS,
        }
    }
}

/// Counts of one view, for stats and tests. Counts are edge counts (sums of
/// [`RibbonEdge::count`]) unless named pairs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SetStats {
    /// Container pairs at the grain before the cap.
    pub pairs: u32,
    /// Pairs merged upward by the cap.
    pub merged_pairs: u32,
    /// Pairs the cap could not merge upward, all reasons; and their count.
    pub dropped_pairs: u32,
    pub dropped: u64,
    /// Of those: pairs whose ends met when lifted (two modules of one
    /// district, say), and their count.
    pub dropped_met_pairs: u32,
    pub dropped_met: u64,
    /// Of those: pairs with no parent left (districts of a city with no
    /// regions, say), and their count.
    pub dropped_top_pairs: u32,
    pub dropped_top: u64,
    /// Count inside one container at the grain (no highway).
    pub inside: u64,
    /// Count left out as Possible.
    pub left_out_possible: u64,
    /// Count left out as touching a hub.
    pub left_out_hubs: u64,
    /// Count whose module has no parent at the grain.
    pub unplaced: u64,
}

/// The ribbons of one view, strongest first (count, then ends).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RibbonSet {
    pub ribbons: Vec<Ribbon>,
    pub stats: SetStats,
}

/// Version of the [`Ribbon`] record and its byte layout.
pub const RIBBON_RECORD_VERSION: u32 = 1;

/// Bytes per ribbon in [`RibbonSet::to_bytes`].
pub const RIBBON_BYTES: usize = 4 + 4 + 16 + 8 * MAX_CONTROLS + 4 + 4 + 4;

impl RibbonSet {
    /// The ribbons as little-endian bytes, [`RIBBON_BYTES`] (84) each, in
    /// [`Ribbon`] field order:
    ///
    /// | offset | bytes | field |
    /// | --- | --- | --- |
    /// | 0 | 4 | `from` ([`ContainerRef::bits`]) |
    /// | 4 | 4 | `to` |
    /// | 8 | 16 | `ends`, two (x, y) `f32` pairs |
    /// | 24 | 48 | `controls`, six (x, y) `f32` pairs, unused ones zero |
    /// | 72 | 1 | `control_count` |
    /// | 73 | 1 | `kind` ([`EdgeKind`] value) |
    /// | 74 | 1 | `class` ([`ConfidenceClass`] value) |
    /// | 75 | 1 | `direction` ([`Direction`] value) |
    /// | 76 | 4 | `count` `u32` |
    /// | 80 | 4 | `width` `f32` |
    ///
    /// The determinism tests compare these.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.ribbons.len() * RIBBON_BYTES);
        for r in &self.ribbons {
            out.extend_from_slice(&r.from.bits().to_le_bytes());
            out.extend_from_slice(&r.to.bits().to_le_bytes());
            for p in r.ends.iter().chain(&r.controls) {
                out.extend_from_slice(&p[0].to_le_bytes());
                out.extend_from_slice(&p[1].to_le_bytes());
            }
            out.extend_from_slice(&[
                r.control_count,
                r.kind.value(),
                r.class as u8,
                r.direction as u8,
            ]);
            out.extend_from_slice(&r.count.to_le_bytes());
            out.extend_from_slice(&r.width.to_le_bytes());
        }
        out
    }
}

/// Width of a ribbon of `count` edges: `1 + log2(count)`, with the
/// fraction between powers of two taken linearly, so it is exact float
/// arithmetic and the same on every platform. 1 edge is 1.0, 2 is 2.0,
/// 1,024 is 11.0; 0 is 0.0.
#[must_use]
pub fn width_for(count: u32) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let k = count.ilog2();
    let base = 1u32 << k;
    let frac = (count - base) as f32 / base as f32;
    1.0 + k as f32 + frac
}

/// Errors of [`RibbonTable::apply`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RibbonError {
    /// A building index is not in the city.
    NoSuchBuilding(u32),
    /// The old edges name a count the table does not hold.
    NotInTable(RibbonEdge),
}

impl std::fmt::Display for RibbonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RibbonError::NoSuchBuilding(b) => write!(f, "building {b} is not in the city"),
            RibbonError::NotInTable(e) => write!(f, "edge {e:?} is not in the ribbon table"),
        }
    }
}

impl std::error::Error for RibbonError {}

/// A fixed, fast hasher: the table's iteration order never reaches the
/// output (every output is sorted), but a fixed hasher keeps runs alike.
#[derive(Default, Clone, Copy)]
pub(crate) struct FxHasher(u64);

const FX_K: u64 = 0x517c_c1b7_2722_0a95;

impl FxHasher {
    #[inline]
    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(FX_K);
    }
}

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut b = [0u8; 8];
            b[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(b));
        }
    }
    fn write_u8(&mut self, v: u8) {
        self.add(u64::from(v));
    }
    fn write_u32(&mut self, v: u32) {
        self.add(u64::from(v));
    }
    fn write_u64(&mut self, v: u64) {
        self.add(v);
    }
    fn write_usize(&mut self, v: usize) {
        self.add(v as u64);
    }
    fn finish(&self) -> u64 {
        // A final mix: the multiply alone leaves the low bits (the bucket)
        // depending on the low bits of the input only.
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

pub(crate) type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

/// One table row: a directed module pair, a kind, a confidence and whether
/// either end is a hub.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Key {
    src: u32,
    dst: u32,
    kind: u8,
    confidence: u8,
    hub: bool,
}

/// Totals of a table, as edge counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableStats {
    /// Count between two different modules (kept in the table).
    pub between: u64,
    /// Count inside one module (not kept).
    pub inside: u64,
    /// Count with an end in a building that has no module.
    pub unplaced: u64,
    /// Edges from a building to itself (ignored).
    pub self_edges: u64,
}

/// Edge counts per module pair, kind, confidence and hub flag. Tied to one
/// [`City`]: a new layout needs a new table, and so does a new hub set.
#[derive(Clone, Debug, Default)]
pub struct RibbonTable {
    rows: FxMap<Key, u64>,
    hubs: Vec<u32>,
    buildings: u32,
    stats: TableStats,
}

impl PartialEq for RibbonTable {
    fn eq(&self, other: &RibbonTable) -> bool {
        self.hubs == other.hubs
            && self.buildings == other.buildings
            && self.stats == other.stats
            && self.rows.len() == other.rows.len()
            && self.rows.iter().all(|(k, v)| other.rows.get(k) == Some(v))
    }
}

/// Where an edge lands in a table.
enum Place {
    Row(Key),
    Inside,
    Unplaced,
    SelfEdge,
}

impl RibbonTable {
    /// The table of `edges` over `city`. `hubs` are building indexes; edges
    /// that touch one are marked so a view can leave them out. An edge with
    /// a building index outside the city is skipped and counted unplaced.
    #[must_use]
    pub fn build(city: &City, edges: impl IntoIterator<Item = RibbonEdge>, hubs: &[u32]) -> Self {
        let mut hubs = hubs.to_vec();
        hubs.sort_unstable();
        hubs.dedup();
        let mut t = RibbonTable {
            rows: FxMap::default(),
            hubs,
            buildings: city.buildings.len() as u32,
            stats: TableStats::default(),
        };
        for e in edges {
            let c = u64::from(e.count);
            match t.place(city, &e) {
                Some(Place::Row(k)) => {
                    *t.rows.entry(k).or_insert(0) += c;
                    t.stats.between += c;
                }
                Some(Place::Inside) => t.stats.inside += c,
                Some(Place::SelfEdge) => t.stats.self_edges += c,
                Some(Place::Unplaced) | None => t.stats.unplaced += c,
            }
        }
        t.rows.retain(|_, v| *v > 0);
        t
    }

    /// Where `e` lands, or `None` for a building outside the city.
    fn place(&self, city: &City, e: &RibbonEdge) -> Option<Place> {
        let (s, d) = (
            city.buildings.get(e.src as usize)?,
            city.buildings.get(e.dst as usize)?,
        );
        if e.src == e.dst {
            return Some(Place::SelfEdge);
        }
        let modules = city.modules.len() as u32;
        if s.module == NONE || d.module == NONE || s.module >= modules || d.module >= modules {
            return Some(Place::Unplaced);
        }
        if s.module == d.module {
            return Some(Place::Inside);
        }
        Some(Place::Row(Key {
            src: s.module,
            dst: d.module,
            kind: e.kind.value(),
            confidence: e.confidence.value(),
            hub: self.is_hub(e.src) || self.is_hub(e.dst),
        }))
    }

    fn is_hub(&self, b: u32) -> bool {
        self.hubs.binary_search(&b).is_ok()
    }

    /// Replace one source's edges: `old` are the edges the table was built
    /// or last patched with for the sources being changed, `new` their
    /// replacements. Checked first: on an error nothing has changed.
    ///
    /// The table keeps counts per module pair, not per file, so the check
    /// catches only an `old` list that would take a row or a total below
    /// zero. An old edge the table never held, on a row whose count is
    /// large enough, is not caught and leaves the table off a fresh build:
    /// callers must pass the edges they built or last patched with
    /// ([`graph::apply_delta`] reads them from the graph before it changes).
    pub fn apply(
        &mut self,
        city: &City,
        old: &[RibbonEdge],
        new: &[RibbonEdge],
    ) -> Result<(), RibbonError> {
        let mut delta: FxMap<Key, i128> = FxMap::default();
        let mut stats = [0i128; 4];
        for (list, sign) in [(old, -1i128), (new, 1i128)] {
            for e in list {
                for b in [e.src, e.dst] {
                    if b >= self.buildings || b as usize >= city.buildings.len() {
                        return Err(RibbonError::NoSuchBuilding(b));
                    }
                }
                let c = sign * i128::from(e.count);
                match self.place(city, e) {
                    Some(Place::Row(k)) => {
                        *delta.entry(k).or_insert(0) += c;
                        stats[0] += c;
                    }
                    Some(Place::Inside) => stats[1] += c,
                    Some(Place::Unplaced) | None => stats[2] += c,
                    Some(Place::SelfEdge) => stats[3] += c,
                }
            }
        }
        // Check every row and total stays at or above zero.
        for (k, &d) in &delta {
            let have = i128::from(self.rows.get(k).copied().unwrap_or(0));
            if have + d < 0 {
                let e = old
                    .iter()
                    .find(|e| matches!(self.place(city, e), Some(Place::Row(x)) if x == *k))
                    .copied()
                    .expect("a negative delta comes from an old edge");
                return Err(RibbonError::NotInTable(e));
            }
        }
        let totals = [
            self.stats.between,
            self.stats.inside,
            self.stats.unplaced,
            self.stats.self_edges,
        ];
        for i in 0..4 {
            if i128::from(totals[i]) + stats[i] < 0 {
                // Name an old edge of the total that went below zero.
                let of_total = |e: &&RibbonEdge| {
                    let at = match self.place(city, e) {
                        Some(Place::Row(_)) => 0,
                        Some(Place::Inside) => 1,
                        Some(Place::Unplaced) | None => 2,
                        Some(Place::SelfEdge) => 3,
                    };
                    at == i
                };
                let e = old
                    .iter()
                    .find(of_total)
                    .copied()
                    .expect("a negative total comes from an old edge");
                return Err(RibbonError::NotInTable(e));
            }
        }
        for (k, d) in delta {
            let v = self.rows.entry(k).or_insert(0);
            *v = (i128::from(*v) + d) as u64;
            if *v == 0 {
                self.rows.remove(&k);
            }
        }
        let add = |t: &mut u64, d: i128| *t = (i128::from(*t) + d) as u64;
        add(&mut self.stats.between, stats[0]);
        add(&mut self.stats.inside, stats[1]);
        add(&mut self.stats.unplaced, stats[2]);
        add(&mut self.stats.self_edges, stats[3]);
        Ok(())
    }

    /// Rows held (module pair, kind, confidence, hub flag).
    #[must_use]
    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    #[must_use]
    pub fn stats(&self) -> TableStats {
        self.stats
    }

    /// The hub buildings, sorted.
    #[must_use]
    pub fn hubs(&self) -> &[u32] {
        &self.hubs
    }

    /// Approximate heap bytes of the table.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        self.rows.capacity() * (std::mem::size_of::<(Key, u64)>() + 1) + self.hubs.capacity() * 4
    }

    /// The ribbons of a view of `city` (the city the table was built for).
    #[must_use]
    pub fn view(&self, city: &City, p: &ViewParams) -> RibbonSet {
        let tree = route::Tree::new(city);
        let grain = p.grain.level();
        let mut stats = SetStats::default();

        // The grain pair of a row, or what happened to it.
        let at_grain =
            |k: &Key, c: u64, stats: &mut SetStats| -> Option<(ContainerRef, ContainerRef)> {
                if !p.include_possible && k.confidence == Confidence::Possible.value() {
                    stats.left_out_possible += c;
                    return None;
                }
                if p.leave_out_hubs && k.hub {
                    stats.left_out_hubs += c;
                    return None;
                }
                let lift =
                    |m: u32| tree.ancestor_at(ContainerRef::new(ContainerLevel::Module, m), grain);
                let (Some(a), Some(b)) = (lift(k.src), lift(k.dst)) else {
                    stats.unplaced += c;
                    return None;
                };
                if a == b {
                    stats.inside += c;
                    return None;
                }
                Some((a, b))
            };

        // Totals per undirected grain pair.
        let mut totals: FxMap<u64, u64> = FxMap::default();
        for (k, &c) in &self.rows {
            if let Some((a, b)) = at_grain(k, c, &mut stats) {
                *totals.entry(pair_key(a, b)).or_insert(0) += c;
            }
        }
        stats.pairs = totals.len() as u32;

        let out = cap::cap(totals, p.cap, |k| tree.lift_pair(k));
        stats.merged_pairs = out.merged;
        stats.dropped_met_pairs = out.met_pairs;
        stats.dropped_met = out.met;
        stats.dropped_top_pairs = out.top_pairs;
        stats.dropped_top = out.top;
        stats.dropped_pairs = out.met_pairs + out.top_pairs;
        stats.dropped = out.met + out.top;

        // Kind, confidence and direction of each kept ribbon.
        let mut agg: FxMap<u64, Agg> = FxMap::default();
        let mut scratch = SetStats::default();
        for (k, &c) in &self.rows {
            let Some((a, b)) = at_grain(k, c, &mut scratch) else {
                continue;
            };
            let mut key = pair_key(a, b);
            let found = loop {
                if out.kept.contains_key(&key) {
                    break true;
                }
                match tree.lift_pair(key) {
                    Ok(up) => key = up,
                    Err(_) => break false,
                }
            };
            if !found {
                continue;
            }
            let (lo, _) = split_key(key);
            let forward = tree.ancestor_at(a, lo.level()) == Some(lo);
            let g = agg.entry(key).or_default();
            g.kinds[usize::from(k.kind)] += c;
            match k.confidence {
                x if x == Confidence::Possible.value() => g.possible += c,
                x if x == Confidence::Likely.value() => g.likely += c,
                _ => g.strong += c,
            }
            if forward {
                g.forward += c;
            } else {
                g.backward += c;
            }
        }

        let mut ribbons: Vec<Ribbon> = agg
            .into_iter()
            .map(|(key, g)| {
                let total = g.possible + g.likely + g.strong;
                debug_assert_eq!(Some(&total), out.kept.get(&key));
                let (from, to) = split_key(key);
                let (ends, controls, control_count) = tree.route(from, to);
                let kind = (0..KIND_COUNT)
                    .max_by_key(|&i| (g.kinds[i], std::cmp::Reverse(i)))
                    .and_then(|i| EdgeKind::from_value(i as u8))
                    .unwrap_or(EdgeKind::Imports);
                let class = if g.possible * 2 >= total {
                    ConfidenceClass::Dashed
                } else if g.likely * 2 > total {
                    ConfidenceClass::Thin
                } else {
                    ConfidenceClass::Solid
                };
                let direction = match (g.forward > 0, g.backward > 0) {
                    (true, true) => Direction::Both,
                    (true, false) => Direction::Forward,
                    _ => Direction::Backward,
                };
                let count = u32::try_from(total).unwrap_or(u32::MAX);
                Ribbon {
                    from,
                    to,
                    ends,
                    controls,
                    control_count,
                    kind,
                    class,
                    direction,
                    count,
                    width: width_for(count),
                }
            })
            .collect();
        ribbons.sort_by(|x, y| {
            y.count
                .cmp(&x.count)
                .then(x.from.cmp(&y.from))
                .then(x.to.cmp(&y.to))
        });
        RibbonSet { ribbons, stats }
    }
}

#[derive(Default)]
struct Agg {
    kinds: [u64; KIND_COUNT],
    possible: u64,
    likely: u64,
    strong: u64,
    forward: u64,
    backward: u64,
}

/// The undirected key of a pair: the lower end in the high half.
pub(crate) fn pair_key(a: ContainerRef, b: ContainerRef) -> u64 {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    u64::from(lo.bits()) << 32 | u64::from(hi.bits())
}

pub(crate) fn split_key(k: u64) -> (ContainerRef, ContainerRef) {
    (
        ContainerRef::from_bits((k >> 32) as u32),
        ContainerRef::from_bits(k as u32),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_is_log2_and_exact() {
        assert_eq!(width_for(0), 0.0);
        assert_eq!(width_for(1), 1.0);
        assert_eq!(width_for(2), 2.0);
        assert_eq!(width_for(3), 2.5);
        assert_eq!(width_for(4), 3.0);
        assert_eq!(width_for(1024), 11.0);
        assert!(width_for(u32::MAX) <= 33.0);
        let mut last = 0.0;
        for c in 0..5000 {
            let w = width_for(c);
            assert!(w >= last, "width must not fall: {c}");
            last = w;
        }
    }

    #[test]
    fn container_ref_round_trips_and_orders_by_level() {
        for level in [
            ContainerLevel::Region,
            ContainerLevel::District,
            ContainerLevel::Module,
            ContainerLevel::Building,
        ] {
            for i in [0, 1, 77, ContainerRef::INDEX_MASK] {
                let c = ContainerRef::new(level, i);
                assert_eq!((c.level(), c.index()), (level, i));
            }
        }
        assert!(
            ContainerRef::new(ContainerLevel::Region, 900)
                < ContainerRef::new(ContainerLevel::District, 0)
        );
        let (a, b) = (
            ContainerRef::new(ContainerLevel::Module, 9),
            ContainerRef::new(ContainerLevel::Module, 3),
        );
        assert_eq!(pair_key(a, b), pair_key(b, a));
        assert_eq!(split_key(pair_key(a, b)), (b, a));
    }

    #[test]
    fn grain_follows_the_zoom_level() {
        assert_eq!(Grain::for_level(ZoomLevel::Systems), Some(Grain::District));
        assert_eq!(Grain::for_level(ZoomLevel::Modules), Some(Grain::Module));
        assert_eq!(Grain::for_level(ZoomLevel::Files), None);
        assert_eq!(Grain::for_level(ZoomLevel::Code), None);
    }

    #[test]
    fn edge_kinds_fit_the_kind_count() {
        assert!(EdgeKind::from_value(KIND_COUNT as u8 - 1).is_some());
        assert!(EdgeKind::from_value(KIND_COUNT as u8).is_none());
    }
}
