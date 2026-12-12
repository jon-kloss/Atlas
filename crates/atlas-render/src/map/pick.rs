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

use std::sync::Arc;

use atlas_scene::pick::{self, NodeId, PickKind};
use atlas_scene::{BatchKind, BlockRecord, Rep, SceneBatch, SceneData, Selection, Shape};
use glam::{DVec2, DVec3};

use super::{MapRenderer, array_of};
use crate::{BuildingBatch, MapCamera, PICK_MAX_DRAWS, PickMode, RawPick};

/// What lies under a pixel of the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickResult {
    /// A building. `node` is `None` when the scene was built from a city
    /// without node ids (the synthetic city).
    File {
        /// Index of the file in the city.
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

/// The batches of `selection` a ray from `eye` along `dir` (world cells)
/// can hit: one per array and anchor of each tile whose bounds the ray
/// crosses, nearest tile first, neighbouring ranges of one array merged,
/// at most `max_draws`. Plates are left out.
#[must_use]
pub fn pick_batches(
    data: &SceneData,
    selection: &Selection,
    eye: DVec3,
    dir: DVec3,
    max_draws: usize,
) -> Vec<SceneBatch> {
    let mut hits: Vec<(f64, u32, Rep)> = selection
        .cut
        .iter()
        .filter_map(|&(node, rep)| {
            let b = data.nodes.get(node as usize)?.bounds;
            ray_box(eye, dir, b.min, b.max).map(|t| (t, node, rep))
        })
        .collect();
    hits.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));

    let mut out: Vec<SceneBatch> = Vec::new();
    let mut add = |kind: BatchKind, node: u32, range: atlas_scene::Span| -> bool {
        if range.is_empty() {
            return true;
        }
        let origin = data.anchor_origin(node);
        for b in &mut out {
            if b.kind == kind && b.origin == origin {
                if b.range.end == range.start {
                    b.range.end = range.end;
                    return true;
                }
                if range.end == b.range.start {
                    b.range.start = range.start;
                    return true;
                }
            }
        }
        if out.len() >= max_draws {
            return false;
        }
        out.push(SceneBatch {
            kind,
            origin,
            range,
        });
        true
    };
    'tiles: for (_, node, rep) in hits {
        match rep {
            Rep::Buildings => {
                for shape in Shape::ALL {
                    if !add(
                        BatchKind::Buildings(shape),
                        node,
                        data.shape_span(node, shape),
                    ) {
                        break 'tiles;
                    }
                }
            }
            Rep::Modules | Rep::Districts | Rep::Regions => {
                let kind = match rep {
                    Rep::Modules => BatchKind::ModuleBlocks,
                    Rep::Districts => BatchKind::DistrictBlocks,
                    _ => BatchKind::RegionBlocks,
                };
                if !add(kind, node, data.span(node, rep)) {
                    break 'tiles;
                }
            }
        }
    }
    out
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
    /// decision 0002; in the docked layout, relative to the map rectangle).
    /// The answer comes from [`MapRenderer::picked`] with `token`, one or
    /// two loop turns later, and names what the last drawn frame showed.
    /// Asked before a frame of the current scene version was drawn, it is
    /// drawn after the next frame. Hover requests coalesce: only the newest
    /// is answered. Clicks are never dropped. Never waits for the GPU.
    pub fn pick(&mut self, px: (u32, u32), mode: PickMode, token: u64) {
        let current = matches!(self.picks.drawn, Some((_, v)) if v == self.version)
            && self.previous.is_some();
        if current {
            self.issue_pick(px, mode, token);
        } else if self.snapshot.is_none() {
            self.picks.ready.push((token, PickResult::Ground));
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
                // Older hovers were coalesced away in the renderer.
                self.picks
                    .in_flight
                    .retain(|p| p.mode != PickMode::Hover || p.id > id);
            }
            out.push((f.token, resolve(&f, raw)));
        }
        out
    }

    /// Whether a pick waits, is in flight or has a result not taken. It
    /// counts as activity for the idle rule but needs no visible frame:
    /// keep calling [`MapRenderer::picked`] (a pick waiting for a frame of
    /// a new scene version is drawn with that frame, which the new version
    /// asks for anyway).
    #[must_use]
    pub fn picks_pending(&self) -> bool {
        !self.picks.ready.is_empty()
            || !self.picks.deferred.is_empty()
            || !self.picks.in_flight.is_empty()
            || self.renderer.picks_pending()
    }

    /// Draws `pick` (the selected item) in the theme's accent colour from
    /// the next frame on; `None` or [`PickResult::Ground`] clears it. Mark
    /// the view dirty so a frame is drawn.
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

    /// After a frame was drawn through `camera`: remembers it and draws the
    /// picks that waited for it.
    pub(super) fn picks_after_frame(&mut self, camera: &MapCamera) {
        self.picks.drawn = Some((*camera, self.version));
        for d in std::mem::take(&mut self.picks.deferred) {
            self.issue_pick(d.px, d.mode, d.token);
        }
    }

    /// Forgets the drawn frame (the scene was cleared).
    pub(super) fn picks_clear(&mut self) {
        self.picks.drawn = None;
        let deferred = std::mem::take(&mut self.picks.deferred);
        self.picks
            .ready
            .extend(deferred.into_iter().map(|d| (d.token, PickResult::Ground)));
    }

    fn issue_pick(&mut self, px: (u32, u32), mode: PickMode, token: u64) {
        let (Some((camera, _)), Some(snapshot), Some(sel)) =
            (self.picks.drawn, &self.snapshot, &self.previous)
        else {
            self.picks.ready.push((token, PickResult::Ground));
            return;
        };
        let data = snapshot.data.clone();
        let eye = camera.eye();
        let dir = camera.screen_ray(DVec2::new(f64::from(px.0) + 0.5, f64::from(px.1) + 0.5));
        let plate = if dir.z < -1e-12 {
            let g = eye + dir * (-eye.z / dir.z);
            plate_under(&data, sel, g.truncate())
        } else {
            0
        };
        let batches: Vec<BuildingBatch> =
            pick_batches(&data, sel, eye, dir, PICK_MAX_DRAWS as usize)
                .into_iter()
                .filter_map(|b| {
                    let buffer = self.arrays[array_of(b.kind).index()].id?;
                    Some(BuildingBatch {
                        buffer,
                        origin: DVec3::from_array(b.origin),
                        instances: b.range.start..b.range.end,
                        shape: match b.kind {
                            BatchKind::Buildings(shape) => shape,
                            _ => Shape::Tower,
                        },
                    })
                })
                .collect();
        let id = self.picks.next_id;
        self.picks.next_id += 1;
        if mode == PickMode::Hover {
            // Only the newest hover is answered.
            self.picks.in_flight.retain(|p| p.mode != PickMode::Hover);
        }
        self.picks.in_flight.push(InFlight {
            id,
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
