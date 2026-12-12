//! Pointer picking (#131, SDD 18.5, 18.8): from a click or the hovering
//! pointer to a pick request, and from the pick result to what the session
//! does with it.
//!
//! The main thread asks a [`Picker`] (the renderer's picking interface, or
//! the debug-only [`CpuPicker`] with `--no-map`) what lies under a pixel. The
//! answer may arrive on a later loop turn. [`Pointing`] keeps the requests
//! in flight and turns each answer into a [`PointerAction`]:
//!
//! - a click on a node selects it, a double-click on a node zooms into it;
//! - a click on empty ground clears the selection, a double-click there
//!   goes up one level;
//! - a hover answer names what is under the pointer.
//!
//! At most one hover pick is in flight; the pointer's newest position is
//! asked once it is answered. No hover is asked while a button is held or a
//! flight runs, and a hover answer that arrives after the pointer left the
//! map or a button went down is dropped. Click answers are never dropped:
//! the answer is still right for the click that asked, even if the camera
//! moved since.

use std::collections::VecDeque;

use atlas_render::{MapCamera, PickMode, PickResult};
use atlas_scene::SceneData;
use atlas_scene::pick::PickKind;
use glam::DVec2;

use crate::nav::world::{NavWorld, Slot};

/// Something that answers picks at a pixel of the map: the renderer
/// ([`atlas_render::MapRenderer::pick`]), the CPU fallback, or a test fake.
pub trait Picker {
    /// Asks what lies under `px` (physical pixels of the camera's surface).
    fn pick(&mut self, px: (u32, u32), mode: PickMode, token: u64);
    /// Answers that arrived since the last call, as `(token, result)`.
    fn picked(&mut self) -> Vec<(u64, PickResult)>;
}

impl Picker for atlas_render::MapRenderer {
    fn pick(&mut self, px: (u32, u32), mode: PickMode, token: u64) {
        atlas_render::MapRenderer::pick(self, px, mode, token);
    }

    fn picked(&mut self) -> Vec<(u64, PickResult)> {
        atlas_render::MapRenderer::picked(self)
    }
}

/// What a pick answer asks of the session.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerAction {
    /// Select what was clicked; [`PickResult::Ground`] clears the selection.
    Select(PickResult),
    /// A double-click on a node: zoom into it.
    ZoomInto(PickResult),
    /// A double-click on empty ground: up one level.
    GoUp,
    /// What is under the pointer now; `None` when nothing (it left the map
    /// or is over the ground).
    Hover(Option<PickResult>),
}

/// Where the pointer is for hovering, once a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hovering {
    /// Over the map with no button held, at this pixel.
    Over(DVec2),
    /// A button is held or a flight runs: no hover is asked or published.
    Paused,
    /// Off the map or out of the window: the hover clears.
    Away,
}

/// A hover pick in flight this long (ms) is given up, so a lost answer
/// cannot stop hovering for good.
pub const HOVER_GIVE_UP_MS: f64 = 1000.0;

/// The picks the pointer has asked for and not yet had answered.
#[derive(Debug, Default)]
pub struct Pointing {
    next: u64,
    /// Click tokens in flight, with whether each was a double-click.
    clicks: VecDeque<(u64, bool)>,
    /// The hover in flight: token, pixel, when asked.
    hover_in_flight: Option<(u64, DVec2, f64)>,
    /// The pixel the current hover answer (or the one in flight) is for.
    hover_asked: Option<DVec2>,
    /// The hover state of the last frame.
    hovering: Option<Hovering>,
    /// The last hover answer handed on was something (not nothing).
    hover_shown: bool,
}

/// A pixel position as the renderer's pick takes it; `None` off the
/// surface's top or left edge.
fn pixel(at: DVec2) -> Option<(u32, u32)> {
    (at.x >= 0.0 && at.y >= 0.0 && at.is_finite()).then_some((at.x as u32, at.y as u32))
}

impl Pointing {
    fn token(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// A click at `at`: asks what is under it.
    pub fn click(&mut self, picker: &mut dyn Picker, at: DVec2, double: bool) {
        let Some(px) = pixel(at) else {
            return;
        };
        let token = self.token();
        self.clicks.push_back((token, double));
        picker.pick(px, PickMode::Click, token);
    }

    /// Where the pointer is this frame. Asks a hover pick when it is over
    /// the map at a new pixel and none is in flight. Returns
    /// `Hover(None)` once when the pointer goes away.
    pub fn hover(
        &mut self,
        picker: &mut dyn Picker,
        state: Hovering,
        now_ms: f64,
    ) -> Option<PointerAction> {
        self.hovering = Some(state);
        if let Some((_, _, asked)) = self.hover_in_flight
            && now_ms - asked > HOVER_GIVE_UP_MS
        {
            self.hover_in_flight = None;
            self.hover_asked = None;
        }
        match state {
            Hovering::Over(at) => {
                let px = pixel(at)?;
                let same = self.hover_asked.is_some_and(|p| pixel(p) == Some(px));
                if self.hover_in_flight.is_none() && !same {
                    let token = self.token();
                    self.hover_in_flight = Some((token, at, now_ms));
                    self.hover_asked = Some(at);
                    picker.pick(px, PickMode::Hover, token);
                }
                None
            }
            Hovering::Paused => {
                // The camera may move meanwhile: ask afresh after.
                self.hover_asked = None;
                None
            }
            Hovering::Away => {
                self.hover_asked = None;
                std::mem::take(&mut self.hover_shown).then_some(PointerAction::Hover(None))
            }
        }
    }

    /// The camera moved (wheel, keys, a command): what is under the
    /// pointer may have changed, so the next frame asks again.
    pub fn camera_moved(&mut self) {
        self.hover_asked = None;
    }

    /// Takes the answers that arrived and turns them into actions, in the
    /// order they came.
    pub fn take(&mut self, picker: &mut dyn Picker) -> Vec<PointerAction> {
        let mut out = Vec::new();
        for (token, result) in picker.picked() {
            if let Some(at) = self.clicks.iter().position(|&(t, _)| t == token) {
                let (_, double) = self.clicks.remove(at).expect("found");
                let ground = result == PickResult::Ground;
                out.push(match (double, ground) {
                    (false, _) => PointerAction::Select(result),
                    (true, false) => PointerAction::ZoomInto(result),
                    (true, true) => PointerAction::GoUp,
                });
                continue;
            }
            let Some((t, _, _)) = self.hover_in_flight else {
                continue;
            };
            if t != token {
                // An older hover the renderer still answered: superseded.
                continue;
            }
            self.hover_in_flight = None;
            // Stale: the pointer left or a button went down since.
            if !matches!(self.hovering, Some(Hovering::Over(_))) {
                self.hover_asked = None;
                continue;
            }
            let hit = (result != PickResult::Ground).then_some(result);
            self.hover_shown = hit.is_some();
            out.push(PointerAction::Hover(hit));
        }
        out
    }

    /// Whether answers are still awaited.
    #[must_use]
    pub fn pending(&self) -> bool {
        !self.clicks.is_empty() || self.hover_in_flight.is_some()
    }
}

/// The pick result standing for `node` in `data` (what the renderer's
/// highlight takes): the first of its file, module, district and region
/// tables that holds it. `None` when the scene has no such node.
#[must_use]
pub fn pick_of_node(data: &SceneData, node: atlas_core::NodeId) -> Option<PickResult> {
    let t = &data.pick_nodes;
    for (kind, table) in [
        (PickKind::File, &t.files),
        (PickKind::Module, &t.modules),
        (PickKind::District, &t.districts),
        (PickKind::Region, &t.regions),
    ] {
        if let Some(i) = table.iter().position(|&n| n == node) {
            let index = i as u32;
            let node = Some(node);
            return Some(match kind {
                PickKind::File => PickResult::File {
                    file: index,
                    node,
                    floor: None,
                },
                PickKind::Module => PickResult::Module { index, node },
                PickKind::District => PickResult::District { index, node },
                PickKind::Region => PickResult::Region { index, node },
            });
        }
    }
    None
}

/// The node a pick result names, if the scene had node ids.
#[must_use]
pub fn node_of(result: &PickResult) -> Option<atlas_core::NodeId> {
    match *result {
        PickResult::File { node, .. }
        | PickResult::Module { node, .. }
        | PickResult::District { node, .. }
        | PickResult::Region { node, .. } => node,
        PickResult::Ground => None,
    }
}

/// A test aid, debug builds only: picks on the CPU from the laid-out city
/// when there is no renderer and so no id buffer (`--no-map`), so selection
/// and hover can be tried on Linux. It names the file plot under the
/// ground point, else the module, district or region there; it never sees
/// building heights. Never used when a renderer exists.
#[cfg(debug_assertions)]
#[derive(Default)]
pub struct CpuPicker {
    world: Option<std::sync::Arc<NavWorld>>,
    camera: MapCamera,
    ready: Vec<(u64, PickResult)>,
}

#[cfg(debug_assertions)]
impl CpuPicker {
    /// The city and camera the next picks are answered from.
    pub fn set_view(&mut self, world: Option<std::sync::Arc<NavWorld>>, camera: MapCamera) {
        self.world = world;
        self.camera = camera;
    }
}

#[cfg(debug_assertions)]
impl Picker for CpuPicker {
    fn pick(&mut self, px: (u32, u32), _mode: PickMode, token: u64) {
        let at = DVec2::new(f64::from(px.0) + 0.5, f64::from(px.1) + 0.5);
        let result = match &self.world {
            Some(w) => cpu_pick(w, &self.camera, at),
            None => PickResult::Ground,
        };
        self.ready.push((token, result));
    }

    fn picked(&mut self) -> Vec<(u64, PickResult)> {
        std::mem::take(&mut self.ready)
    }
}

/// What [`CpuPicker`] answers at pixel `at` of `camera`.
#[must_use]
pub fn cpu_pick(world: &NavWorld, camera: &MapCamera, at: DVec2) -> PickResult {
    let Some(g) = camera.ground_point(at) else {
        return PickResult::Ground;
    };
    let hit = world.at(g);
    if let Some(f) = hit.file {
        return PickResult::File {
            file: f,
            node: world.node(Slot::File(f)),
            floor: None,
        };
    }
    if let Some(m) = hit.module {
        return PickResult::Module {
            index: m,
            node: world.node(Slot::Module(m)),
        };
    }
    if let Some(d) = hit.district {
        return PickResult::District {
            index: d,
            node: world.node(Slot::District(d)),
        };
    }
    if let Some(r) = hit.region {
        return PickResult::Region {
            index: r,
            node: world.node(Slot::Region(r)),
        };
    }
    PickResult::Ground
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: PickResult = PickResult::File {
        file: 3,
        node: Some(atlas_core::NodeId(103)),
        floor: None,
    };

    /// Answers each pick with `answer` after `delay` calls to `picked`.
    #[derive(Default)]
    struct Fake {
        asked: Vec<((u32, u32), PickMode, u64)>,
        waiting: Vec<(u32, u64, PickResult)>,
        delay: u32,
        answer: Option<PickResult>,
    }

    impl Picker for Fake {
        fn pick(&mut self, px: (u32, u32), mode: PickMode, token: u64) {
            self.asked.push((px, mode, token));
            let a = self.answer.unwrap_or(PickResult::Ground);
            self.waiting.push((self.delay, token, a));
        }

        fn picked(&mut self) -> Vec<(u64, PickResult)> {
            let mut out = Vec::new();
            self.waiting.retain_mut(|(left, token, r)| {
                if *left == 0 {
                    out.push((*token, *r));
                    false
                } else {
                    *left -= 1;
                    true
                }
            });
            out
        }
    }

    fn fake(answer: PickResult, delay: u32) -> Fake {
        Fake {
            delay,
            answer: Some(answer),
            ..Fake::default()
        }
    }

    #[test]
    fn clicks_select_zoom_clear_and_go_up() {
        let at = DVec2::new(10.0, 20.0);
        for (answer, double, want) in [
            (FILE, false, PointerAction::Select(FILE)),
            (FILE, true, PointerAction::ZoomInto(FILE)),
            (
                PickResult::Ground,
                false,
                PointerAction::Select(PickResult::Ground),
            ),
            (PickResult::Ground, true, PointerAction::GoUp),
        ] {
            let (mut p, mut f) = (Pointing::default(), fake(answer, 0));
            p.click(&mut f, at, double);
            assert_eq!(f.asked[0].0, (10, 20));
            assert_eq!(f.asked[0].1, PickMode::Click);
            assert!(p.pending());
            assert_eq!(p.take(&mut f), vec![want]);
            assert!(!p.pending());
        }
    }

    #[test]
    fn late_click_answers_still_count_in_order() {
        let (mut p, mut f) = (Pointing::default(), fake(FILE, 2));
        p.click(&mut f, DVec2::new(1.0, 1.0), false);
        p.click(&mut f, DVec2::new(1.0, 1.0), true);
        assert!(p.take(&mut f).is_empty());
        assert!(p.take(&mut f).is_empty());
        assert_eq!(
            p.take(&mut f),
            vec![PointerAction::Select(FILE), PointerAction::ZoomInto(FILE)]
        );
    }

    #[test]
    fn one_hover_in_flight_and_the_newest_position_next() {
        let (mut p, mut f) = (Pointing::default(), fake(FILE, 1));
        let over = |x| Hovering::Over(DVec2::new(x, 5.0));
        assert_eq!(p.hover(&mut f, over(1.0), 0.0), None);
        assert_eq!(f.asked.len(), 1);
        // The pointer moves twice while the first is in flight: no pick.
        p.hover(&mut f, over(2.0), 16.0);
        assert!(p.take(&mut f).is_empty());
        p.hover(&mut f, over(3.0), 33.0);
        assert_eq!(f.asked.len(), 1);
        assert_eq!(p.take(&mut f), vec![PointerAction::Hover(Some(FILE))]);
        // Then the newest position is asked, once.
        p.hover(&mut f, over(3.0), 50.0);
        p.hover(&mut f, over(3.0), 66.0);
        assert_eq!(f.asked.len(), 2);
        assert_eq!(f.asked[1].0, (3, 5));
        assert_eq!(f.asked[1].1, PickMode::Hover);
        // A still pointer asks nothing more.
        p.take(&mut f);
        p.take(&mut f);
        p.hover(&mut f, over(3.0), 100.0);
        assert_eq!(f.asked.len(), 2);
        // A camera move asks again at the same pixel.
        p.camera_moved();
        p.hover(&mut f, over(3.0), 116.0);
        assert_eq!(f.asked.len(), 3);
    }

    #[test]
    fn no_hover_while_paused_and_stale_answers_are_dropped() {
        let (mut p, mut f) = (Pointing::default(), fake(FILE, 1));
        p.hover(&mut f, Hovering::Paused, 0.0);
        assert!(f.asked.is_empty(), "no pick while a button is held");
        p.hover(&mut f, Hovering::Over(DVec2::new(4.0, 4.0)), 16.0);
        // A button goes down before the answer: it is dropped.
        p.hover(&mut f, Hovering::Paused, 33.0);
        p.take(&mut f);
        assert!(p.take(&mut f).is_empty());
        assert!(!p.pending());
        // Back over the map: asked again, answered.
        p.hover(&mut f, Hovering::Over(DVec2::new(4.0, 4.0)), 50.0);
        p.take(&mut f);
        assert_eq!(p.take(&mut f), vec![PointerAction::Hover(Some(FILE))]);
        // The pointer leaves: the hover clears once; a late answer is
        // dropped.
        p.hover(&mut f, Hovering::Over(DVec2::new(9.0, 4.0)), 66.0);
        assert_eq!(
            p.hover(&mut f, Hovering::Away, 83.0),
            Some(PointerAction::Hover(None))
        );
        assert_eq!(p.hover(&mut f, Hovering::Away, 100.0), None);
        p.take(&mut f);
        assert!(p.take(&mut f).is_empty());
    }

    #[test]
    fn ground_under_the_pointer_is_no_hover_and_a_lost_answer_is_given_up() {
        let (mut p, mut f) = (Pointing::default(), fake(PickResult::Ground, 0));
        p.hover(&mut f, Hovering::Over(DVec2::new(1.0, 1.0)), 0.0);
        assert_eq!(p.take(&mut f), vec![PointerAction::Hover(None)]);
        // Nothing was shown: leaving publishes nothing.
        assert_eq!(p.hover(&mut f, Hovering::Away, 10.0), None);

        let mut f = fake(FILE, u32::MAX);
        p.hover(&mut f, Hovering::Over(DVec2::new(2.0, 1.0)), 20.0);
        p.hover(&mut f, Hovering::Over(DVec2::new(3.0, 1.0)), 30.0);
        assert_eq!(f.asked.len(), 1);
        p.hover(
            &mut f,
            Hovering::Over(DVec2::new(3.0, 1.0)),
            40.0 + HOVER_GIVE_UP_MS,
        );
        assert_eq!(f.asked.len(), 2, "asked again after giving up");
    }

    #[test]
    fn off_surface_pixels_are_not_asked() {
        let (mut p, mut f) = (Pointing::default(), fake(FILE, 0));
        p.click(&mut f, DVec2::new(-1.0, 3.0), false);
        p.hover(&mut f, Hovering::Over(DVec2::new(f64::NAN, 3.0)), 0.0);
        assert!(f.asked.is_empty());
        assert!(!p.pending());
    }

    #[test]
    fn the_cpu_fallback_names_the_plot_under_the_pixel() {
        use crate::nav::world::{fixture::world, world_rect};
        let w = world();
        let mut cam = MapCamera::default();
        cam.set_viewport(1600, 1000);
        cam.set_tilt(0.0);
        let slot = w.find(atlas_core::NodeId(150)).unwrap();
        let (min, max) = world_rect(w.rect(slot).unwrap());
        cam.fit(min - DVec2::splat(20.0), max + DVec2::splat(20.0));
        let centre = cam.project(((min + max) * 0.5).extend(0.0)).unwrap();
        match cpu_pick(&w, &cam, centre) {
            PickResult::File { node, .. } => assert_eq!(node, Some(atlas_core::NodeId(150))),
            other => panic!("{other:?}"),
        }
        // Far off the city: the ground.
        let off = cam.project(DVec2::new(-5000.0, 5000.0).extend(0.0));
        if let Some(off) = off {
            assert_eq!(cpu_pick(&w, &cam, off), PickResult::Ground);
        }
    }

    #[test]
    fn pick_of_node_finds_files_and_containers() {
        let data = crate::nav::level::fixture::levels().data;
        let t = &data.pick_nodes;
        assert!(
            t.files.len() > 2 && !t.modules.is_empty(),
            "the fixture has node ids"
        );
        if let Some(&f) = t.files.get(2) {
            let r = pick_of_node(&data, f).unwrap();
            assert_eq!(node_of(&r), Some(f));
            assert!(matches!(r, PickResult::File { file: 2, .. }));
        }
        if let Some(&m) = t.modules.first() {
            assert!(matches!(
                pick_of_node(&data, m),
                Some(PickResult::Module { index: 0, .. })
            ));
        }
        assert_eq!(pick_of_node(&data, atlas_core::NodeId(u64::MAX - 1)), None);
    }
}
