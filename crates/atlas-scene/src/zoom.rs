//! The five zoom levels (SDD 4.2): which one is in force for a view, with
//! 10% hysteresis, the level a project opens at, and what each level shows.
//!
//! The zoom level is a statement about the screen centre. It drives labels,
//! floors and the interface's zoom ladder. It does not choose what is drawn
//! where: that is the per-tile level of detail ([`crate::Rep`],
//! [`crate::LodParams`]), which keeps the caps and is decided tile by tile.
//!
//! [`probe`] measures the view; [`next_level`] is a pure state function of
//! the previous level and those measures. Every threshold is in physical
//! pixels (decision 0002), so HiDPI scaling does not change the level at a
//! given surface size. Pixel sizes come from [`View::px_per_cell`] at the
//! distance of what is measured. That scale assumes a perspective view: an
//! orthographic camera (#115) needs a constant scale from [`View`] first.

use atlas_layout::Span;

use crate::data::{PLOT_INSET, SceneData, TOP_CHUNK};
use crate::input::Shape;
use crate::select::Selection;
use crate::view::View;

/// One of the five zoom levels, coarse to fine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ZoomLevel {
    /// Whole repo: districts (regions first when there are any), docks,
    /// landmarks.
    Systems = 1,
    /// One district: neighbourhoods, buildings as blocks.
    Modules = 2,
    /// One neighbourhood: individual buildings.
    Files = 3,
    /// A few buildings: floors.
    Symbols = 4,
    /// One building: each floor shows its signature.
    Code = 5,
}

impl ZoomLevel {
    pub const ALL: [ZoomLevel; 5] = [
        ZoomLevel::Systems,
        ZoomLevel::Modules,
        ZoomLevel::Files,
        ZoomLevel::Symbols,
        ZoomLevel::Code,
    ];

    /// The level's number, 1 to 5, as SDD 4.2 numbers them.
    #[must_use]
    pub const fn number(self) -> u8 {
        self as u8
    }

    /// The level's name as the interface shows it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            ZoomLevel::Systems => "Systems",
            ZoomLevel::Modules => "Modules",
            ZoomLevel::Files => "Files",
            ZoomLevel::Symbols => "Symbols",
            ZoomLevel::Code => "Code",
        }
    }

    #[must_use]
    pub const fn finer(self) -> Option<ZoomLevel> {
        match self {
            ZoomLevel::Systems => Some(ZoomLevel::Modules),
            ZoomLevel::Modules => Some(ZoomLevel::Files),
            ZoomLevel::Files => Some(ZoomLevel::Symbols),
            ZoomLevel::Symbols => Some(ZoomLevel::Code),
            ZoomLevel::Code => None,
        }
    }

    #[must_use]
    pub const fn coarser(self) -> Option<ZoomLevel> {
        match self {
            ZoomLevel::Systems => None,
            ZoomLevel::Modules => Some(ZoomLevel::Systems),
            ZoomLevel::Files => Some(ZoomLevel::Modules),
            ZoomLevel::Symbols => Some(ZoomLevel::Files),
            ZoomLevel::Code => Some(ZoomLevel::Symbols),
        }
    }

    /// What this level shows (SDD 4.2, "What each level shows").
    #[must_use]
    pub const fn content(self) -> LevelContent {
        use LabelClass as L;
        let none = LabelClassSet::EMPTY;
        match self {
            ZoomLevel::Systems => LevelContent {
                floors: false,
                label_classes: none.with(L::DistrictNames).with(L::Landmarks),
                signatures: false,
            },
            ZoomLevel::Modules => LevelContent {
                floors: false,
                label_classes: none.with(L::ModuleNames),
                signatures: false,
            },
            ZoomLevel::Files => LevelContent {
                floors: false,
                label_classes: none.with(L::FileNames),
                signatures: false,
            },
            ZoomLevel::Symbols => LevelContent {
                floors: true,
                label_classes: none.with(L::SymbolNames),
                signatures: false,
            },
            ZoomLevel::Code => LevelContent {
                floors: true,
                label_classes: none.with(L::LineNumbers),
                signatures: true,
            },
        }
    }
}

impl std::fmt::Display for ZoomLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// A kind of label (SDD 4.2, the Labels column).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LabelClass {
    DistrictNames = 0,
    /// The top 10 landmarks (SDD 4.1).
    Landmarks = 1,
    ModuleNames = 2,
    FileNames = 3,
    SymbolNames = 4,
    LineNumbers = 5,
}

impl LabelClass {
    pub const ALL: [LabelClass; 6] = [
        LabelClass::DistrictNames,
        LabelClass::Landmarks,
        LabelClass::ModuleNames,
        LabelClass::FileNames,
        LabelClass::SymbolNames,
        LabelClass::LineNumbers,
    ];
}

/// A set of [`LabelClass`]es, one bit each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LabelClassSet(pub u8);

impl LabelClassSet {
    pub const EMPTY: LabelClassSet = LabelClassSet(0);

    #[must_use]
    pub const fn with(self, class: LabelClass) -> LabelClassSet {
        LabelClassSet(self.0 | (1 << class as u8))
    }

    #[must_use]
    pub const fn contains(self, class: LabelClass) -> bool {
        self.0 & (1 << class as u8) != 0
    }

    /// The classes in the set, in [`LabelClass::ALL`] order.
    pub fn iter(self) -> impl Iterator<Item = LabelClass> {
        LabelClass::ALL
            .into_iter()
            .filter(move |&c| self.contains(c))
    }
}

/// What a zoom level enables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LevelContent {
    /// Floors drawn on facades.
    pub floors: bool,
    /// Which labels are placed.
    pub label_classes: LabelClassSet,
    /// Each floor shows its signature.
    pub signatures: bool,
}

/// Systems to Modules: the district under the screen centre is wider than
/// this share of the view's shorter side.
pub const DISTRICT_SHARE: f64 = 0.5;
/// Modules to Files: the median building in view is wider than this, px.
pub const MEDIAN_BUILDING_PX: f64 = 28.0;
/// Files to Symbols: the building nearest the centre is wider than this, px.
pub const CENTRE_BUILDING_PX: f64 = 240.0;
/// Symbols to Code: that building's facade is taller than this share of the
/// view's height. In an orthographic (2D) view, where no facade shows, its
/// drawn width is measured against the same share instead.
pub const FACADE_SHARE: f64 = 0.7;
/// A level is left for the coarser one only below this share of the
/// threshold that led to it (SDD 4.2: 10% hysteresis).
pub const HYSTERESIS: f64 = 0.1;
/// Buildings the median is taken over, at most.
pub const MEDIAN_SAMPLES: usize = 512;

/// What [`next_level`] needs to know about a view. Pixels are physical.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ZoomProbe {
    /// Width on screen of the district under the screen centre (the larger
    /// side of its rectangle), px.
    pub centre_district_px: f64,
    /// Median drawn width of the buildings in view, px; not a number when
    /// no building is in view, which moves no level.
    pub median_building_px: f64,
    /// Drawn width of the building nearest the screen centre, px.
    pub centre_building_px: f64,
    /// Height on screen of that building's facade at its current lens
    /// height, px; in an orthographic view its drawn width instead.
    pub centre_facade_px: f64,
    /// The view's shorter side, px.
    pub view_short_px: f64,
    /// The view's height, px.
    pub view_h_px: f64,
}

impl ZoomProbe {
    /// The measure and threshold of the rule that leads from `from` to the
    /// next finer level, or `None` at Code.
    #[must_use]
    pub fn rule(&self, from: ZoomLevel) -> Option<(f64, f64)> {
        match from {
            ZoomLevel::Systems => {
                Some((self.centre_district_px, DISTRICT_SHARE * self.view_short_px))
            }
            ZoomLevel::Modules => Some((self.median_building_px, MEDIAN_BUILDING_PX)),
            ZoomLevel::Files => Some((self.centre_building_px, CENTRE_BUILDING_PX)),
            ZoomLevel::Symbols => Some((self.centre_facade_px, FACADE_SHARE * self.view_h_px)),
            ZoomLevel::Code => None,
        }
    }
}

/// The zoom level in force after `prev`, for a view measured by `probe`
/// (SDD 4.2). Moves at most one level per call: one level finer when the
/// measure of the rule out of `prev` exceeds its threshold, one level
/// coarser when the measure of the rule that led to `prev` falls below 90%
/// of its threshold. When both are due, it moves coarser. A measure that is
/// not a number moves nothing.
#[must_use]
pub fn next_level(prev: ZoomLevel, probe: &ZoomProbe) -> ZoomLevel {
    if let Some(coarser) = prev.coarser()
        && let Some((m, t)) = probe.rule(coarser)
        && m < t * (1.0 - HYSTERESIS)
    {
        return coarser;
    }
    if let Some(finer) = prev.finer()
        && let Some((m, t)) = probe.rule(prev)
        && m > t
    {
        return finer;
    }
    prev
}

/// The level a project of `file_count` files opens at (SDD 4.2, "Small
/// projects skip levels"): Symbols for a single file, Files under 30 files,
/// Systems otherwise. The levels above it are skipped: a caller keeps the
/// level at or below it in detail (`next_level(..).max(opening)`).
#[must_use]
pub fn opening_level(file_count: usize) -> ZoomLevel {
    match file_count {
        1 => ZoomLevel::Symbols,
        n if n < 30 => ZoomLevel::Files,
        _ => ZoomLevel::Systems,
    }
}

/// The zoom level over time: [`next_level`] applied until it settles, no
/// coarser than the project's opening level, and with
/// a minimum stay: a level stays in force at least `min_dwell_ms` before the
/// next switch (SDD 4.2, decision 0031: 200 ms,
/// [`crate::LodParams::min_dwell_ms`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomState {
    level: ZoomLevel,
    floor: ZoomLevel,
    changed_at: Option<f64>,
}

impl ZoomState {
    /// Starts at `opening`, which is also the floor.
    #[must_use]
    pub fn new(opening: ZoomLevel) -> ZoomState {
        ZoomState {
            level: opening,
            floor: opening,
            changed_at: None,
        }
    }

    #[must_use]
    pub fn level(&self) -> ZoomLevel {
        self.level
    }

    /// A new opening level (the file count changed): the level is kept, no
    /// coarser than it.
    pub fn set_floor(&mut self, floor: ZoomLevel) {
        self.floor = floor;
        self.level = self.level.max(floor);
    }

    /// The level after a frame at `now_ms` measured by `probe`: unchanged
    /// within `min_dwell_ms` of the last change, else [`next_level`] until
    /// it settles (a still camera after a fast zoom shows the right level at
    /// once).
    pub fn update(&mut self, probe: &ZoomProbe, now_ms: f64, min_dwell_ms: f64) -> ZoomLevel {
        if min_dwell_ms > 0.0 && self.changed_at.is_some_and(|t| now_ms - t < min_dwell_ms) {
            return self.level;
        }
        let mut z = self.level;
        for _ in 0..ZoomLevel::ALL.len() {
            let n = next_level(z, probe).max(self.floor);
            if n == z {
                break;
            }
            z = n;
        }
        if z != self.level {
            self.level = z;
            self.changed_at = Some(now_ms);
        }
        z
    }
}

impl ZoomState {
    /// When a switch that `probe` asks for but the minimum stay holds back
    /// becomes possible, ms; `None` when no switch is due or none is held.
    /// A render loop that stops drawing on a still camera keeps going until
    /// then, so the level does not stay stale until the next input.
    #[must_use]
    pub fn held_until(&self, probe: &ZoomProbe, min_dwell_ms: f64) -> Option<f64> {
        let changed = self.changed_at?;
        if min_dwell_ms <= 0.0 || next_level(self.level, probe).max(self.floor) == self.level {
            return None;
        }
        Some(changed + min_dwell_ms)
    }
}

/// Drawn width of a building on a plot of side `footprint` cells.
fn drawn(footprint: f32) -> f64 {
    f64::from(footprint) * (1.0 - 2.0 * f64::from(PLOT_INSET))
}

/// Squared distance in the ground plane from `p` to the box's footprint.
fn dist2_xy(p: [f64; 3], min: [f64; 2], max: [f64; 2]) -> f64 {
    let mut d2 = 0.0;
    for i in 0..2 {
        let d = (min[i] - p[i]).max(p[i] - max[i]).max(0.0);
        d2 += d * d;
    }
    d2
}

/// Positive finite floats order like their bit patterns.
fn key(d2: f64) -> u64 {
    if d2.is_finite() && d2 >= 0.0 {
        d2.to_bits()
    } else {
        u64::MAX
    }
}

/// The building nearest the ground point `p`: (its leaf tile, shape, index
/// in the shape's array of the tile's chunk). Best-first over the tile
/// tree, so only tiles near `p` are opened. Ties go to the first found in
/// tile order, then shape order.
fn nearest_building(scene: &SceneData, p: [f64; 3]) -> Option<(u32, Shape, u32)> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    if scene.tiles.is_empty() {
        return None;
    }
    let mut best: Option<(u64, u32, Shape, u32)> = None;
    let mut heap: BinaryHeap<Reverse<(u64, u32)>> = BinaryHeap::new();
    let node_key = |i: u32| {
        let b = &scene.nodes[i as usize].bounds;
        if b.is_empty() {
            u64::MAX
        } else {
            key(dist2_xy(p, [b.min[0], b.min[1]], [b.max[0], b.max[1]]))
        }
    };
    heap.push(Reverse((node_key(0), 0)));
    while let Some(Reverse((d, i))) = heap.pop() {
        if d == u64::MAX || best.is_some_and(|b| d > b.0) {
            break;
        }
        let tn = &scene.tiles[i as usize];
        if !tn.is_leaf() {
            for c in tn.children().start..tn.children().end {
                heap.push(Reverse((node_key(c), c)));
            }
            continue;
        }
        let chunk = scene.nodes[i as usize].chunk;
        if chunk == TOP_CHUNK {
            continue;
        }
        let o = scene.anchor_origin(i);
        for shape in Shape::ALL {
            let span = scene.shape_span(i, shape);
            let arr = scene.buildings(chunk, shape);
            for idx in span.start..span.end {
                let r = &arr[idx as usize];
                let inset = f64::from(PLOT_INSET * r.footprint);
                let x0 = o[0] + f64::from(r.local_xy[0]) + inset;
                let y0 = o[1] + f64::from(r.local_xy[1]) + inset;
                let w = drawn(r.footprint);
                let d = key(dist2_xy(p, [x0, y0], [x0 + w, y0 + w]));
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, i, shape, idx));
                }
            }
        }
    }
    best.map(|(_, n, s, i)| (n, s, i))
}

/// The upper median of `v` (unordered afterwards), or 0 when empty.
fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f64::total_cmp).1
}

/// The ranges of `shape`'s arrays that tile `node` holds, as `(anchor tile,
/// range)` in array order: its own range at or below the anchor depth, else
/// the whole range of every anchor tile under it, in tile order.
fn shape_ranges(scene: &SceneData, node: u32, shape: Shape, out: &mut Vec<(u32, Span)>) {
    if scene.nodes[node as usize].chunk != TOP_CHUNK {
        out.push((node, scene.shape_span(node, shape)));
        return;
    }
    for c in scene.tiles[node as usize].children().range() {
        shape_ranges(scene, c as u32, shape, out);
    }
}

/// World centre of a building's drawn square at ground level. `node` must
/// be a tile of the building's chunk.
fn building_centre(scene: &SceneData, node: u32, shape: Shape, idx: u32) -> [f64; 3] {
    let o = scene.anchor_origin(node);
    let chunk = scene.nodes[node as usize].chunk;
    let r = &scene.buildings(chunk, shape)[idx as usize];
    let half = f64::from(r.footprint) * 0.5;
    [
        o[0] + f64::from(r.local_xy[0]) + half,
        o[1] + f64::from(r.local_xy[1]) + half,
        0.0,
    ]
}

/// Measures the view for [`next_level`].
///
/// - The district under the screen centre is the one whose rectangle holds
///   the ground point under the centre ([`View::ground_centre`]), else the
///   nearest one; its width is the larger side of its rectangle, at the
///   distance of that point.
/// - The building nearest the centre is found through the tile tree; its
///   width is its drawn width at its distance. Its facade is a vertical
///   segment `height(shape, index)` tall, the building's current lens
///   height (the caller knows which lens set is shown), measured at its
///   middle and shortened by the sine of the angle between the line of
///   sight and the vertical. `height(chunk, shape, index)` names the
///   building by its chunk's key and its index in the chunk's shape array.
///   In an orthographic (2D) view no facade shows, and the building's drawn
///   width stands in for it.
/// - The median building in view is taken over the buildings of the tiles
///   in `sel`'s cut, whether drawn individually or inside merged blocks: at
///   most [`MEDIAN_SAMPLES`], chosen by a fixed stride, so the cost does not
///   grow with the city. Samples outside the frustum are left out. With
///   no sample in view it is not a number, so the rule leading out of or
///   into Modules holds the level.
///
/// A view whose centre misses the ground measures 0 for the centre rules.
#[must_use]
pub fn probe(
    scene: &SceneData,
    view: &View,
    sel: &Selection,
    height: impl Fn(u32, Shape, u32) -> f32,
) -> ZoomProbe {
    let [vw, vh] = view.viewport;
    let mut out = ZoomProbe {
        view_short_px: vw.min(vh),
        view_h_px: vh,
        ..ZoomProbe::default()
    };
    out.median_building_px = median_building_px(scene, view, sel, &height);
    let Some(c) = view.ground_centre() else {
        return out;
    };

    // District under the centre: plates are inset by half a cell.
    let mut best: Option<(u64, f64)> = None;
    for plate in &scene.district_plates {
        let min = [
            f64::from(plate.local_xy[0]) - 0.5,
            f64::from(plate.local_xy[1]) - 0.5,
        ];
        let size = [
            f64::from(plate.size[0]) + 1.0,
            f64::from(plate.size[1]) + 1.0,
        ];
        let d = key(dist2_xy(c, min, [min[0] + size[0], min[1] + size[1]]));
        if best.is_none_or(|b| d < b.0) {
            best = Some((d, size[0].max(size[1])));
        }
    }
    if let Some((_, w)) = best {
        out.centre_district_px = w * view.px_per_cell(view.distance_to(c));
    }

    if let Some((leaf, shape, idx)) = nearest_building(scene, c) {
        let at = building_centre(scene, leaf, shape, idx);
        let px = view.px_per_cell(view.distance_to(at));
        let chunk = scene.nodes[leaf as usize].chunk;
        let r = &scene.buildings(chunk, shape)[idx as usize];
        out.centre_building_px = drawn(r.footprint) * px;
        let h = height(scene.chunks[chunk as usize].key, shape, idx);
        let h = if h.is_finite() {
            f64::from(h.max(0.0))
        } else {
            0.0
        };
        // The facade is a vertical segment: seen from above it shortens by
        // the sine of the angle between the line of sight and the vertical.
        let mid = [at[0], at[1], h * 0.5];
        let d = view.distance_to(mid);
        let cos = view.sight_cos(mid);
        out.centre_facade_px = if view.is_orthographic() {
            // The 2D map (#115): facades are not seen from straight above,
            // so the building's width on screen stands in for its facade.
            out.centre_building_px
        } else {
            h * (1.0 - cos * cos).sqrt() * view.px_per_cell(d)
        };
    }
    out
}

/// The median drawn width on screen of a fixed-stride sample of the
/// buildings in the tiles of `sel`'s cut that are in view.
fn median_building_px(
    scene: &SceneData,
    view: &View,
    sel: &Selection,
    height: &impl Fn(u32, Shape, u32) -> f32,
) -> f64 {
    // Their buildings as one virtual list: per tile, per shape, per anchor.
    let mut lists: Vec<(u32, Shape, Span)> = Vec::new();
    let mut tmp = Vec::new();
    for &(n, _) in &sel.cut {
        for s in Shape::ALL {
            tmp.clear();
            shape_ranges(scene, n, s, &mut tmp);
            lists.extend(tmp.iter().map(|&(a, r)| (a, s, r)));
        }
    }
    let total: u64 = lists.iter().map(|(_, _, r)| u64::from(r.len())).sum();
    if total == 0 {
        // No building in view (empty ground, past the city's edge): there
        // is no median, and a measure that is not a number moves nothing
        // (#319). A 0 here dropped the level on a pan.
        return f64::NAN;
    }
    let k = total.min(MEDIAN_SAMPLES as u64);
    let mut in_view: Vec<f64> = Vec::with_capacity(k as usize);
    let mut j = 0u64;
    let mut base = 0u64;
    for &(n, s, span) in &lists {
        let len = u64::from(span.len());
        let chunk = scene.nodes[n as usize].chunk;
        // Sample j sits at j * total / k.
        while j < k {
            let at = j * total / k;
            if at >= base + len {
                break;
            }
            let idx = span.start + (at - base) as u32;
            let r = &scene.buildings(chunk, s)[idx as usize];
            let p = building_centre(scene, n, s, idx);
            let dist = view.distance_to(p);
            let px = drawn(r.footprint) * view.px_per_cell(dist);
            let h = f64::from(height(scene.chunks[chunk as usize].key, s, idx));
            let top = [p[0], p[1], if h.is_finite() { h * 0.5 } else { 0.0 }];
            if view.contains_point(p) || view.contains_point(top) {
                in_view.push(px);
            }
            j += 1;
        }
        base += len;
        if j >= k {
            break;
        }
    }
    if in_view.is_empty() {
        // None of the sampled buildings is in view: no median (#319).
        return f64::NAN;
    }
    median(&mut in_view)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe_with(f: impl FnOnce(&mut ZoomProbe)) -> ZoomProbe {
        let mut p = ZoomProbe {
            view_short_px: 1440.0,
            view_h_px: 1440.0,
            ..ZoomProbe::default()
        };
        f(&mut p);
        p
    }

    /// For each rule: at its threshold nothing moves, just above it moves
    /// one level finer, and back at the threshold or down to 90% the finer
    /// level holds; just below 90% it moves back.
    #[test]
    fn each_rule_at_threshold_above_and_at_ninety_percent() {
        type Set = fn(&mut ZoomProbe, f64);
        let rules: [(ZoomLevel, f64, Set); 4] = [
            (ZoomLevel::Systems, 720.0, |p, v| p.centre_district_px = v),
            (ZoomLevel::Modules, 28.0, |p, v| p.median_building_px = v),
            (ZoomLevel::Files, 240.0, |p, v| p.centre_building_px = v),
            (ZoomLevel::Symbols, 1008.0, |p, v| p.centre_facade_px = v),
        ];
        for (i, &(from, threshold, set)) in rules.iter().enumerate() {
            let to = from.finer().unwrap();
            // Every rule before this one is well past its threshold, so the
            // level does not fall back for their sake.
            let at = |v: f64| {
                probe_with(|p| {
                    for &(_, t, s) in &rules[..i] {
                        s(p, t * 2.0);
                    }
                    set(p, v);
                })
            };
            let t = probe_with(|_| {}).rule(from).unwrap().1;
            assert!((t - threshold).abs() < 1e-9, "{from:?}: {t}");
            let threshold = t;
            assert_eq!(next_level(from, &at(threshold)), from, "{from:?} at");
            assert_eq!(
                next_level(from, &at(threshold * 1.001)),
                to,
                "{from:?} above"
            );
            assert_eq!(next_level(to, &at(threshold)), to, "{to:?} at");
            assert_eq!(next_level(to, &at(threshold * 0.9)), to, "{to:?} at 90%");
            assert_eq!(
                next_level(to, &at(threshold * 0.899)),
                from,
                "{to:?} below 90%"
            );
            assert_eq!(next_level(from, &at(threshold * 0.9)), from);
        }
    }

    /// Once a level is reached, a measure that wanders anywhere inside the
    /// band between 90% and 100% of its threshold never changes it.
    #[test]
    fn no_flicker_inside_the_band() {
        let mut level = ZoomLevel::Modules;
        let at = |v: f64| {
            probe_with(|p| {
                p.centre_district_px = 1e9;
                p.median_building_px = v;
            })
        };
        level = next_level(level, &at(28.5));
        assert_eq!(level, ZoomLevel::Files);
        for i in 0..1000 {
            // 25.2 to 28.0 px: 90% to 100% of the 28 px threshold.
            let v = 26.6 + 1.4 * (f64::from(i) * 0.37).sin();
            level = next_level(level, &at(v));
            assert_eq!(level, ZoomLevel::Files, "{i}: {v}");
        }
        let mut level = ZoomLevel::Modules;
        for i in 0..1000 {
            let v = 26.6 + 1.4 * (f64::from(i) * 0.37).sin();
            level = next_level(level, &at(v));
            assert_eq!(level, ZoomLevel::Modules, "{i}: {v}");
        }
    }

    #[test]
    fn moves_one_level_per_call_and_prefers_coarser() {
        let huge = probe_with(|p| {
            p.centre_district_px = 1e9;
            p.median_building_px = 1e9;
            p.centre_building_px = 1e9;
            p.centre_facade_px = 1e9;
        });
        let mut l = ZoomLevel::Systems;
        for want in &ZoomLevel::ALL[1..] {
            l = next_level(l, &huge);
            assert_eq!(l, *want);
        }
        assert_eq!(next_level(ZoomLevel::Code, &huge), ZoomLevel::Code);
        let zero = probe_with(|_| {});
        assert_eq!(next_level(ZoomLevel::Code, &zero), ZoomLevel::Symbols);
        assert_eq!(next_level(ZoomLevel::Systems, &zero), ZoomLevel::Systems);
        // At Modules: the district rule wants out, the median rule wants in.
        let both = probe_with(|p| p.median_building_px = 1e9);
        assert_eq!(next_level(ZoomLevel::Modules, &both), ZoomLevel::Systems);
        let nan = probe_with(|p| p.centre_district_px = f64::NAN);
        assert_eq!(next_level(ZoomLevel::Modules, &nan), ZoomLevel::Modules);
        assert_eq!(next_level(ZoomLevel::Systems, &nan), ZoomLevel::Systems);
    }

    /// A level stays in force for the minimum stay, then the state settles
    /// to the measures in one update, however many levels away; never
    /// coarser than the floor.
    #[test]
    fn state_keeps_a_level_for_the_minimum_stay() {
        let huge = probe_with(|p| {
            p.centre_district_px = 1e9;
            p.median_building_px = 1e9;
            p.centre_building_px = 1e9;
            p.centre_facade_px = 1e9;
        });
        let zero = probe_with(|_| {});
        let mut s = ZoomState::new(ZoomLevel::Systems);
        assert_eq!(s.update(&huge, 0.0, 200.0), ZoomLevel::Code);
        assert_eq!(s.update(&zero, 16.0, 200.0), ZoomLevel::Code);
        assert_eq!(s.update(&zero, 199.9, 200.0), ZoomLevel::Code);
        assert_eq!(s.update(&zero, 200.0, 200.0), ZoomLevel::Systems);
        assert_eq!(s.update(&huge, 300.0, 200.0), ZoomLevel::Systems);
        assert_eq!(s.update(&huge, 400.0, 200.0), ZoomLevel::Code);
        // No stay: every update may switch.
        assert_eq!(s.update(&zero, 401.0, 0.0), ZoomLevel::Systems);
        // The floor holds, and a raised floor lifts the level.
        let mut f = ZoomState::new(ZoomLevel::Files);
        assert_eq!(f.update(&zero, 0.0, 200.0), ZoomLevel::Files);
        f.set_floor(ZoomLevel::Symbols);
        assert_eq!(f.level(), ZoomLevel::Symbols);
        f.set_floor(ZoomLevel::Systems);
        assert_eq!(f.update(&zero, 1000.0, 200.0), ZoomLevel::Systems);
    }

    #[test]
    fn small_projects_skip_levels() {
        assert_eq!(opening_level(1), ZoomLevel::Symbols);
        assert_eq!(opening_level(29), ZoomLevel::Files);
        assert_eq!(opening_level(2), ZoomLevel::Files);
        assert_eq!(opening_level(0), ZoomLevel::Files);
        assert_eq!(opening_level(30), ZoomLevel::Systems);
        assert_eq!(opening_level(1_000_000), ZoomLevel::Systems);
    }

    #[test]
    fn content_follows_the_table() {
        use LabelClass as L;
        let c = |l: ZoomLevel| l.content();
        let labels = |l: ZoomLevel| c(l).label_classes.iter().collect::<Vec<_>>();
        assert_eq!(labels(ZoomLevel::Systems), [L::DistrictNames, L::Landmarks]);
        assert_eq!(labels(ZoomLevel::Modules), [L::ModuleNames]);
        assert_eq!(labels(ZoomLevel::Files), [L::FileNames]);
        assert_eq!(labels(ZoomLevel::Symbols), [L::SymbolNames]);
        assert_eq!(labels(ZoomLevel::Code), [L::LineNumbers]);
        for l in ZoomLevel::ALL {
            assert_eq!(c(l).floors, l >= ZoomLevel::Symbols, "{l:?}");
            assert_eq!(c(l).signatures, l == ZoomLevel::Code, "{l:?}");
        }
        let names: Vec<_> = ZoomLevel::ALL.iter().map(|l| l.to_string()).collect();
        assert_eq!(names, ["Systems", "Modules", "Files", "Symbols", "Code"]);
        assert_eq!(ZoomLevel::Code.number(), 5);
    }
}
