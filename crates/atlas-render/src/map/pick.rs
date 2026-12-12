//! Picking on the map (#109): which batches cover a pixel, what a pick word
//! names, and the requests between [`MapRenderer::pick`] and
//! [`MapRenderer::picked`].
//!
//! A pick is drawn from the last frame drawn: its camera, its selection and
//! the scene snapshot that selection was made from, whose `Arc` is held
//! until the result is resolved, so the answer names what the user saw even
//! if a new scene version arrives meanwhile. Only tiles of that selection
//! whose bounds the pixel's ray crosses are drawn, nearest first, at most
//! [`PICK_MAX_DRAWS`] draws. Plates are not drawn: when the pick pass hits
//! nothing, the ground point under the pixel is looked up in the plates the
//! frame drew, module before district before region.
//!
//! During a level-of-detail cross-fade (#112) both forms of a tile are on
//! screen, dithered. A pick takes the incoming form only: the cut holds
//! it, and the pick pass draws it solid, so the answer is what the tile is
//! becoming and does not flicker between the two forms as the fade runs.

use std::sync::Arc;

use atlas_scene::pick::{self, NodeId, PickKind};
use atlas_scene::record;
use atlas_scene::{
    ArrayId, ArrayKind, BatchFade, BatchKind, BlockRecord, Rep, SceneBatch, SceneData, Selection,
    Shape, TOP_CHUNK,
};
use glam::{DVec2, DVec3};

use super::{MapRenderer, array_of};
use crate::{BuildingBatch, MapCamera, PICK_MAX_DRAWS, PickMode, RawPick};

/// What lies under a pixel of the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickResult {
    /// A building. `node` is `None` when the scene was built from a city
    /// without node ids (the synthetic city).
    File {
        /// The file's stable building id ([`atlas_scene::BuildingIds`],
        /// #234): what its pick word carries. Its index in the city is
        /// [`SceneData::file_of`] of the snapshot it was resolved with.
        file: u32,
        node: Option<NodeId>,
        /// The facade floor band under the pixel, top band 0, when floors
        /// are drawn and the pixel is on a facade with floors.
        floor: Option<u32>,
    },
    /// A merged module block or a module plate.
    Module { index: u32, node: Option<NodeId> },
    /// A merged district block or a district plate.
    District { index: u32, node: Option<NodeId> },
    /// A merged region block or a region plate.
    Region { index: u32, node: Option<NodeId> },
    /// The ground: nothing drawn there, or off the map.
    Ground,
}

impl PickResult {
    /// What `word` names in `data`; [`PickResult::Ground`] for 0 or an
    /// unknown kind.
    #[must_use]
    pub fn resolve(data: &SceneData, word: u32, floor: Option<u32>) -> PickResult {
        let Some((kind, index)) = pick::split(word) else {
            return PickResult::Ground;
        };
        let node = data.pick_nodes.node(kind, index);
        match kind {
            PickKind::File => PickResult::File {
                file: index,
                node,
                floor,
            },
            PickKind::Module => PickResult::Module { index, node },
            PickKind::District => PickResult::District { index, node },
            PickKind::Region => PickResult::Region { index, node },
        }
    }

    /// The pick word every instance standing for this carries, 0 for the
    /// ground. The highlight compares instances against it.
    #[must_use]
    pub fn word(&self) -> u32 {
        match *self {
            PickResult::File { file, .. } => pick::word(PickKind::File, file),
            PickResult::Module { index, .. } => pick::word(PickKind::Module, index),
            PickResult::District { index, .. } => pick::word(PickKind::District, index),
            PickResult::Region { index, .. } => pick::word(PickKind::Region, index),
            PickResult::Ground => 0,
        }
    }
}

/// Height added above every box the ray is tested against, cells: covers
/// the 2D map's class lifts and float rounding, so the test only ever errs
/// towards drawing more.
const BOX_MARGIN: f64 = 2.0;

/// The batches of `selection` a ray from `eye` along `dir` (world cells;
/// [`MapCamera::screen_ray_from`] gives both, also for the 2D map) can hit,
/// at most `max_draws`, nearest first.
///
/// Every instance of the tiles whose bounds the ray crosses is tested on
/// the CPU as a box: its plot (or block rectangle) from the ground to
/// `height(kind, chunk, index)` (the tallest height it is drawn at, both
/// lens slots; `chunk` is the array's chunk key) plus a margin. Per tile
/// and array one batch covers the instances hit; batches are ordered by
/// their nearest hit, neighbouring ranges of one array merged. The GPU then
/// settles which of them is in front and where exactly. Plates are left
/// out. During a cross-fade (#112) the cut holds the incoming form of a
/// fading tile, so that is the form picked.
#[must_use]
pub fn pick_batches(
    data: &SceneData,
    selection: &Selection,
    eye: DVec3,
    dir: DVec3,
    height: &dyn Fn(BatchKind, u32, u32) -> f32,
    max_draws: usize,
) -> Vec<SceneBatch> {
    // (nearest hit, kind, chunk key, origin, range of the instances hit)
    let mut found: Vec<(f64, BatchKind, u32, [f64; 3], atlas_scene::Span)> = Vec::new();
    let mut scan =
        |kind: BatchKind, node: u32, span: atlas_scene::Span, rects: &[([f32; 2], [f32; 2])]| {
            if span.is_empty() {
                return;
            }
            let chunk = data.chunk_key(node);
            let origin = data.anchor_origin(node);
            let mut near = f64::INFINITY;
            let (mut lo, mut hi) = (u32::MAX, 0u32);
            for (k, (xy, size)) in rects.iter().enumerate() {
                let i = span.start + k as u32;
                let x0 = origin[0] + f64::from(xy[0]);
                let y0 = origin[1] + f64::from(xy[1]);
                let top = f64::from(height(kind, chunk, i).max(0.0)) + BOX_MARGIN;
                if let Some(t) = ray_box(
                    eye,
                    dir,
                    [x0, y0, 0.0],
                    [x0 + f64::from(size[0]), y0 + f64::from(size[1]), top],
                ) {
                    near = near.min(t);
                    lo = lo.min(i);
                    hi = hi.max(i + 1);
                }
            }
            if lo < hi {
                found.push((near, kind, chunk, origin, atlas_scene::Span::new(lo, hi)));
            }
        };
    for &(node, rep) in &selection.cut {
        let Some(n) = data.nodes.get(node as usize) else {
            continue;
        };
        if ray_box(eye, dir, n.bounds.min, n.bounds.max).is_none() {
            continue;
        }
        match rep {
            Rep::Buildings => {
                if n.chunk == TOP_CHUNK {
                    continue;
                }
                for shape in Shape::ALL {
                    let span = data.shape_span(node, shape);
                    let Some(records) = data.buildings(n.chunk, shape).get(span.range()) else {
                        continue;
                    };
                    let rects: Vec<_> = records
                        .iter()
                        .map(|r| (r.local_xy, [r.footprint; 2]))
                        .collect();
                    scan(BatchKind::Buildings(shape), node, span, &rects);
                }
            }
            Rep::Modules | Rep::Districts | Rep::Regions => {
                let kind = match rep {
                    Rep::Modules => BatchKind::ModuleBlocks,
                    Rep::Districts => BatchKind::DistrictBlocks,
                    _ => BatchKind::RegionBlocks,
                };
                let rects: Vec<_> = data
                    .tile_blocks(node, rep)
                    .iter()
                    .map(|b| (b.local_xy, b.size))
                    .collect();
                scan(kind, node, data.span(node, rep), &rects);
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut out: Vec<SceneBatch> = Vec::new();
    'found: for (_, kind, chunk, origin, range) in found {
        for b in &mut out {
            if b.kind == kind && b.chunk == chunk && b.origin == origin {
                if b.range.end == range.start {
                    b.range.end = range.end;
                    continue 'found;
                }
                if range.end == b.range.start {
                    b.range.start = range.start;
                    continue 'found;
                }
            }
        }
        if out.len() >= max_draws {
            break;
        }
        out.push(SceneBatch {
            kind,
            chunk,
            origin,
            range,
            fade: BatchFade::Solid,
        });
    }
    out
}

/// The tallest height record `index` of `kind` in the array of chunk key
/// `chunk` is drawn at, from the scene data (the city's own heights, any
/// lens for buildings): for callers of [`pick_batches`] without the GPU
/// arrays at hand.
#[must_use]
pub fn scene_height(data: &SceneData, kind: BatchKind, chunk: u32, index: u32) -> f32 {
    let i = index as usize;
    let block = |k: usize| -> f32 {
        if chunk == TOP_CHUNK {
            return data.top.records(k).get(i).map_or(0.0, |r| r.height);
        }
        data.chunk_index(chunk)
            .map(|c| &data.chunks[c])
            .and_then(|c| match k {
                0 => c.module_blocks.get(i),
                1 => c.district_blocks.get(i),
                _ => c.region_blocks.get(i),
            })
            .map_or(0.0, |r| r.height)
    };
    match kind {
        BatchKind::Buildings(shape) => data
            .chunk_index(chunk)
            .and_then(|c| data.buildings(c as u32, shape).get(i))
            .map_or(0.0, |r| r.height.max(atlas_scene::LENS_MAX_HEIGHT)),
        BatchKind::ModuleBlocks => block(0),
        BatchKind::DistrictBlocks => block(1),
        BatchKind::RegionBlocks => block(2),
        _ => 0.0,
    }
}

/// Entry distance (in units of `dir`) of the ray into the box, if it
/// meets it in front of the eye.
fn ray_box(eye: DVec3, dir: DVec3, min: [f64; 3], max: [f64; 3]) -> Option<f64> {
    let mut t0 = 0.0f64;
    let mut t1 = f64::INFINITY;
    for k in 0..3 {
        let (o, d) = (eye[k], dir[k]);
        if d.abs() < 1e-12 {
            if o < min[k] || o > max[k] {
                return None;
            }
            continue;
        }
        let (a, b) = ((min[k] - o) / d, (max[k] - o) / d);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

/// The pick word of the innermost plate the frame drew under ground point
/// `g` (world cells): module, then district, then region; 0 for none.
#[must_use]
fn plate_under(data: &SceneData, selection: &Selection, g: DVec2) -> u32 {
    let contains = |p: &BlockRecord, origin: [f64; 3]| {
        let x0 = origin[0] + f64::from(p.local_xy[0]);
        let y0 = origin[1] + f64::from(p.local_xy[1]);
        g.x >= x0
            && g.x <= x0 + f64::from(p.size[0])
            && g.y >= y0
            && g.y <= y0 + f64::from(p.size[1])
    };
    for kind in [
        BatchKind::ModulePlates,
        BatchKind::DistrictPlates,
        BatchKind::RegionPlates,
    ] {
        let array = match kind {
            BatchKind::ModulePlates => &data.module_plates,
            BatchKind::DistrictPlates => &data.district_plates,
            _ => &data.region_plates,
        };
        for b in selection.plates.iter().filter(|b| b.kind == kind) {
            let found = array
                .get(b.range.range())
                .and_then(|ps| ps.iter().find(|p| contains(p, b.origin)));
            if let Some(p) = found {
                return p.pick;
            }
        }
    }
    0
}

/// A pick waiting for the next frame: asked before any frame was drawn
/// from the current scene version.
#[derive(Clone, Copy, Debug)]
struct Deferred {
    px: (u32, u32),
    mode: PickMode,
    token: u64,
}

/// A pick in the renderer, with what resolves it.
struct InFlight {
    id: u64,
    px: (u32, u32),
    token: u64,
    mode: PickMode,
    data: Arc<SceneData>,
    /// The plate word under the pixel, used when the pick pass hit nothing.
    plate: u32,
}

/// Picking state of a [`MapRenderer`].
#[derive(Default)]
pub(super) struct MapPicks {
    /// Camera and scene version of the last frame drawn.
    drawn: Option<(MapCamera, u64)>,
    deferred: Vec<Deferred>,
    in_flight: Vec<InFlight>,
    /// Results that needed no GPU work.
    ready: Vec<(u64, PickResult)>,
    next_id: u64,
    hover: u32,
    selected: u32,
}

impl MapRenderer {
    /// Asks what lies under pixel `px` of the map (physical pixels of the
    /// map's target, origin top left, y down: never logical pixels,
    /// decision 0002). The camera covers the whole target in both layouts,
    /// so in the docked layout too `px` is relative to the window's client
    /// area, not to the map rectangle.
    /// The answer comes from [`MapRenderer::picked`] with `token`, one or
    /// two loop turns later, and names what the last drawn frame showed.
    /// Asked before a frame of the current scene version was drawn, it is
    /// drawn after the next frame, and [`MapRenderer::needs_frame`] asks
    /// for that frame. Hover requests coalesce: a hover still waiting for
    /// a read-back slot is replaced by a newer one, and a hover answer is
    /// dropped when a newer hover's answer arrives with it or before it, so
    /// answers come in request order and keep coming while the pointer
    /// moves every frame (each names its own token). Clicks are never
    /// dropped. Never waits for the GPU.
    pub fn pick(&mut self, px: (u32, u32), mode: PickMode, token: u64) {
        let current = matches!(self.picks.drawn, Some((_, v)) if v == self.version)
            && self.previous.is_some();
        if current {
            self.issue_pick(px, mode, token);
        } else if self.snapshot.is_none() {
            self.answer_now(token, mode, PickResult::Ground);
        } else {
            if mode == PickMode::Hover {
                self.picks.deferred.retain(|d| d.mode != PickMode::Hover);
            }
            self.picks.deferred.push(Deferred { px, mode, token });
        }
    }

    /// Pick results that arrived since the last call, as `(token, result)`,
    /// without waiting. Call once per loop turn while
    /// [`MapRenderer::picks_pending`] is true, whether or not a frame is
    /// drawn.
    pub fn picked(&mut self) -> Vec<(u64, PickResult)> {
        let mut out = std::mem::take(&mut self.picks.ready);
        for (id, raw) in self.renderer.take_picks() {
            let Some(at) = self.picks.in_flight.iter().position(|p| p.id == id) else {
                continue;
            };
            let f = self.picks.in_flight.remove(at);
            if f.mode == PickMode::Hover {
                // Older hovers are superseded by this answer: their own
                // answers, if any come, are dropped. This is also what
                // removes hovers the renderer replaced before drawing them.
                self.picks
                    .in_flight
                    .retain(|p| p.mode != PickMode::Hover || p.id > id);
            }
            out.push((f.token, resolve(&f, raw)));
        }
        out
    }

    /// Whether a pick waits, is in flight or has a result not taken. It
    /// counts as activity for the idle rule: keep calling
    /// [`MapRenderer::picked`]. A pick in flight needs no visible frame; a
    /// pick waiting for a frame of a new scene version makes
    /// [`MapRenderer::needs_frame`] true until that frame is drawn.
    #[must_use]
    pub fn picks_pending(&self) -> bool {
        !self.picks.ready.is_empty()
            || !self.picks.deferred.is_empty()
            || !self.picks.in_flight.is_empty()
            || self.renderer.picks_pending()
    }

    /// Draws `pick` (the selected item) in the theme's accent colour from
    /// the next frame on; `None` or [`PickResult::Ground`] clears it. Mark
    /// the view dirty so a frame is drawn. A new scene snapshot keeps it on
    /// the same node, or clears it when the node is gone or the scene has
    /// no node ids.
    pub fn set_selection(&mut self, pick: Option<PickResult>) {
        self.picks.selected = pick.map_or(0, |p| p.word());
        self.renderer
            .set_highlight(self.picks.hover, self.picks.selected);
    }

    /// Draws `pick` (the hovered item) towards the accent colour from the
    /// next frame on; `None` or [`PickResult::Ground`] clears it.
    pub fn set_hover(&mut self, pick: Option<PickResult>) {
        self.picks.hover = pick.map_or(0, |p| p.word());
        self.renderer
            .set_highlight(self.picks.hover, self.picks.selected);
    }

    /// A pick waits for the next drawn frame.
    pub(super) fn picks_want_frame(&self) -> bool {
        !self.picks.deferred.is_empty()
    }

    /// After a frame was drawn through `camera`: remembers it and draws the
    /// picks that waited for it.
    pub(super) fn picks_after_frame(&mut self, camera: &MapCamera) {
        self.picks.drawn = Some((*camera, self.version));
        for d in std::mem::take(&mut self.picks.deferred) {
            self.issue_pick(d.px, d.mode, d.token);
        }
    }

    /// After a batch was applied: picks still queued in the renderer would
    /// be drawn from the new buffers but resolved through the old snapshot,
    /// so they go back to wait for the next frame. A new snapshot moves the
    /// highlight to the same nodes in it (pick indexes may have shifted),
    /// or clears it where the node is gone or unknown.
    pub(super) fn picks_after_apply(&mut self, old: Option<Arc<SceneData>>) {
        for id in self.renderer.drop_queued_picks() {
            if let Some(at) = self.picks.in_flight.iter().position(|p| p.id == id) {
                let f = self.picks.in_flight.remove(at);
                self.picks.deferred.push(Deferred {
                    px: f.px,
                    mode: f.mode,
                    token: f.token,
                });
            }
        }
        let new = self.snapshot.as_ref().map(|s| s.data.clone());
        let same = match (&old, &new) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a.pick_nodes == b.pick_nodes,
            (None, None) => true,
            _ => false,
        };
        if same || (self.picks.hover == 0 && self.picks.selected == 0) {
            return;
        }
        let remap = |word: u32| -> u32 {
            let (Some(old), Some(new)) = (&old, &new) else {
                return 0;
            };
            let Some((kind, index)) = pick::split(word) else {
                return 0;
            };
            let Some(node) = old.pick_nodes.node(kind, index) else {
                return 0;
            };
            let table = match kind {
                PickKind::File => &new.pick_nodes.files,
                PickKind::Module => &new.pick_nodes.modules,
                PickKind::District => &new.pick_nodes.districts,
                PickKind::Region => &new.pick_nodes.regions,
            };
            table
                .iter()
                .position(|&n| n == node)
                .and_then(|i| pick::try_word(kind, i as u32))
                .unwrap_or(0)
        };
        self.picks.hover = remap(self.picks.hover);
        self.picks.selected = remap(self.picks.selected);
        self.renderer
            .set_highlight(self.picks.hover, self.picks.selected);
    }

    /// Forgets the drawn frame and the highlight (the scene was cleared).
    pub(super) fn picks_clear(&mut self) {
        self.picks.drawn = None;
        self.picks.hover = 0;
        self.picks.selected = 0;
        self.renderer.set_highlight(0, 0);
        for f in std::mem::take(&mut self.picks.in_flight) {
            self.picks.ready.push((f.token, PickResult::Ground));
        }
        let _ = self.renderer.drop_queued_picks();
        let deferred = std::mem::take(&mut self.picks.deferred);
        self.picks
            .ready
            .extend(deferred.into_iter().map(|d| (d.token, PickResult::Ground)));
    }

    /// Answers a pick without GPU work. A hover answered now supersedes
    /// every older hover in flight: they are dropped, so none can be
    /// delivered after it or stay pending with no newer answer to clear it
    /// (#276).
    fn answer_now(&mut self, token: u64, mode: PickMode, result: PickResult) {
        if mode == PickMode::Hover {
            self.picks.in_flight.retain(|p| p.mode != PickMode::Hover);
        }
        self.picks.ready.push((token, result));
    }

    fn issue_pick(&mut self, px: (u32, u32), mode: PickMode, token: u64) {
        let (Some((camera, _)), Some(snapshot), Some(sel)) =
            (self.picks.drawn, &self.snapshot, &self.previous)
        else {
            self.answer_now(token, mode, PickResult::Ground);
            return;
        };
        if f64::from(px.0) >= camera.viewport.x || f64::from(px.1) >= camera.viewport.y {
            // Off the map: nothing, whatever the ray would meet.
            self.answer_now(token, mode, PickResult::Ground);
            return;
        }
        let data = snapshot.data.clone();
        let (eye, dir) =
            camera.screen_ray_from(DVec2::new(f64::from(px.0) + 0.5, f64::from(px.1) + 0.5));
        let plate = if dir.z < -1e-12 {
            let g = eye + dir * (-eye.z / dir.z);
            plate_under(&data, sel, g.truncate())
        } else {
            0
        };
        // The heights the GPU arrays hold now (the lens sets), tallest slot.
        let arrays = &self.arrays;
        let height = |kind: BatchKind, chunk: u32, i: u32| -> f32 {
            let array = ArrayId::new(chunk, ArrayKind::from(kind));
            let (a, b) = match kind {
                BatchKind::Buildings(_) => (record::building::HEIGHT_A, record::building::HEIGHT_B),
                _ => (record::block::HEIGHT_A, record::block::HEIGHT_B),
            };
            let Some(bytes) = arrays.get(&array).map(|a| a.bytes.as_slice()) else {
                return 0.0;
            };
            let at = i as usize * array.record_bytes();
            let f = |o: usize| {
                bytes
                    .get(at + o..at + o + 4)
                    .map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            };
            f(a).max(f(b))
        };
        let batches: Vec<BuildingBatch> =
            pick_batches(&data, sel, eye, dir, &height, PICK_MAX_DRAWS as usize)
                .into_iter()
                .filter_map(|b| {
                    let buffer = self.arrays.get(&array_of(&b)).and_then(|a| a.id)?;
                    Some(BuildingBatch {
                        buffer,
                        origin: DVec3::from_array(b.origin),
                        instances: b.range.start..b.range.end,
                        shape: match b.kind {
                            BatchKind::Buildings(shape) => shape,
                            _ => Shape::Tower,
                        },
                        fade: BatchFade::Solid,
                    })
                })
                .collect();
        let id = self.picks.next_id;
        self.picks.next_id += 1;
        // Older hovers stay in flight: dropping them here would discard
        // every answer while the pointer moves each frame, as a new hover
        // is asked before the last one is read back (#276). An older hover
        // is dropped in `picked` once a newer one is answered by the GPU,
        // in `answer_now` when a newer one is answered without it, and in
        // the renderer while it still waits for a slot.
        self.picks.in_flight.push(InFlight {
            id,
            px,
            token,
            mode,
            data,
            plate,
        });
        self.renderer.request_pick(&camera, px, id, mode, &batches);
    }
}

fn resolve(f: &InFlight, raw: RawPick) -> PickResult {
    if raw.word == 0 {
        PickResult::resolve(&f.data, f.plate, None)
    } else {
        PickResult::resolve(&f.data, raw.word, raw.floor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_box_entry() {
        let eye = DVec3::new(0.0, 0.0, 10.0);
        let down = DVec3::new(0.0, 0.0, -1.0);
        assert_eq!(
            ray_box(eye, down, [-1.0, -1.0, 0.0], [1.0, 1.0, 2.0]),
            Some(8.0)
        );
        assert_eq!(ray_box(eye, down, [2.0, -1.0, 0.0], [3.0, 1.0, 2.0]), None);
        // Inside the box: entry at the eye.
        assert_eq!(
            ray_box(eye, down, [-1.0, -1.0, 0.0], [1.0, 1.0, 20.0]),
            Some(0.0)
        );
        // Behind the eye.
        assert_eq!(
            ray_box(eye, -down, [-1.0, -1.0, 0.0], [1.0, 1.0, 2.0]),
            None
        );
    }
}
