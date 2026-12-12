//! Per-frame selection: which tiles to draw at which level of detail, under
//! hard caps on instances and draw calls (SDD 18.5, 19; decision 0004).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use crate::fade::{self, Fade, Held};

use atlas_layout::Span;

use crate::data::{Rep, SceneData, TOP_CHUNK};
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

/// The share of the caps the steady scene leaves free so that changes of
/// level of detail can cross-fade (decision 0035). A fade draws the old
/// and the new form of a tile together; with the steady scene at the caps,
/// most changes would cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FadeReserve {
    /// Instances (buildings plus merged blocks) kept free.
    pub instances: u32,
    /// Draw calls kept free.
    pub draw_calls: u32,
}

impl FadeReserve {
    /// Nothing kept free: the steady scene uses the whole caps.
    pub const NONE: FadeReserve = FadeReserve {
        instances: 0,
        draw_calls: 0,
    };
}

/// The fade reserve in force (decision 0035): 600 instances, the most the
/// decision allows (15% of the 4,000 cap), and no draw calls (on the
/// scripted fly-over at 1,000,000 buildings no change cut for want of a
/// draw call). Measured there with [`FADE_WAIT_MS`], the popped share is
/// about 0.24 in 3D and 0.36 in 2D, against 0.91 and 0.95 with no reserve
/// and no wait (0.48 and 0.66 with this reserve and no wait). The 2D share
/// stays above the 0.25 aimed for: reported to the orchestrator with the
/// curve, which approved this reserve and the wait (#278). Curve:
/// `cargo test --release -p atlas-scene --test fade fade_reserve_curve --
/// --ignored --nocapture`.
pub const FADE_RESERVE: FadeReserve = FadeReserve {
    instances: 600,
    draw_calls: 0,
};

/// How long a change waits for room to fade before it cuts, ms
/// ([`LodParams::fade_wait_ms`]).
pub const FADE_WAIT_MS: f64 = 200.0;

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
    /// Zoom level ([`crate::ZoomState`]): a level stays in force at least
    /// this many milliseconds before the next switch (SDD 4.2, decision
    /// 0031: 200 ms, the length of the cross-fade).
    pub min_dwell_ms: f64,
    /// Length of the cross-fade when a tile changes level of detail
    /// (SDD 4.2: 200 ms). 0 makes every change a cut (reduced motion,
    /// SDD 17.4); [`select`] ignores it.
    pub fade_ms: f64,
    /// How long a change of level of detail that has no room to fade under
    /// the caps may wait for room, drawing its old form, before it cuts
    /// (decision 0035). 0 cuts at once.
    pub fade_wait_ms: f64,
    /// What the steady scene leaves free for cross-fades while `fade_ms`
    /// is above 0 ([`FADE_RESERVE`], decision 0035). With fades off the
    /// steady scene uses the whole caps.
    pub fade_reserve: FadeReserve,
}

impl Default for LodParams {
    fn default() -> Self {
        LodParams {
            district_px_per_cell: 0.125,
            module_px_per_cell: 1.0,
            building_px_per_cell: 6.0,
            hysteresis: 0.1,
            min_dwell_ms: 200.0,
            fade_ms: 200.0,
            fade_wait_ms: FADE_WAIT_MS,
            fade_reserve: FADE_RESERVE,
        }
    }
}

/// What a batch draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BatchKind {
    /// A range of one shape's array of a chunk.
    Buildings(Shape),
    /// A range of the merged module blocks of a chunk or of the top.
    ModuleBlocks,
    /// A range of the merged district blocks of a chunk or of the top.
    DistrictBlocks,
    /// A range of the merged region blocks of a chunk or of the top.
    RegionBlocks,
    /// A range of [`SceneData::region_plates`].
    RegionPlates,
    /// A range of [`SceneData::district_plates`].
    DistrictPlates,
    /// A range of [`SceneData::module_plates`].
    ModulePlates,
}

/// Which side of a cross-fade a batch draws, and how far the fade is.
///
/// `t` is the progress of the fade, 0.0 to 1.0. The renderer keeps a pixel
/// of an incoming batch where its ordered-dither threshold is below `t`, and
/// a pixel of an outgoing batch where it is not, so the two forms of a
/// fading tile share the pixels between them without blending.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BatchFade {
    /// Not fading: every pixel drawn.
    #[default]
    Solid,
    /// The new form of a fading tile, shown on a share `t` of its pixels.
    In(f32),
    /// The old form of a fading tile, shown on a share `1 - t`.
    Out(f32),
}

impl BatchFade {
    /// Key that orders and groups batches: two ranges merge into one draw
    /// only with equal keys.
    fn key(self) -> (u8, u32) {
        match self {
            BatchFade::Solid => (0, 0),
            BatchFade::In(t) => (1, t.to_bits()),
            BatchFade::Out(t) => (2, t.to_bits()),
        }
    }
}

/// One draw: a contiguous range of one array, positioned at `origin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneBatch {
    pub kind: BatchKind,
    /// The chunk whose array `range` is in: a [`crate::SceneChunk::key`],
    /// or [`TOP_CHUNK`] for plates and blocks above the anchor depth.
    /// With `kind` it names the [`crate::ArrayId`].
    pub chunk: u32,
    /// World position (cells) that the instances' local positions are
    /// relative to.
    pub origin: [f64; 3],
    pub range: Span,
    /// Cross-fade side; [`BatchFade::Solid`] for every plate.
    pub fade: BatchFade,
}

/// Counts for the frame meter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectionStats {
    /// Buildings plus merged blocks: what the instance cap limits. Includes
    /// the outgoing forms of fading tiles ([`SelectionStats::fade_instances`]).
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
    /// Cross-fades drawn this frame.
    pub fades: u32,
    /// Instances of the outgoing forms of those fades. The other counts
    /// (`buildings`, `module_blocks` ...) are the target cut only.
    pub fade_instances: u32,
    /// Cross-fades that started this frame.
    pub fades_started: u32,
    /// Changes of level of detail that did not fit under the caps with both
    /// forms on screen, so they cut instead of fading: new ones and running
    /// ones cut short.
    pub popped: u32,
    /// Running fades replaced by a change at a larger tile around them
    /// (what was still fading out is cut).
    pub fades_replaced: u32,
    /// Changes waiting for room to fade this frame, their old form drawn
    /// in place of the new ([`Selection::held`]).
    pub held: u32,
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
    /// The tiles drawn solid or fading in, and their level, in tile order.
    /// This is the target of the frame, except under the changes in `held`,
    /// which still draw their old form. The outgoing forms of fading tiles
    /// are in `fades`.
    pub cut: Vec<(u32, Rep)>,
    /// Cross-fades running in this frame, fed back through `previous`
    /// ([`select_faded`]).
    pub fades: Vec<Fade>,
    /// Changes waiting for room to fade: their old form is in `cut` in
    /// place of the target. Fed back through `previous`.
    pub held: Vec<Held>,
    pub stats: SelectionStats,
    /// Per tile, the finest level drawn at or below it this frame, or
    /// [`u8::MAX`]. Fed back as `previous` for hysteresis.
    levels: Vec<u8>,
    /// Per tile, the coarsest level drawn at or below it, or [`u8::MAX`].
    coarsest: Vec<u8>,
}

impl Selection {
    /// A selection with only a cut and fades, over a tree of `nodes` tiles,
    /// for the fade bookkeeping tests.
    #[cfg(test)]
    pub(crate) fn for_test(cut: Vec<(u32, Rep)>, fades: Vec<Fade>, nodes: usize) -> Selection {
        Selection {
            cut,
            fades,
            levels: vec![NONE; nodes],
            coarsest: vec![NONE; nodes],
            ..Selection::default()
        }
    }

    /// Tiles the level map covers: the tile count of the tree selected over.
    pub(crate) fn levels_len(&self) -> usize {
        self.levels.len()
    }

    /// The finest level drawn at or below tile `node`, if any.
    #[must_use]
    pub fn level(&self, node: u32) -> Option<Rep> {
        let l = self.levels.get(node as usize).copied()?;
        Rep::ALL.get(usize::from(l)).copied()
    }
}

/// Orders tiles by priority, then by index (tree order) for determinism.
type Queue = BinaryHeap<(u64, Reverse<u32>)>;

/// The building draws of the tiles drawn at building level, counted
/// exactly: per shape, a tile's non-empty range joins the range that ends
/// where it starts if both share an anchor (and so a chunk), as [`finish`]
/// merges them. Draws are ranges minus joins.
#[derive(Default)]
struct Runs {
    /// Per shape: (anchor, start) of each range drawn.
    by_start: [BTreeSet<(u32, u32)>; SHAPE_COUNT],
    /// Per shape: (anchor, end) of each range drawn.
    by_end: [BTreeSet<(u32, u32)>; SHAPE_COUNT],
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
            self.joins += u32::from(self.by_end[s].contains(&(anchor, r.start)));
            self.joins += u32::from(self.by_start[s].contains(&(anchor, r.end)));
            self.by_start[s].insert((anchor, r.start));
            self.by_end[s].insert((anchor, r.end));
        }
    }

    /// Removes what [`Runs::add`] added for tile `node`.
    fn remove(&mut self, scene: &SceneData, node: u32) {
        let anchor = scene.nodes[node as usize].anchor;
        for (s, r) in scene.nodes[node as usize].building_spans.iter().enumerate() {
            if r.is_empty() {
                continue;
            }
            self.by_start[s].remove(&(anchor, r.start));
            self.by_end[s].remove(&(anchor, r.end));
            self.ranges -= 1;
            self.joins -= u32::from(self.by_end[s].contains(&(anchor, r.start)));
            self.joins -= u32::from(self.by_start[s].contains(&(anchor, r.end)));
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
        let side = f64::from(self.scene.tiles[node as usize].rect.w);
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
/// `previous` is the last frame's selection, for hysteresis. No
/// cross-fades: [`select_faded`] adds them.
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
    let lod = LodParams {
        fade_ms: 0.0,
        ..*lod
    };
    select_faded(scene, view, caps, &lod, previous, 0.0)
}

/// [`select`] with cross-fades (SDD 4.2: "A switch cross-fades over
/// 200 ms"), at clock time `now_ms`.
///
/// The target cut is chosen exactly as [`select`] chooses it, against the
/// caps less `lod.fade_reserve` (decision 0035), so that the reserve is
/// free for fades. Where it
/// differs from the previous frame's target, a fade starts over the
/// largest tile around the change ([`Fade`]): for `lod.fade_ms` both the
/// old and the new form are drawn, as [`BatchFade::Out`] and
/// [`BatchFade::In`] batches. Fades are admitted after the target, running
/// ones first, then those nearest the screen centre (decision 0035), only
/// while the target and the outgoing forms together stay within both caps
/// and the outgoing forms of all fades within the reserve, so that running
/// fades keep their room as the target grows. A new change that does not
/// fit waits, drawing its old form solid in place of the new one
/// ([`Selection::held`]), for at most `lod.fade_wait_ms`, and fades as soon
/// as there is room; one that cannot wait (its old form does not fit
/// either, or it has waited long enough) cuts, and
/// [`SelectionStats::popped`] counts it. The caps therefore hold in every
/// frame, fades and waits included. A fade whose tile flips back runs
/// backwards from where it is. Hysteresis reads the target only, so
/// neither a fade nor a wait keeps a stale level alive.
///
/// With `lod.fade_ms` 0 (reduced motion) or no `previous`, this is
/// [`select`].
#[must_use]
pub fn select_faded(
    scene: &SceneData,
    view: &View,
    caps: Caps,
    lod: &LodParams,
    previous: Option<&Selection>,
    now_ms: f64,
) -> Selection {
    let ctx = Ctx {
        scene,
        view,
        lod,
        prev: previous,
    };
    let grid = &scene.tiles;
    let n_nodes = grid.len();
    // Level of each tile in the cut, or NONE.
    let mut rep_of: Vec<u8> = vec![NONE; n_nodes];
    let mut stats = SelectionStats::default();
    let reserved = RESERVED_DRAWS + u32::from(scene.has_regions());
    let draw_budget = caps.draw_calls.saturating_sub(reserved);
    // The steady scene leaves the fade reserve free; fades may use it.
    let reserve = if lod.fade_ms > 0.0 {
        lod.fade_reserve
    } else {
        FadeReserve::NONE
    };
    let steady = Caps {
        instances: caps.instances.saturating_sub(reserve.instances),
        draw_calls: draw_budget.saturating_sub(reserve.draw_calls),
    };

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
        if c <= steady.instances && steady.draw_calls >= 1 {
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
        let tn = &grid[node as usize];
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
            if after <= steady.instances && draws.total() <= steady.draw_calls {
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
            if after <= steady.instances && draws.total() <= steady.draw_calls {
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
    let target_draws = draws.total();
    let (fades, held) = match previous {
        Some(prev) if lod.fade_ms > 0.0 => fade::plan(
            &fade::Frame {
                scene,
                view,
                prev,
                rep_of: &rep_of,
                now_ms,
                fade_ms: lod.fade_ms,
                wait_ms: lod.fade_wait_ms,
            },
            fade::Budget {
                instances: caps.instances.saturating_sub(instances),
                draws: draw_budget,
                // With no reserve, fades take whatever room is left.
                fading: match reserve.instances {
                    0 => u32::MAX,
                    r => r,
                },
            },
            &mut stats,
        ),
        _ => (Vec::new(), Vec::new()),
    };
    // Changes held back draw their old form in place of the new.
    let mut drawn = None;
    if !held.is_empty() {
        let mut d = rep_of.clone();
        for h in &held {
            for &(n, r) in &h.new {
                d[n as usize] = NONE;
                instances -= count(n, r);
                tiles -= 1;
            }
            for &(n, r) in &h.old {
                d[n as usize] = r as u8;
                instances += count(n, r);
                tiles += 1;
            }
        }
        drawn = Some(d);
    }
    let changed = !fades.is_empty() || !held.is_empty();
    let sel = finish(
        scene,
        caps,
        (rep_of, drawn),
        instances,
        tiles,
        stats,
        (fades, held),
        (now_ms, lod.fade_ms),
    );
    debug_assert!(
        changed || sel.stats.draws_by_shape.iter().sum::<u32>() == planned,
        "building draws counted exactly"
    );
    debug_assert!(!changed || sel.batches.len() as u32 <= draw_budget);
    debug_assert!(sel.batches.len() as u32 <= target_draws.max(draw_budget));
    sel
}

/// Turns the cut and the fades into merged batches, plates and the level
/// map. `levels` is the target's level per tile and, when changes are held
/// back, the level drawn per tile; `instances` and `tiles` count what is
/// drawn solid or fading in. `clock` is `(now_ms, fade_ms)`.
#[allow(clippy::too_many_arguments)]
fn finish(
    scene: &SceneData,
    caps: Caps,
    levels: (Vec<u8>, Option<Vec<u8>>),
    instances: u32,
    tiles: u32,
    mut stats: SelectionStats,
    (fades, held): (Vec<Fade>, Vec<Held>),
    clock: (f64, f64),
) -> Selection {
    let grid = &scene.tiles;
    let (rep_of, drawn) = levels;
    let cut_of = |rep_of: &[u8]| {
        let mut cut: Vec<(u32, Rep)> = Vec::with_capacity(tiles as usize);
        for (i, &r) in rep_of.iter().enumerate() {
            if r != NONE {
                cut.push((i as u32, Rep::ALL[r as usize]));
            }
        }
        cut
    };
    // Hysteresis reads the target; what is drawn may hold old forms.
    let target = cut_of(&rep_of);
    let cut = drawn.as_deref().map_or_else(|| target.clone(), cut_of);

    // What is drawn: the cut, its tiles under a fade marked incoming, and
    // the outgoing forms of the fades.
    let mut fade_in: BTreeMap<u32, BatchFade> = BTreeMap::new();
    let mut items: Vec<(u32, Rep, BatchFade)> = Vec::with_capacity(cut.len());
    let mut fade_instances = 0;
    for f in &fades {
        let t = f.progress(clock.0, clock.1) as f32;
        for &(n, _) in &f.inc {
            fade_in.insert(n, BatchFade::In(t));
        }
        for &(n, r) in &f.out {
            items.push((n, r, BatchFade::Out(t)));
            fade_instances += scene.span(n, r).len();
        }
    }
    for &(n, r) in &cut {
        let fade = fade_in.get(&n).copied().unwrap_or_default();
        items.push((n, r, fade));
    }

    // Batches: per shape array and per block level, sort ranges by fade,
    // anchor and start, merge touching ranges that share a fade and an
    // anchor (ranges are chunk-local, and one anchor is one chunk).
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
        let mut runs: Vec<(Span, u32, BatchFade)> = items
            .iter()
            .filter(|c| c.1 == rep)
            .map(|&(n, _, f)| (range(n), scene.nodes[n as usize].anchor, f))
            .filter(|(s, _, _)| !s.is_empty())
            .collect();
        runs.sort_unstable_by_key(|(s, a, f)| (f.key(), *a, s.start));
        let mut current: Option<(Span, u32, BatchFade)> = None;
        for (s, anchor, fade) in runs {
            match &mut current {
                Some((cs, ca, cf)) if *ca == anchor && cs.end == s.start && *cf == fade => {
                    cs.end = s.end;
                }
                _ => {
                    if let Some((cs, ca, cf)) = current.take() {
                        batches.push(batch(scene, kind, cs, ca, cf));
                    }
                    current = Some((s, anchor, fade));
                }
            }
        }
        if let Some((cs, ca, cf)) = current {
            batches.push(batch(scene, kind, cs, ca, cf));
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
            chunk: TOP_CHUNK,
            origin: [0.0; 3],
            range: Span::new(0, scene.region_plates.len() as u32),
            fade: BatchFade::Solid,
        });
    }
    if !cut.is_empty() && !scene.district_plates.is_empty() {
        plates.push(SceneBatch {
            kind: BatchKind::DistrictPlates,
            chunk: TOP_CHUNK,
            origin: [0.0; 3],
            range: Span::new(0, scene.district_plates.len() as u32),
            fade: BatchFade::Solid,
        });
    }
    let mut wanted: Vec<u32> = Vec::new();
    for &(n, r, _) in &items {
        if r == Rep::Buildings {
            wanted.extend(
                scene
                    .module_block_modules(n)
                    .iter()
                    .map(|&m| scene.plate_of[m as usize]),
            );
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
            chunk: TOP_CHUNK,
            origin: [0.0; 3],
            range,
            fade: BatchFade::Solid,
        });
    }

    // Finest level at or below each tile: walk the target, then raise
    // ancestors.
    let mut levels = vec![NONE; grid.len()];
    for &(n, r) in &target {
        let mut i = n;
        let r = r as u8;
        loop {
            let l = &mut levels[i as usize];
            if *l != NONE && *l >= r {
                break;
            }
            *l = r;
            let p = grid[i as usize].parent;
            if p == atlas_layout::NO_NODE {
                break;
            }
            i = p;
        }
    }
    // Tiles under a drawn tile take its level: they were shown at it.
    // Parents come before children in node order.
    let mut cover = rep_of.clone();
    for i in 1..grid.len() {
        if cover[i] == NONE {
            cover[i] = cover[grid[i].parent as usize];
        }
        if levels[i] == NONE {
            levels[i] = cover[i];
        }
    }
    // Coarsest level at or below each tile: children before parents.
    let mut coarsest = cover;
    for i in (1..grid.len()).rev() {
        let c = coarsest[i];
        if c != NONE {
            let p = &mut coarsest[grid[i].parent as usize];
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
    let instances = instances + fade_instances;
    for b in &batches {
        if let BatchKind::Buildings(shape) = b.kind {
            stats.draws_by_shape[shape.index()] += 1;
        }
    }
    stats.instances = instances;
    stats.fade_instances = fade_instances;
    stats.fades = fades.len() as u32;
    stats.tiles = tiles;
    stats.plate_instances = plates.iter().map(|p| p.range.len()).sum();
    stats.draw_calls = 1 + plates.len() as u32 + batches.len() as u32;

    Selection {
        batches,
        plates,
        cut,
        fades,
        held,
        stats,
        levels,
        coarsest,
    }
}

fn batch(
    scene: &SceneData,
    kind: BatchKind,
    range: Span,
    anchor: u32,
    fade: BatchFade,
) -> SceneBatch {
    SceneBatch {
        kind,
        chunk: scene.chunk_key(anchor),
        origin: scene.anchor_origin(anchor),
        range,
        fade,
    }
}
