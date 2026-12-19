//! The keyboard through the session (#132): focus, select, zoom into, up,
//! clear and 2D, on the navigation fixture city with no renderer.

use std::sync::{Arc, Mutex};

use atlas_api::{ApiError, ApiEvent, ErrorCode, MapMode, NodeId, NodeKind, NodeRef};
use atlas_render::MapCamera;
use glam::DVec2;

use super::*;
use crate::api::{EventHub, Sink, spawn_hub};
use crate::layout::PxRect;
use crate::native_input::{Dir, KeyAction};
use crate::nav::NavCtx;
use crate::nav::level::fixture::levels;
use crate::nav::world::{fixture::world, world_rect};

type Log = Arc<Mutex<Vec<atlas_api::Envelope>>>;

struct Recorder(Log);
impl Sink for Recorder {
    fn send(&self, e: atlas_api::Envelope) -> bool {
        self.0.lock().unwrap().push(e);
        true
    }
}

/// Ids from 100 to 9,999 are files named after their id.
struct Lookup;
impl NodeLookup for Lookup {
    fn node(&self, id: &NodeId) -> Result<NodeRef, ApiError> {
        let core = id.parse()?;
        if !(100..10_000).contains(&core.0) {
            return Err(ApiError::new(ErrorCode::NotFound, "no such node"));
        }
        Ok(NodeRef {
            id: id.clone(),
            kind: NodeKind::File,
            name: format!("n{}", core.0),
            path: Some(format!("src/n{}.rs", core.0)),
        })
    }
}

const VIEW: PxRect = PxRect {
    x: 0,
    y: 0,
    width: 1600,
    height: 1000,
};

struct Main {
    s: Session,
    hub: EventHub,
    log: Log,
    camera: MapCamera,
    now: f64,
}

impl Main {
    fn new() -> Main {
        let hub = spawn_hub().unwrap();
        let (mut s, _h) = Session::new(hub.clone(), Arc::new(|| {}));
        s.set_lookup(Box::new(Lookup));
        s.set_nav_world(Arc::new(world()));
        s.nav_mut().set_scene(levels().data);
        let log = Log::default();
        hub.subscribe("main", Recorder(log.clone())).unwrap();
        let mut camera = MapCamera::default();
        camera.set_viewport(1600, 1000);
        camera.set_tilt(0.0);
        Main {
            s,
            hub,
            log,
            camera,
            now: 0.0,
        }
    }

    /// Frames file `id` with `margin` cells around it, facing `heading`
    /// degrees.
    fn look_at(&mut self, id: u64, margin: f64, heading: f64) {
        let w = world();
        let slot = w.find(atlas_core::NodeId(id)).unwrap();
        let (min, max) = world_rect(w.rect(slot).unwrap());
        self.camera.heading = heading.to_radians();
        self.camera
            .fit(min - DVec2::splat(margin), max + DVec2::splat(margin));
    }

    fn key(&mut self, action: KeyAction) -> bool {
        self.now += 16.0;
        let mut ctx = NavCtx {
            camera: &mut self.camera,
            view: VIEW,
            now_ms: self.now,
            map_level: None,
            bounds: (DVec2::ZERO, DVec2::ONE),
        };
        self.s.key(action, &mut ctx)
    }

    fn fly_out(&mut self) {
        for _ in 0..240 {
            if !self.s.nav().flying() {
                return;
            }
            self.now += 16.0;
            let mut ctx = NavCtx {
                camera: &mut self.camera,
                view: VIEW,
                now_ms: self.now,
                map_level: None,
                bounds: (DVec2::ZERO, DVec2::ONE),
            };
            self.s.nav_frame(&mut ctx);
        }
        panic!("the flight never ended");
    }

    fn focus(&self) -> Option<u64> {
        self.s.focused().map(|n| n.0)
    }

    fn selected(&self) -> Option<u64> {
        let s = self.s.state().snapshot().selection.as_ref()?;
        Some(s.id.parse().unwrap().0)
    }

    fn mode(&self) -> MapMode {
        self.s.state().snapshot().mode
    }

    fn focus_events(&self) -> Vec<Option<u64>> {
        self.hub.flush();
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match &e.event {
                ApiEvent::FocusChanged { focus } => {
                    Some(focus.as_ref().map(|n| n.id.parse().unwrap().0))
                }
                _ => None,
            })
            .collect()
    }
}

#[test]
fn tab_focuses_the_building_nearest_the_centre_then_the_selection() {
    let mut m = Main::new();
    m.look_at(150, 40.0, 0.0);
    assert!(m.key(KeyAction::FocusNext));
    assert_eq!(m.focus(), Some(150));
    // A second Tab with the focus on the map changes nothing (the page
    // moves on to the panels).
    assert!(!m.key(KeyAction::FocusNext));
    assert_eq!(m.focus_events(), vec![Some(150)]);
    // The selection, when in view, is where Tab starts.
    assert!(m.key(KeyAction::Clear));
    assert!(m.key(KeyAction::FocusNext));
    assert!(m.key(KeyAction::Move(Dir::Right)));
    assert!(m.key(KeyAction::Select));
    assert_eq!(m.selected(), Some(151));
    assert!(m.key(KeyAction::Clear));
    assert!(m.key(KeyAction::FocusNext));
    assert_eq!(m.focus(), Some(151));
    // The event carries the node the scene draws the ring on.
    let s = m.s.state().snapshot();
    assert_eq!(s.focus.as_ref().unwrap().name, "n151");
    assert_eq!(s.focus.as_ref().unwrap().kind, NodeKind::File);
}

#[test]
fn arrows_move_the_focus_in_screen_directions_at_each_heading() {
    // File 150: row 1, column 2 of module 21; 149 and 151 beside it, 142
    // north and 158 south.
    for (heading, [up, down, left, right]) in [
        (0.0, [142, 158, 149, 151]),
        (90.0, [151, 149, 142, 158]),
        (180.0, [158, 142, 151, 149]),
        (270.0, [149, 151, 158, 142]),
    ] {
        for (dir, want) in [
            (Dir::Up, up),
            (Dir::Down, down),
            (Dir::Left, left),
            (Dir::Right, right),
        ] {
            let mut m = Main::new();
            m.look_at(150, 60.0, heading);
            m.key(KeyAction::FocusNext);
            assert_eq!(m.focus(), Some(150), "at {heading}");
            assert!(m.key(KeyAction::Move(dir)), "{dir:?} at {heading}");
            assert_eq!(m.focus(), Some(want), "{dir:?} at {heading}");
        }
    }
}

#[test]
fn the_focused_building_is_kept_in_view() {
    let mut m = Main::new();
    // Tight on 150: its neighbour 14 cells east is in view, inside the
    // outer tenth of the width.
    m.look_at(150, 4.5, 0.0);
    m.key(KeyAction::FocusNext);
    let before = m.camera;
    m.key(KeyAction::Move(Dir::Right));
    assert_eq!(m.focus(), Some(151));
    assert_ne!(m.camera, before, "the camera followed the focus");
    let w = world();
    let (a, b) = world_rect(w.rect(w.find(atlas_core::NodeId(151)).unwrap()).unwrap());
    let s = m.camera.project(((a + b) * 0.5).extend(0.0)).unwrap();
    assert!(
        s.x > 160.0 && s.x < 1440.0 && s.y > 100.0 && s.y < 900.0,
        "{s}"
    );
}

#[test]
fn arrows_pan_when_nothing_is_focused_or_nothing_lies_that_way() {
    let mut m = Main::new();
    m.look_at(150, 40.0, 0.0);
    let before = m.camera;
    assert!(!m.key(KeyAction::Move(Dir::Up)));
    assert!(
        m.camera.target.y > before.target.y,
        "no focus: the view pans"
    );
    // File 100 is the city's north-west corner: nothing north of it.
    let mut m = Main::new();
    m.look_at(100, 10.0, 0.0);
    m.key(KeyAction::FocusNext);
    assert_eq!(m.focus(), Some(100));
    let before = m.camera;
    assert!(!m.key(KeyAction::Move(Dir::Up)));
    assert_eq!(m.focus(), Some(100));
    assert!(m.camera.target.y > before.target.y);
}

#[test]
fn enter_selects_then_zooms_into_backspace_goes_up_esc_clears_focus_then_selection() {
    let mut m = Main::new();
    // Enter with nothing focused does nothing.
    assert!(!m.key(KeyAction::Select));
    m.look_at(150, 40.0, 0.0);
    m.key(KeyAction::FocusNext);
    assert!(m.key(KeyAction::Select));
    assert_eq!(m.selected(), Some(150));
    assert!(!m.s.nav().flying());
    // Enter twice: zoom into the focused, selected building.
    assert!(m.key(KeyAction::Select));
    assert!(m.s.nav().flying(), "zoom into flies");
    m.fly_out();
    let zoomed = m.camera.distance;
    // Backspace: up one level.
    assert!(m.key(KeyAction::Up1));
    m.fly_out();
    assert!(m.camera.distance > zoomed);
    // Esc clears the focus first, then the selection.
    assert!(m.key(KeyAction::Clear));
    assert_eq!((m.focus(), m.selected()), (None, Some(150)));
    assert!(m.key(KeyAction::Clear));
    assert_eq!((m.focus(), m.selected()), (None, None));
    assert!(!m.key(KeyAction::Clear), "nothing left to clear");
}

#[test]
fn reduced_motion_keeps_keyboard_focus_and_cuts_to_the_selected_file() {
    let mut m = Main::new();
    m.look_at(150, 40.0, 0.0);
    let motion = SessionCommand::SetReducedMotion;
    m.s.apply(motion(true), None).unwrap();
    assert!(m.key(KeyAction::FocusNext));
    assert!(m.key(KeyAction::Select));
    let before = m.camera;
    assert!(m.key(KeyAction::Select));
    assert_ne!(before, m.camera);
    assert!(!m.s.nav().flying());
    assert_eq!((m.focus(), m.selected()), (Some(150), Some(150)));
    m.s.apply(motion(false), None).unwrap();
    assert!(m.key(KeyAction::Up1));
    assert!(m.s.nav().flying());
}

#[test]
fn two_switches_between_three_d_and_two_d() {
    let mut m = Main::new();
    assert_eq!(m.mode(), MapMode::ThreeD);
    assert!(m.key(KeyAction::Toggle2d));
    assert_eq!(m.mode(), MapMode::TwoD);
    assert!(m.key(KeyAction::Toggle2d));
    assert_eq!(m.mode(), MapMode::ThreeD);
}

#[test]
fn a_new_city_without_the_focused_building_drops_the_focus() {
    let mut m = Main::new();
    m.look_at(150, 40.0, 0.0);
    m.key(KeyAction::FocusNext);
    m.s.set_nav_world(Arc::new(world()));
    assert_eq!(m.focus(), Some(150), "still there");
    let empty = atlas_layout::model::Layout::new((10, 10), Vec::new(), Vec::new());
    m.s.set_nav_world(Arc::new(crate::nav::world::NavWorld::new(
        Arc::new(atlas_layout::City::from(&empty)),
        Vec::new(),
        Vec::new(),
    )));
    assert_eq!(m.focus(), None);
}

#[test]
fn a_focus_without_a_plot_is_dropped_by_the_next_arrow() {
    let mut m = Main::new();
    m.look_at(150, 40.0, 0.0);
    // A node the city has no plot for (a relayout kept the id elsewhere).
    let node = Lookup
        .node(&NodeId::from(atlas_core::NodeId(5000)))
        .unwrap();
    let event = m.s.state.set_focus(Some(node));
    m.s.publish(event);
    let before = m.camera;
    assert!(m.key(KeyAction::Move(Dir::Up)), "the focus cleared");
    assert_eq!(m.focus(), None);
    assert_ne!(m.camera, before, "and the arrow panned");
}

#[test]
fn a_click_on_the_map_clears_the_keyboard_focus() {
    // #339: with a building focused, a click left the focus, so the next Tab
    // was the browser's and moved on to a panel. The click starts over.
    let mut m = Main::new();
    m.look_at(150, 40.0, 0.0);
    assert!(m.key(KeyAction::FocusNext));
    assert_eq!(m.focus(), Some(150));
    let mut ctx = NavCtx {
        camera: &mut m.camera,
        view: VIEW,
        now_ms: 100.0,
        map_level: None,
        bounds: (DVec2::ZERO, DVec2::ONE),
    };
    let ground = pick::PointerAction::Select(atlas_render::PickResult::Ground);
    assert!(m.s.pointer(ground, Some(&mut ctx), 100.0));
    assert_eq!(m.focus(), None);
    assert_eq!(m.focus_events(), vec![Some(150), None]);
    // Tab takes the map again.
    assert!(m.key(KeyAction::FocusNext));
    assert!(m.focus().is_some());
}

#[test]
fn double_click_and_go_up_clear_the_focus_too_and_a_repeat_click_reports_it() {
    let mut m = Main::new();
    m.look_at(150, 40.0, 0.0);
    for action in [
        pick::PointerAction::GoUp,
        pick::PointerAction::Select(atlas_render::PickResult::Ground),
    ] {
        assert!(m.key(KeyAction::FocusNext));
        let mut ctx = NavCtx {
            camera: &mut m.camera,
            view: VIEW,
            now_ms: 100.0,
            map_level: None,
            bounds: (DVec2::ZERO, DVec2::ONE),
        };
        // The focus change alone counts as a change, even when nothing else moved.
        assert!(m.s.pointer(action, Some(&mut ctx), 100.0));
        assert_eq!(m.focus(), None);
        m.fly_out();
    }
    // Without a focus a repeat click on empty ground changes nothing.
    let mut ctx = NavCtx {
        camera: &mut m.camera,
        view: VIEW,
        now_ms: 200.0,
        map_level: None,
        bounds: (DVec2::ZERO, DVec2::ONE),
    };
    let ground = pick::PointerAction::Select(atlas_render::PickResult::Ground);
    assert!(!m.s.pointer(ground, Some(&mut ctx), 200.0));
}
