//! Per-frame selection: which tiles to draw at which level of detail, under
//! hard caps on instances and draw calls (SDD 18.5, 19; decision 0004).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use atlas_layout::Span;

use crate::data::{Rep, SceneData};
use crate::input::{SHAPE_COUNT, Shape};
use crate::view::{View, Visibility};

/// Hard per-frame limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    /// Buildings plus merged blocks (decision 0004). Plates and ground do
    /// not count.
    pub instances: u32,
    /// Every draw call, ground and plates included. Below
    /// `RESERVED_DRAWS + 1` nothing but the ground is drawn, and the ground's
    /// one draw is still counted.
    pub draw_calls: u32,
}

impl Default for Caps {
    /// SDD 19: 4,000 building instances and 200 draw calls per frame.
    fn default() -> Self {
        Caps {
            instances: 4_000,
            draw_calls: 200,
        }
    }
}

/// Draw calls kept back for the ground, the district plates and the module
/// plates. A city with regions keeps back one more, for its region plates.
pub const RESERVED_DRAWS: u32 = 3;

/// When a tile asks for more detail. This is the per-tile level of detail
/// that keeps the caps; the zoom level ([`crate::ZoomLevel`]) is separate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodParams {
    /// Pixels per cell at which merged region blocks give way to district
    /// blocks. A typical district is 100 to 300 cells wide.
    pub district_px_per_cell: f64,
    /// Pixels per cell at which merged district blocks give way to module
    /// blocks. A typical module is 15 to 25 cells wide.
    pub module_px_per_cell: f64,
    /// Pixels per cell at which module blocks give way to buildings. A
    /// typical building is 2 to 4 cells wide.
    pub building_px_per_cell: f64,
    /// Hysteresis band: a level reached in the previous frame is kept until
    /// the scale falls this fraction below its threshold, and tiles refined
    /// in the previous frame get this much extra priority when the caps
    /// bind. SDD 4.2 uses 10%.
    pub hysteresis: f64,
    /// Zoom level ([`crate::probe`]): "the building nearest the centre" is
    /// measured as the median of this many buildings nearest the centre.
    /// 1 is the SDD's rule; a candidate against flicker awaits Jon.
    pub centre_k: usize,
    /// Zoom level: the median building in view counts only buildings no
    /// farther from the eye than this multiple of the eye-to-centre
    /// distance. `None` is the SDD's "in view".
    pub median_reach: Option<f64>,
    /// Zoom level ([`crate::ZoomState`]): no level change within this many
    /// milliseconds of the last one. 0 is the SDD's rule.
    pub min_dwell_ms: f64,
}

impl LodParams {
    /// Candidate A against street-level flicker: the median of the 96
    /// buildings nearest the centre, and the median within twice the centre
    /// distance. Not the SDD's rule; awaiting Jon.
    #[must_use]
    pub fn neighbourhood() -> LodParams {
        LodParams {
            centre_k: 96,
            median_reach: Some(2.0),
            ..LodParams::default()
        }
    }

    /// Candidate B against street-level flicker: the SDD's measures, and no
    /// level change within 200 ms of the last one. Not the SDD's rule;
    /// awaiting Jon.
    #[must_use]
    pub fn dwell() -> LodParams {
        LodParams {
            min_dwell_ms: 200.0,
            ..LodParams::default()
        }
    }
}

impl Default for LodParams {
    fn default() -> Self {
        LodParams {
            district_px_per_cell: 0.125,
            module_px_per_cell: 1.0,
            building_px_per_cell: 6.0,
            hysteresis: 0.1,
            centre_k: 1,
            median_reach: None,
            min_dwell_ms: 0.0,
        }
    }
}

/// What a batch draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BatchKind {
    /// A range of one shape's array in [`SceneData::buildings`].
    Buildings(Shape),
    /// A range of [`SceneData::module_blocks`].
    ModuleBlocks,
    /// A range of [`SceneData::district_blocks`].
    DistrictBlocks,
    /// A range of [`SceneData::region_blocks`].
    RegionBlocks,
    /// A range of [`SceneData::region_plates`].
    RegionPlates,
    /// A range of [`SceneData::district_plates`].
    DistrictPlates,
    /// A range of [`SceneData::module_plates`].
    ModulePlates,
}

/// One draw: a contiguous range of one array, positioned at `origin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneBatch {
    pub kind: BatchKind,
    /// World position (cells) that the instances' local positions are
    /// relative to.
    pub origin: [f64; 3],
    pub range: Span,
}

/// Counts for the frame meter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectionStats {
    /// Buildings plus merged blocks: what the instance cap limits.
    pub instances: u32,
    pub buildings: u32,
    pub module_blocks: u32,
    pub district_blocks: u32,
    pub region_blocks: u32,
    /// Plates drawn; not counted as instances.
    pub plate_instances: u32,
    /// Every draw this selection asks for: ground, plates, batches.
    pub draw_calls: u32,
    /// Building draws of each shape, by [`Shape::index`].
    pub draws_by_shape: [u32; SHAPE_COUNT],
    /// Tiles drawn (before merging into batches).
    pub tiles: u32,
    /// Tiles examined.
    pub visited: u32,
    /// True when a cap stopped some refinement.
    pub capped: bool,
}

/// No level recorded for a tile in [`Selection::levels`].
const NONE: u8 = u8::MAX;

/// The result of [`select`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    /// Building and merged-block draws.
    pub batches: Vec<SceneBatch>,
    /// Plate draws: all region plates (when the city has regions), all
    /// district plates, then runs of module plates. The ground is one more
    /// draw, always.
    pub plates: Vec<SceneBatch>,
    /// The tiles drawn and their level, in node order.
    pub cut: Vec<(u32, Rep)>,
    pub stats: SelectionStats,
    /// Per tile, the finest level drawn at or below it this frame, or
    /// [`u8::MAX`]. Fed back as `previous` for hysteresis.
    levels: Vec<u8>,
    /// Per tile, the coarsest level drawn at or below it, or [`u8::MAX`].
    coarsest: Vec<u8>,
}

impl Selection {
    /// The finest level drawn at or below tile `node`, if any.
    #[must_use]
    pub fn level(&self, node: u32) -> Option<Rep> {
        let l = self.levels.get(node as usize).copied()?;
        Rep::ALL.get(usize::from(l)).copied()
    }
}

/// Orders tiles by priority, then by index for determinism.
type Queue = BinaryHeap<(u64, Reverse<u32>)>;

/// The building draws of the tiles drawn at building level, counted
/// exactly: per shape, a tile's non-empty range joins the range that ends
/// where it starts if both share an anchor, as [`finish`] merges them.
/// Draws are ranges minus joins.
#[derive(Default)]
struct Runs {
    /// Per shape: start of each range drawn, to its anchor.
    by_start: [BTreeMap<u32, u32>; SHAPE_COUNT],
    /// Per shape: end of each range drawn, to its anchor.
    by_end: [BTreeMap<u32, u32>; SHAPE_COUNT],
    ranges: u32,
    joins: u32,
}

impl Runs {
    fn draws(&self) -> u32 {
        self.ranges - self.joins
    }

    /// Adds every non-empty shape range of tile `node`.
    fn add(&mut self, scene: &SceneData, node: u32) {
        let anchor = scene.nodes[node as usize].anchor;
        for (s, r) in scene.nodes[node as usize].building_spans.iter().enumerate() {
            if r.is_empty() {
                continue;
            }
            self.ranges += 1;
            self.joins += u32::from(self.by_end[s].get(&r.start) == Some(&anchor));
            self.joins += u32::from(self.by_start[s].get(&r.end) == Some(&anchor));
            self.by_start[s].insert(r.start, anchor);
            self.by_end[s].insert(r.end, anchor);
        }
    }

    /// Removes what [`Runs::add`] added for tile `node`.
    fn remove(&mut self, scene: &SceneData, node: u32) {
        let anchor = scene.nodes[node as usize].anchor;
        for (s, r) in scene.nodes[node as usize].building_spans.iter().enumerate() {
            if r.is_empty() {
                continue;
            }
            self.by_start[s].remove(&r.start);
            self.by_end[s].remove(&r.end);
            self.ranges -= 1;
            self.joins -= u32::from(self.by_end[s].get(&r.start) == Some(&anchor));
            self.joins -= u32::from(self.by_start[s].get(&r.end) == Some(&anchor));
        }
    }
}

/// Draws of the cut so far: one per tile drawn as merged blocks, and the
/// exact merged building draws.
struct Draws {
    block_tiles: u32,
    runs: Runs,
}

impl Draws {
    fn total(&self) -> u32 {
        self.block_tiles + self.runs.draws()
    }

    fn add(&mut self, scene: &SceneData, node: u32, rep: Rep) {
        if rep == Rep::Buildings {
            self.runs.add(scene, node);
        } else {
            self.block_tiles += 1;
        }
    }

    fn remove(&mut self, scene: &SceneData, node: u32, rep: Rep) {
        if rep == Rep::Buildings {
            self.runs.remove(scene, node);
        } else {
            self.block_tiles -= 1;
        }
    }
}

struct Ctx<'a> {
    scene: &'a SceneData,
    view: &'a View,
    lod: &'a LodParams,
    prev: Option<&'a Selection>,
}

impl Ctx<'_> {
    fn prev_level(&self, node: u32) -> u8 {
        self.prev
            .and_then(|p| p.levels.get(node as usize).copied())
            .unwrap_or(NONE)
    }

    fn prev_coarsest(&self, node: u32) -> u8 {
        self.prev
            .and_then(|p| p.coarsest.get(node as usize).copied())
            .unwrap_or(NONE)
    }

    /// Finest level wanted at scale `px` (pixels per cell), with hysteresis
    /// against the previous frame's level at this tile.
    fn wanted(&self, px: f64, prev: u8) -> Rep {
        let keep = 1.0 - self.lod.hysteresis;
        let t = |rep: Rep, threshold: f64| {
            if prev != NONE && prev >= rep as u8 {
                threshold * keep
            } else {
                threshold
            }
        };
        if px >= t(Rep::Buildings, self.lod.building_px_per_cell) {
            Rep::Buildings
        } else if px >= t(Rep::Modules, self.lod.module_px_per_cell) {
            Rep::Modules
        } else if px >= t(Rep::Districts, self.lod.district_px_per_cell) {
            Rep::Districts
        } else {
            Rep::Regions
        }
    }

    /// Priority of a tile: its size on screen at its nearest point, raised
    /// by the hysteresis factor if it was refined last frame.
    fn priority(&self, node: u32, rep: Rep) -> u64 {
        let b = &self.scene.nodes[node as usize].bounds;
        let (near, _) = self.view.distance_range(b);
        let side = f64::from(self.scene.tree.nodes[node as usize].rect.w);
        let mut p = side * self.view.px_per_cell(near);
        let prev = self.prev_level(node);
        if prev != NONE && prev > rep as u8 {
            p *= 1.0 + self.lod.hysteresis;
        }
        // Positive finite floats order like their bit patterns.
        if p.is_finite() && p > 0.0 {
            p.to_bits()
        } else if p > 0.0 {
            f64::MAX.to_bits()
        } else {
            0
        }
    }
}

/// Picks the tiles to draw and their level of detail for one frame.
///
/// Starts from merged region blocks of the whole visible city (district
/// blocks when the city has no regions) and refines
/// the tile that is largest on screen first: a tile that wants more detail
/// everywhere moves one level finer, one that wants it only in part splits
/// into its visible children, and a partly visible tile at module level or
/// finer splits to drop what is out of view. A step is taken only if both
/// caps still hold afterwards; otherwise the coarser form stays. A tile at
/// building level costs one draw per shape it holds, except where its range
/// of a shape joins a neighbour's into one draw; merged block tiles cost one
/// draw each. Pure and deterministic: the same inputs give the same
/// selection.
///
/// `previous` is the last frame's selection, for hysteresis.
///
/// Limit: the coarsest form is one merged block per region part (district
/// part without regions), so if those alone exceed `caps.instances`,
/// nothing but the ground is drawn and `stats.capped` is set. The 1,000,000
/// building synthetic city has 206 districts and no regions.
#[must_use]
pub fn select(
    scene: &SceneData,
    view: &View,
    caps: Caps,
    lod: &LodParams,
    previous: Option<&Selection>,
) -> Selection {
    let ctx = Ctx {
        scene,
        view,
        lod,
        prev: previous,
    };
    let tree = &scene.tree;
    let n_nodes = tree.nodes.len();
    // Level of each tile in the cut, or NONE.
    let mut rep_of: Vec<u8> = vec![NONE; n_nodes];
    let mut stats = SelectionStats::default();
    let reserved = RESERVED_DRAWS + u32::from(scene.has_regions());
    let draw_budget = caps.draw_calls.saturating_sub(reserved);

    let count = |node: u32, rep: Rep| scene.span(node, rep).len();
    let mut instances: u32 = 0;
    let mut tiles: u32 = 0;
    let mut draws = Draws {
        block_tiles: 0,
        runs: Runs::default(),
    };
    let mut queue: Queue = BinaryHeap::new();

    let root_vis = view.classify(&scene.nodes[0].bounds);
    stats.visited = 1;
    let start = scene.coarsest_rep();
    if root_vis != Visibility::Outside {
        let c = count(0, start);
        if c <= caps.instances && draw_budget >= 1 {
            rep_of[0] = start as u8;
            instances = c;
            tiles = 1;
            draws.add(scene, 0, start);
            queue.push((ctx.priority(0, start), Reverse(0)));
        } else {
            stats.capped = true;
        }
    }

    let mut kids: Vec<u32> = Vec::with_capacity(4);
    while let Some((_, Reverse(node))) = queue.pop() {
        let rep = Rep::ALL[usize::from(rep_of[node as usize])];
        let tn = &tree.nodes[node as usize];
        let sn = &scene.nodes[node as usize];
        let (near, far) = view.distance_range(&sn.bounds);
        let prev = ctx.prev_level(node);
        let want_near = ctx.wanted(view.px_per_cell(near), prev);
        // Moving the whole tile finer keeps the hysteresis bonus only if all
        // of it was at least that fine last frame.
        let want_far = ctx.wanted(view.px_per_cell(far), ctx.prev_coarsest(node));
        let vis = view.classify(&sn.bounds);

        enum Step {
            Finer(Rep),
            Split,
        }
        let finer = rep.finer().filter(|&f| scene.allows(node, f));
        let step = if want_near > rep {
            match finer {
                Some(f) if tn.is_leaf() || want_far > rep => Some(Step::Finer(f)),
                _ if !tn.is_leaf() => Some(Step::Split),
                _ => None,
            }
        } else if !tn.is_leaf() && vis == Visibility::Partial && rep >= Rep::Modules {
            Some(Step::Split)
        } else {
            None
        };

        // A tile that cannot afford the finer level as a whole splits, so
        // its nearer children can still get it.
        let mut split = matches!(step, Some(Step::Split));
        if let Some(Step::Finer(f)) = step {
            let after = instances - count(node, rep) + count(node, f);
            draws.remove(scene, node, rep);
            draws.add(scene, node, f);
            if after <= caps.instances && draws.total() <= draw_budget {
                instances = after;
                rep_of[node as usize] = f as u8;
                queue.push((ctx.priority(node, f), Reverse(node)));
            } else {
                draws.remove(scene, node, f);
                draws.add(scene, node, rep);
                if tn.is_leaf() {
                    stats.capped = true;
                } else {
                    split = true;
                }
            }
        }
        if split {
            kids.clear();
            let mut added = 0u32;
            for c in tn.children().start..tn.children().end {
                stats.visited += 1;
                if view.classify(&scene.nodes[c as usize].bounds) != Visibility::Outside {
                    kids.push(c);
                    added += count(c, rep);
                }
            }
            let after = instances - count(node, rep) + added;
            let after_tiles = tiles - 1 + kids.len() as u32;
            draws.remove(scene, node, rep);
            for &c in &kids {
                draws.add(scene, c, rep);
            }
            if after <= caps.instances && draws.total() <= draw_budget {
                instances = after;
                tiles = after_tiles;
                rep_of[node as usize] = NONE;
                for &c in &kids {
                    rep_of[c as usize] = rep as u8;
                    queue.push((ctx.priority(c, rep), Reverse(c)));
                }
            } else {
                for &c in &kids {
                    draws.remove(scene, c, rep);
                }
                draws.add(scene, node, rep);
                stats.capped = true;
            }
        }
    }

    let planned = draws.runs.draws();
    let sel = finish(scene, caps, rep_of, instances, tiles, stats);
    debug_assert_eq!(
        sel.stats.draws_by_shape.iter().sum::<u32>(),
        planned,
        "building draws counted exactly"
    );
    debug_assert!(sel.batches.len() as u32 <= draws.total());
    sel
}

/// Turns the cut into merged batches, plates and the level map.
fn finish(
    scene: &SceneData,
    caps: Caps,
    rep_of: Vec<u8>,
    instances: u32,
    tiles: u32,
    mut stats: SelectionStats,
) -> Selection {
    let tree = &scene.tree;
    let mut cut: Vec<(u32, Rep)> = Vec::with_capacity(tiles as usize);
    for (i, &r) in rep_of.iter().enumerate() {
        if r != NONE {
            cut.push((i as u32, Rep::ALL[r as usize]));
        }
    }

    // Batches: per shape array and per block level, sort ranges by start,
    // merge touching ranges that share an anchor.
    let mut batches = Vec::new();
    let kinds = Shape::ALL.map(BatchKind::Buildings).into_iter().chain([
        BatchKind::ModuleBlocks,
        BatchKind::DistrictBlocks,
        BatchKind::RegionBlocks,
    ]);
    for kind in kinds {
        let (rep, range): (Rep, &dyn Fn(u32) -> Span) = match kind {
            BatchKind::Buildings(shape) => (Rep::Buildings, &move |n| scene.shape_span(n, shape)),
            BatchKind::ModuleBlocks => (Rep::Modules, &|n| scene.span(n, Rep::Modules)),
            BatchKind::RegionBlocks => (Rep::Regions, &|n| scene.span(n, Rep::Regions)),
            _ => (Rep::Districts, &|n| scene.span(n, Rep::Districts)),
        };
        let mut runs: Vec<(Span, u32)> = cut
            .iter()
            .filter(|c| c.1 == rep)
            .map(|&(n, _)| (range(n), scene.nodes[n as usize].anchor))
            .filter(|(s, _)| !s.is_empty())
            .collect();
        runs.sort_unstable_by_key(|(s, _)| s.start);
        let mut current: Option<(Span, u32)> = None;
        for (s, anchor) in runs {
            match &mut current {
                Some((cs, ca)) if *ca == anchor && cs.end == s.start => cs.end = s.end,
                _ => {
                    if let Some((cs, ca)) = current.take() {
                        batches.push(batch(scene, kind, cs, ca));
                    }
                    current = Some((s, anchor));
                }
            }
        }
        if let Some((cs, ca)) = current {
            batches.push(batch(scene, kind, cs, ca));
        }
    }

    // Plates: every district plate in one draw. Module plates for the
    // modules that have buildings in a tile drawn at building level (module
    // blocks already cover their own ground), as runs of the Morton-ordered
    // plate array. The runs use the draws left over after the batches, at
    // least the one reserved; when there are too many, the smallest gaps
    // between runs are filled in.
    let mut plates = Vec::new();
    if !cut.is_empty() && !scene.region_plates.is_empty() {
        plates.push(SceneBatch {
            kind: BatchKind::RegionPlates,
            origin: [0.0; 3],
            range: Span::new(0, scene.region_plates.len() as u32),
        });
    }
    if !cut.is_empty() && !scene.district_plates.is_empty() {
        plates.push(SceneBatch {
            kind: BatchKind::DistrictPlates,
            origin: [0.0; 3],
            range: Span::new(0, scene.district_plates.len() as u32),
        });
    }
    let mut wanted: Vec<u32> = Vec::new();
    for &(n, r) in &cut {
        if r == Rep::Buildings {
            let blocks = scene.nodes[n as usize].module_blocks;
            wanted.extend_from_slice(&scene.module_block_plates[blocks.range()]);
        }
    }
    wanted.sort_unstable();
    wanted.dedup();
    let mut runs: Vec<Span> = Vec::new();
    for &p in &wanted {
        match runs.last_mut() {
            Some(r) if r.end == p => r.end = p + 1,
            _ => runs.push(Span::new(p, p + 1)),
        }
    }
    let used = 1 + plates.len() as u32 + batches.len() as u32;
    let room = caps.draw_calls.saturating_sub(used).max(1) as usize;
    if runs.len() > room {
        // Keep the `room - 1` widest gaps open; fill in the rest.
        let mut gaps: Vec<(u32, usize)> = runs
            .windows(2)
            .enumerate()
            .map(|(i, w)| (w[1].start - w[0].end, i))
            .collect();
        gaps.sort_unstable_by_key(|&(g, i)| (std::cmp::Reverse(g), i));
        let mut open: Vec<usize> = gaps[..room - 1].iter().map(|&(_, i)| i).collect();
        open.sort_unstable();
        let mut merged = Vec::with_capacity(room);
        let mut start = 0;
        for &i in &open {
            merged.push(Span::new(runs[start].start, runs[i].end));
            start = i + 1;
        }
        merged.push(Span::new(runs[start].start, runs[runs.len() - 1].end));
        runs = merged;
    }
    for range in runs {
        plates.push(SceneBatch {
            kind: BatchKind::ModulePlates,
            origin: [0.0; 3],
            range,
        });
    }

    // Finest level at or below each tile: walk the cut, then raise ancestors.
    let mut levels = vec![NONE; tree.nodes.len()];
    for &(n, r) in &cut {
        let mut i = n;
        let r = r as u8;
        loop {
            let l = &mut levels[i as usize];
            if *l != NONE && *l >= r {
                break;
            }
            *l = r;
            let p = tree.nodes[i as usize].parent;
            if p == atlas_layout::NO_NODE {
                break;
            }
            i = p;
        }
    }
    // Tiles under a drawn tile take its level: they were shown at it.
    // Parents come before children in node order.
    let mut cover = rep_of.clone();
    for i in 1..tree.nodes.len() {
        if cover[i] == NONE {
            cover[i] = cover[tree.nodes[i].parent as usize];
        }
        if levels[i] == NONE {
            levels[i] = cover[i];
        }
    }
    // Coarsest level at or below each tile: children before parents.
    let mut coarsest = cover;
    for i in (1..tree.nodes.len()).rev() {
        let c = coarsest[i];
        if c != NONE {
            let p = &mut coarsest[tree.nodes[i].parent as usize];
            if *p == NONE || c < *p {
                *p = c;
            }
        }
    }

    for &(n, r) in &cut {
        let c = scene.span(n, r).len();
        match r {
            Rep::Buildings => stats.buildings += c,
            Rep::Modules => stats.module_blocks += c,
            Rep::Districts => stats.district_blocks += c,
            Rep::Regions => stats.region_blocks += c,
        }
    }
    debug_assert_eq!(
        stats.buildings + stats.module_blocks + stats.district_blocks + stats.region_blocks,
        instances
    );
    for b in &batches {
        if let BatchKind::Buildings(shape) = b.kind {
            stats.draws_by_shape[shape.index()] += 1;
        }
    }
    stats.instances = instances;
    stats.tiles = tiles;
    stats.plate_instances = plates.iter().map(|p| p.range.len()).sum();
    stats.draw_calls = 1 + plates.len() as u32 + batches.len() as u32;

    Selection {
        batches,
        plates,
        cut,
        stats,
        levels,
        coarsest,
    }
}

fn batch(scene: &SceneData, kind: BatchKind, range: Span, anchor: u32) -> SceneBatch {
    SceneBatch {
        kind,
        origin: scene.anchor_origin(anchor),
        range,
    }
}
