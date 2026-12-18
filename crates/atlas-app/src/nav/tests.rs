//! The navigator on the fixture city, with no renderer (as `--no-map`):
//! flights, every command, the level checks, history and the frame loop's
//! wake flag.

use std::sync::{Arc, Mutex};

use atlas_api::{ApiEvent, ErrorCode, Location, NavTarget, NodeKind, NodeRef};
use atlas_render::MapCamera;

use super::flight::MAX_FLIGHT_MS;
use super::level::{fixture::levels, to_api};
use super::world::{fixture::world, world_rect};
use super::*;
use crate::api::{EventHub, Sink, spawn_hub};
use crate::session::{Session, SessionCommand, SessionHandle};

/// Every id parses to a node named after it; symbol 9000 lives in file 120.
struct Lookup;
impl NodeLookup for Lookup {
    fn node(&self, id: &NodeId) -> Result<NodeRef, ApiError> {
        let core = id.parse()?;
        if core.0 >= 10_000 {
            return Err(ApiError::new(ErrorCode::NotFound, "no such node"));
        }
        Ok(NodeRef {
            id: id.clone(),
            kind: NodeKind::File,
            name: format!("n{}", core.0),
            path: Some(format!("src/m/n{}.rs", core.0)),
        })
    }
    fn file_of(&self, id: &NodeId) -> Result<Option<atlas_core::NodeId>, ApiError> {
        Ok((id.parse()?.0 == 9000).then_some(atlas_core::NodeId(120)))
    }
}

fn id(n: u64) -> NodeId {
    atlas_core::NodeId(n).into()
}

const FRAME_MS: f64 = 1000.0 / 60.0;

/// A visible map area that leaves room for panels on the left and top.
const VIEW: PxRect = PxRect {
    x: 300,
    y: 60,
    width: 1300,
    height: 940,
};

/// A navigator over the fixture city and its scene, and the main thread's
/// camera and clock.
struct Rig {
    nav: Navigator,
    camera: MapCamera,
    now: f64,
    selection: Option<NodeId>,
}

impl Rig {
    fn new() -> Rig {
        let mut nav = Navigator::default();
        nav.set_world(Arc::new(world()));
        nav.set_scene(levels().data);
        let mut camera = MapCamera::default();
        camera.set_viewport(1600, 1000);
        let mut rig = Rig {
            nav,
            camera,
            now: 0.0,
            selection: None,
        };
        let nav = std::mem::take(&mut rig.nav);
        let pose = nav.fit_pose(&rig.ctx_ref());
        rig.nav = nav;
        pose.apply(&mut rig.camera);
        rig
    }

    fn ctx_ref(&mut self) -> NavCtx<'_> {
        NavCtx {
            camera: &mut self.camera,
            view: VIEW,
            now_ms: self.now,
            map_level: None,
            bounds: (DVec2::ZERO, DVec2::ONE),
        }
    }

    fn cmd(&mut self, c: NavCommand) -> Result<Outcome, ApiError> {
        let sel = self.selection.clone();
        let mut nav = std::mem::take(&mut self.nav);
        let r = nav.command(&c, &mut self.ctx_ref(), sel, &Lookup);
        self.nav = nav;
        if let Ok(Outcome {
            restore_selection: Some(s),
        }) = &r
        {
            self.selection = s.clone();
        }
        r
    }

    /// Frames at 60 Hz until the flight ends; returns how long it flew.
    fn fly(&mut self) -> f64 {
        let start = self.now;
        while self.nav.flying() {
            self.now += FRAME_MS;
            let sel = self.selection.clone();
            let mut nav = std::mem::take(&mut self.nav);
            nav.frame(&mut self.ctx_ref(), sel);
            self.nav = nav;
            assert!(self.now - start < 2000.0, "a flight that never ends");
        }
        self.now - start
    }

    fn go(&mut self, c: NavCommand) -> f64 {
        self.cmd(c).unwrap();
        self.fly()
    }

    fn level(&mut self) -> ZoomLevel {
        levels().at(&self.camera)
    }

    fn located(&self) -> locate::Located {
        self.nav.locate(&self.camera, VIEW)
    }
}

fn fly_to(n: u64, level: Option<atlas_api::ZoomLevel>) -> NavCommand {
    NavCommand::FlyTo(NavTarget { node: id(n), level })
}

#[test]
fn every_flight_ends_within_900_ms_on_its_target() {
    let mut rig = Rig::new();
    for n in [100, 210, 11, 22, 150, 100] {
        rig.cmd(fly_to(n, None)).unwrap();
        let (to, _) = rig.nav.flight.unwrap();
        let took = rig.fly();
        assert!(took <= MAX_FLIGHT_MS + FRAME_MS, "{n}: {took} ms");
        assert_eq!(Pose::of(&rig.camera), to.to, "lands exactly");
    }
}

#[test]
fn reduced_motion_lands_on_the_same_poses_without_a_frame_of_travel() {
    let mut animated = Rig::new();
    let mut cut = Rig::new();
    cut.nav.set_reduced_motion(true);
    // Tours use FitAll and FlyTo with a level. Previews restore the pose
    // without adding to history. Back and forward still visit each stop.
    for command in [
        fly_to(120, None),
        NavCommand::Reveal(id(210)),
        NavCommand::EndPreview { restore: true },
        NavCommand::ZoomInto(id(120)),
        NavCommand::JumpToLevel(to_api(ZoomLevel::Modules)),
        NavCommand::FitAll,
        fly_to(150, Some(to_api(ZoomLevel::Files))),
        NavCommand::HistoryBack,
        NavCommand::HistoryForward,
    ] {
        animated.go(command.clone());
        cut.cmd(command.clone()).unwrap();
        assert!(!cut.nav.flying(), "{command:?}");
        assert_eq!(Pose::of(&cut.camera), Pose::of(&animated.camera));
        let history = animated.nav.history().back_len();
        assert_eq!(cut.nav.history().back_len(), history);
    }
}

#[test]
fn a_live_motion_change_lands_once_and_survives_a_new_repository() {
    let mut rig = Rig::new();
    rig.cmd(fly_to(200, None)).unwrap();
    let end = rig.nav.destination().unwrap();
    rig.nav.set_reduced_motion(true);
    assert_eq!(rig.fly(), FRAME_MS);
    assert_eq!(Pose::of(&rig.camera), end);
    assert_eq!(rig.nav.history().back_len(), 1);
    rig.nav.clear();
    rig.nav.set_world(Arc::new(world()));
    assert_eq!(rig.go(NavCommand::FitAll), 0.0);
    rig.nav.set_reduced_motion(false);
    assert!(rig.go(fly_to(120, None)) > 0.0);
}

#[test]
fn user_input_cancels_a_flight_at_once() {
    let mut rig = Rig::new();
    rig.cmd(fly_to(200, None)).unwrap();
    rig.now += 3.0 * FRAME_MS;
    let sel = rig.selection.clone();
    let mut nav = std::mem::take(&mut rig.nav);
    nav.frame(&mut rig.ctx_ref(), sel.clone());
    let mid = rig.camera;
    nav.user_moved(&mid, rig.now, sel);
    rig.nav = nav;
    assert!(!rig.nav.flying());
    rig.fly();
    assert_eq!(rig.camera, mid, "nothing moves after the input");
}

#[test]
fn jump_to_level_ends_on_each_level() {
    let mut rig = Rig::new();
    rig.go(fly_to(120, None));
    // Coarse to fine, then back up, so each level is reached from both
    // sides.
    let order = [
        ZoomLevel::Systems,
        ZoomLevel::Modules,
        ZoomLevel::Files,
        ZoomLevel::Symbols,
        ZoomLevel::Code,
        ZoomLevel::Symbols,
        ZoomLevel::Files,
        ZoomLevel::Modules,
        ZoomLevel::Systems,
    ];
    for level in order {
        rig.go(NavCommand::JumpToLevel(to_api(level)));
        assert_eq!(rig.level(), level);
        assert_eq!(levels().both_ways(&rig.camera), (level, level));
        assert_eq!(rig.nav.level(&rig.camera, None), level);
    }
}

#[test]
fn a_small_project_jumps_to_the_nearest_level_it_has() {
    let mut rig = Rig::new();
    // Pretend the project opens at Files (under 30 files).
    rig.nav.levels.as_mut().unwrap().floor = ZoomLevel::Files;
    rig.go(NavCommand::JumpToLevel(atlas_api::ZoomLevel::Systems));
    let mut l = rig.nav.levels.clone().unwrap();
    l.floor = ZoomLevel::Files;
    assert_eq!(l.at(&rig.camera), ZoomLevel::Files);
}

#[test]
fn fly_to_a_file_frames_its_plot_inside_the_visible_area() {
    let mut rig = Rig::new();
    for n in [100u64, 165, 218] {
        rig.go(fly_to(n, None));
        let w = rig.nav.world().unwrap().clone();
        let (min, max) = world_rect(w.rect(w.find(atlas_core::NodeId(n)).unwrap()).unwrap());
        for p in [min, max, DVec2::new(min.x, max.y), DVec2::new(max.x, min.y)] {
            let s = rig.camera.project(p.extend(0.0)).unwrap();
            assert!(VIEW.contains(s.x, s.y), "{n}: {p} at {s}");
        }
        assert_eq!(rig.located().file, Some(atlas_core::NodeId(n)));
        assert_eq!(rig.level(), ZoomLevel::Symbols);
    }
}

#[test]
fn unknown_nodes_and_no_repository() {
    let mut rig = Rig::new();
    let err = rig.cmd(fly_to(9999, None)).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    let err = rig
        .cmd(NavCommand::ZoomInto(NodeId("bad".into())))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert!(!rig.nav.flying());

    rig.nav.clear();
    let err = rig.cmd(fly_to(100, None)).unwrap_err();
    assert_eq!(err.code, ErrorCode::NoRepository);
    let err = rig
        .cmd(NavCommand::JumpToLevel(atlas_api::ZoomLevel::Files))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NoRepository);
    // Without a city these still work: fit frames the bounds given.
    for c in [
        NavCommand::FitAll,
        NavCommand::SetHeading(1.0),
        NavCommand::PanTo([3.0, 4.0]),
        NavCommand::HistoryBack,
        NavCommand::HistoryForward,
    ] {
        rig.go(c);
    }
}

#[test]
fn go_up_climbs_one_level_and_stops_at_the_top() {
    let mut rig = Rig::new();
    rig.go(fly_to(120, None));
    assert_eq!(rig.level(), ZoomLevel::Symbols);
    for expect in [ZoomLevel::Files, ZoomLevel::Modules, ZoomLevel::Systems] {
        rig.go(NavCommand::GoUp);
        assert_eq!(rig.level(), expect);
    }
    let before = rig.camera;
    rig.cmd(NavCommand::GoUp).unwrap();
    assert!(!rig.nav.flying(), "nothing above Systems");
    assert_eq!(rig.camera, before);
}

#[test]
fn zoom_into_goes_one_step_deeper_and_a_symbol_to_code() {
    let mut rig = Rig::new();
    rig.go(NavCommand::ZoomInto(id(10)));
    assert_eq!(rig.level(), ZoomLevel::Modules);
    rig.go(NavCommand::ZoomInto(id(21)));
    assert_eq!(rig.level(), ZoomLevel::Files);
    rig.go(NavCommand::ZoomInto(id(170)));
    assert_eq!(rig.level(), ZoomLevel::Symbols);
    rig.go(NavCommand::ZoomInto(id(170)));
    assert_eq!(rig.level(), ZoomLevel::Code);
    // A symbol: its file at Code.
    rig.go(NavCommand::FitAll);
    rig.go(NavCommand::ZoomInto(id(9000)));
    assert_eq!(rig.level(), ZoomLevel::Code);
    assert_eq!(rig.located().file, Some(atlas_core::NodeId(120)));
    // fly_to a symbol frames its file at Symbols.
    rig.go(NavCommand::FitAll);
    rig.go(fly_to(9000, None));
    assert_eq!(rig.located().file, Some(atlas_core::NodeId(120)));
    assert_eq!(rig.level(), ZoomLevel::Symbols);
}

#[test]
fn fly_to_with_a_level() {
    let mut rig = Rig::new();
    // A file at Files: its module is framed.
    rig.go(fly_to(150, Some(atlas_api::ZoomLevel::Files)));
    assert_eq!(rig.level(), ZoomLevel::Files);
    assert_eq!(rig.located().module, Some(atlas_core::NodeId(21)));
    rig.go(fly_to(150, Some(atlas_api::ZoomLevel::Code)));
    assert_eq!(rig.level(), ZoomLevel::Code);
    assert_eq!(rig.located().file, Some(atlas_core::NodeId(150)));
}

#[test]
fn history_walks_back_and_forward_and_a_new_place_clears_forward() {
    let mut rig = Rig::new();
    let start = Pose::of(&rig.camera);
    let mut places = vec![start];
    for n in [100, 150, 200] {
        rig.go(fly_to(n, None));
        places.push(Pose::of(&rig.camera));
    }
    for want in places.iter().rev().skip(1) {
        rig.go(NavCommand::HistoryBack);
        assert!(Pose::of(&rig.camera).same_place(want));
    }
    // Nothing behind the start.
    rig.cmd(NavCommand::HistoryBack).unwrap();
    assert!(!rig.nav.flying());
    for want in places.iter().skip(1) {
        rig.go(NavCommand::HistoryForward);
        assert!(Pose::of(&rig.camera).same_place(want));
    }
    rig.go(NavCommand::HistoryBack);
    rig.go(NavCommand::HistoryBack);
    assert_eq!(rig.nav.history().forward_len(), 2);
    rig.go(fly_to(110, None));
    assert_eq!(rig.nav.history().forward_len(), 0);
    rig.cmd(NavCommand::HistoryForward).unwrap();
    assert!(!rig.nav.flying());
}

#[test]
fn history_restores_the_selection_of_a_place() {
    let mut rig = Rig::new();
    rig.go(fly_to(100, None));
    let cam = rig.camera;
    rig.nav.selection_changed(&cam, None, Some(id(100)));
    rig.selection = Some(id(100));
    rig.go(fly_to(200, None));
    rig.nav
        .selection_changed(&rig.camera.clone(), Some(id(100)), None);
    rig.selection = None;
    let out = rig.cmd(NavCommand::HistoryBack).unwrap();
    assert_eq!(out.restore_selection, Some(Some(id(100))));
    rig.fly();
}

#[test]
fn a_manual_move_that_rests_is_a_place() {
    let mut rig = Rig::new();
    rig.go(fly_to(100, None));
    let before = rig.camera;
    rig.nav.user_moved(&before, rig.now, None);
    rig.camera.target.x += 150.0;
    // A second later, at the next command, the rest counts.
    rig.now += 1500.0;
    rig.go(NavCommand::HistoryBack);
    assert!(Pose::of(&rig.camera).same_place(&Pose::of(&before)));
}

#[test]
fn set_heading_turns_north_in_one_flight() {
    let mut rig = Rig::new();
    rig.camera.heading = 350f64.to_radians();
    rig.cmd(NavCommand::SetHeading(0.0)).unwrap();
    assert!(rig.nav.flying());
    let took = rig.fly();
    assert!(took <= MAX_FLIGHT_MS + FRAME_MS);
    assert_eq!(rig.camera.heading, 0.0);
    let err = rig.cmd(NavCommand::SetHeading(f64::NAN)).unwrap_err();
    assert_eq!(err.code, ErrorCode::Refused);
}

#[test]
fn pan_to_moves_at_once() {
    let mut rig = Rig::new();
    rig.cmd(fly_to(200, None)).unwrap();
    rig.cmd(NavCommand::PanTo([12.5, -40.0])).unwrap();
    assert!(!rig.nav.flying(), "a pan stops a flight");
    assert_eq!(rig.camera.target, DVec2::new(12.5, -40.0));
    let err = rig
        .cmd(NavCommand::PanTo([f64::INFINITY, 0.0]))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Refused);
}

#[test]
fn fit_all_frames_the_city() {
    let mut rig = Rig::new();
    rig.go(fly_to(120, None));
    rig.go(NavCommand::FitAll);
    assert_eq!(rig.level(), ZoomLevel::Systems);
    let (min, max) = world_rect(rig.nav.world().unwrap().city_rect());
    for p in [min, max] {
        let s = rig.camera.project(p.extend(0.0)).unwrap();
        assert!(VIEW.contains(s.x, s.y), "{p} at {s}");
    }
}

// The session around the navigator: commands from the API, location
// events and the frame loop's wake flag.

type Log = Arc<Mutex<Vec<atlas_api::Envelope>>>;

struct Recorder(Log);
impl Sink for Recorder {
    fn send(&self, e: atlas_api::Envelope) -> bool {
        self.0.lock().unwrap().push(e);
        true
    }
}

fn session() -> (Session, SessionHandle, EventHub, Log) {
    let hub = spawn_hub().unwrap();
    let (mut s, h) = Session::new(hub.clone(), Arc::new(|| {}));
    s.set_lookup(Box::new(Lookup));
    s.set_nav_world(Arc::new(world()));
    s.nav_mut().set_scene(levels().data);
    let log = Log::default();
    hub.subscribe("main", Recorder(log.clone())).unwrap();
    (s, h, hub, log)
}

/// The main thread's state for the session tests.
struct Main {
    camera: MapCamera,
    now: f64,
    /// Frames the loop would have drawn.
    frames: u32,
}

impl Main {
    fn new() -> Main {
        let mut camera = MapCamera::default();
        camera.set_viewport(1600, 1000);
        Main {
            camera,
            now: 0.0,
            frames: 0,
        }
    }

    fn ctx(&mut self) -> NavCtx<'_> {
        NavCtx {
            camera: &mut self.camera,
            view: VIEW,
            now_ms: self.now,
            map_level: None,
            bounds: (DVec2::ZERO, DVec2::ONE),
        }
    }

    /// One pass of the frame loop as the shell runs it.
    fn frame(&mut self, s: &mut Session) {
        s.drain_with(Some(&mut self.ctx()));
        s.nav_frame(&mut self.ctx());
        s.map_camera(&self.camera, self.now);
    }

    /// Runs `command` from another thread while this one plays the main
    /// thread, then frames while the session wants them, at 60 Hz.
    fn call(
        &mut self,
        s: &mut Session,
        h: &SessionHandle,
        command: SessionCommand,
    ) -> Result<(), ApiError> {
        let handle = h.clone();
        let caller = std::thread::spawn(move || handle.call(command));
        while !caller.is_finished() {
            s.drain_with(Some(&mut self.ctx()));
            std::thread::yield_now();
        }
        let r = caller.join().unwrap();
        self.frames = 0;
        loop {
            self.now += FRAME_MS;
            self.frame(s);
            self.frames += 1;
            if !s.wants_frame() {
                break;
            }
            assert!(self.frames < 200, "the loop never went idle");
        }
        r
    }
}

fn locations(hub: &EventHub, log: &Log) -> Vec<Location> {
    hub.flush();
    log.lock()
        .unwrap()
        .iter()
        .filter_map(|e| match &e.event {
            ApiEvent::LocationChanged { location } => Some((**location).clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_first_cut_owns_the_camera_even_when_insets_change_in_the_same_frame() {
    let (tx, rx) = std::sync::mpsc::channel();
    let wake = Arc::new(move || tx.send(()).unwrap());
    let (mut s, h) = Session::new(spawn_hub().unwrap(), wake);
    s.set_lookup(Box::new(Lookup));
    s.set_nav_world(Arc::new(world()));
    s.nav_mut().set_scene(levels().data);
    let mut main = Main::new();
    let mut callers = Vec::new();
    for command in [
        SessionCommand::SetReducedMotion(true),
        SessionCommand::Nav(fly_to(150, None)),
        SessionCommand::SetMapInsets(atlas_api::MapInsets {
            right: 420,
            ..Default::default()
        }),
    ] {
        let handle = h.clone();
        callers.push(std::thread::spawn(move || handle.call(command)));
        rx.recv().unwrap();
    }
    let before = main.camera;
    let (dirty, commanded) = s.drain_for_frame(&mut main.ctx(), &before);
    for caller in callers {
        caller.join().unwrap().unwrap();
    }
    assert!(dirty && commanded);
    assert_eq!(s.state().snapshot().insets.right, 420);
    assert_ne!(main.camera, before);
    assert!(!s.nav().flying());
}

#[test]
fn the_loop_goes_idle_when_a_flight_ends() {
    let (mut s, h, _hub, _log) = session();
    let mut main = Main::new();
    main.call(&mut s, &h, SessionCommand::Nav(fly_to(150, None)))
        .unwrap();
    // A flight of at most 900 ms at 60 Hz, then one frame to send the last
    // camera position.
    assert!(main.frames >= 2 && main.frames <= 56, "{}", main.frames);
    assert!(!s.wants_frame());
    // Nothing moves: the next frames ask for nothing.
    for _ in 0..30 {
        main.now += FRAME_MS;
        main.frame(&mut s);
        assert!(!s.wants_frame());
    }
}

#[test]
fn location_names_the_centre_and_is_published_only_on_change() {
    let (mut s, h, hub, log) = session();
    let mut main = Main::new();
    main.call(&mut s, &h, SessionCommand::Nav(fly_to(170, None)))
        .unwrap();
    let all = locations(&hub, &log);
    let last = all.last().unwrap();
    assert_eq!(last.level, atlas_api::ZoomLevel::Symbols);
    assert_eq!(last.unit.as_ref().unwrap().id, id(10));
    assert_eq!(last.module.as_ref().unwrap().id, id(21));
    assert_eq!(last.file.as_ref().unwrap().id, id(170));
    assert_eq!(last.symbol, None);
    assert!(
        all.windows(2).all(|w| w[0] != w[1]),
        "an event only when a field changed"
    );
    let n = all.len();
    for _ in 0..20 {
        main.now += FRAME_MS;
        main.frame(&mut s);
    }
    assert_eq!(locations(&hub, &log).len(), n, "still camera, no events");
    assert_eq!(hub.snapshot().unwrap().location, *last);
}

#[test]
fn every_command_works_through_the_session_without_a_renderer() {
    let (mut s, h, hub, _log) = session();
    let mut main = Main::new();
    let commands = [
        NavCommand::FitAll,
        fly_to(100, None),
        NavCommand::JumpToLevel(atlas_api::ZoomLevel::Files),
        NavCommand::GoUp,
        NavCommand::ZoomInto(id(22)),
        NavCommand::SetHeading(1.0),
        NavCommand::PanTo([50.0, -50.0]),
        NavCommand::HistoryBack,
        NavCommand::HistoryForward,
    ];
    for c in commands {
        main.call(&mut s, &h, SessionCommand::Nav(c.clone()))
            .unwrap_or_else(|e| panic!("{c:?}: {e}"));
        assert!(!s.wants_frame());
    }
    // Camera events leave out changes under a thousandth of a cell.
    let c = hub.snapshot().unwrap().camera.centre;
    assert!(
        (c[0] - 50.0).abs() < 1e-3 && (c[1] + 50.0).abs() < 1e-3,
        "{c:?}"
    );
    // Without the camera (no frame context) a navigation command is busy.
    let caller = {
        let h = h.clone();
        std::thread::spawn(move || h.call(SessionCommand::Nav(NavCommand::GoUp)))
    };
    while !caller.is_finished() {
        s.drain();
        std::thread::yield_now();
    }
    assert_eq!(caller.join().unwrap().unwrap_err().code, ErrorCode::Busy);
}

#[test]
fn a_history_step_restores_the_selection() {
    let (mut s, h, hub, _log) = session();
    let mut main = Main::new();
    main.call(&mut s, &h, SessionCommand::Nav(fly_to(100, None)))
        .unwrap();
    main.call(&mut s, &h, SessionCommand::Select(id(100)))
        .unwrap();
    main.call(&mut s, &h, SessionCommand::Nav(fly_to(200, None)))
        .unwrap();
    main.call(&mut s, &h, SessionCommand::ClearSelection)
        .unwrap();
    main.call(&mut s, &h, SessionCommand::Nav(NavCommand::HistoryBack))
        .unwrap();
    // The place before clearing: file 200's view with 100 still selected.
    assert_eq!(
        hub.snapshot().unwrap().selection.map(|n| n.id),
        Some(id(100))
    );
    main.call(&mut s, &h, SessionCommand::Nav(NavCommand::HistoryBack))
        .unwrap();
    assert_eq!(
        hub.snapshot().unwrap().selection.map(|n| n.id),
        Some(id(100))
    );
    assert_eq!(s.nav().history().forward_len(), 2);
}

#[test]
fn a_navigation_cut_short_by_another_is_still_a_place() {
    let mut rig = Rig::new();
    rig.cmd(fly_to(100, None)).unwrap();
    rig.now += FRAME_MS;
    rig.cmd(fly_to(200, None)).unwrap();
    rig.fly();
    rig.go(NavCommand::HistoryBack);
    assert_eq!(rig.located().file, Some(atlas_core::NodeId(100)));
}

#[test]
fn back_during_a_flight_keeps_the_last_place_and_the_destination() {
    let mut rig = Rig::new();
    rig.go(fly_to(100, None)); // A
    rig.go(fly_to(150, None)); // B
    rig.cmd(fly_to(200, None)).unwrap(); // toward C
    rig.now += 2.0 * FRAME_MS;
    let mut nav = std::mem::take(&mut rig.nav);
    nav.frame(&mut rig.ctx_ref(), None);
    rig.nav = nav;
    rig.go(NavCommand::HistoryBack);
    assert_eq!(
        rig.located().file,
        Some(atlas_core::NodeId(150)),
        "B, not A"
    );
    rig.go(NavCommand::HistoryForward);
    assert_eq!(rig.located().file, Some(atlas_core::NodeId(200)), "C");
}

#[test]
fn back_after_an_unrecorded_pan_returns_to_the_last_place() {
    let mut rig = Rig::new();
    rig.go(fly_to(100, None));
    rig.go(fly_to(150, None));
    let at_b = Pose::of(&rig.camera);
    rig.cmd(NavCommand::PanTo([
        rig.camera.target.x + 0.5,
        rig.camera.target.y,
    ]))
    .unwrap();
    rig.go(NavCommand::HistoryBack);
    assert!(Pose::of(&rig.camera).same_place(&at_b));
    // A second step back from a history flight in progress does not lose
    // the forward list.
    rig.cmd(NavCommand::HistoryBack).unwrap();
    rig.cmd(NavCommand::HistoryBack).unwrap();
    rig.fly();
    assert_eq!(rig.nav.history().forward_len(), 3);
}

#[test]
fn laying_out_a_city_publishes_the_levels_it_has() {
    let (mut s, _h, _hub, _log) = session();
    s.set_repo(Some(atlas_api::RepoInfo {
        name: "r".into(),
        branch: None,
        detached_at: None,
        root_label: "r".into(),
        levels: Vec::new(),
        git: atlas_api::GitState::None,
    }));
    s.set_nav_world(Arc::new(world()));
    let levels = s.state().snapshot().repo.clone().unwrap().levels;
    let floor = opening_level(world().file_count());
    assert_eq!(levels, super::level::levels_from(floor));
    assert_eq!(
        levels.len(),
        5,
        "a city of 30 files or more has every level"
    );
}

#[test]
fn small_projects_skip_the_coarse_levels() {
    use super::level::levels_from;
    use atlas_api::ZoomLevel as L;
    assert_eq!(levels_from(opening_level(1)), [L::Symbols, L::Code]);
    assert_eq!(
        levels_from(opening_level(29)),
        [L::Files, L::Symbols, L::Code]
    );
    assert_eq!(levels_from(opening_level(30)).len(), 5);
}

#[test]
fn a_later_repository_update_keeps_the_levels_of_the_laid_out_city() {
    let (mut s, _h, _hub, _log) = session();
    let mut info = atlas_api::RepoInfo {
        name: "r".into(),
        branch: None,
        detached_at: None,
        root_label: "r".into(),
        levels: atlas_api::RepoInfo::all_levels(),
        git: atlas_api::GitState::None,
    };
    s.set_repo(Some(info.clone()));
    s.set_nav_world(Arc::new(world()));
    let want = super::level::levels_from(opening_level(world().file_count()));
    info.git = atlas_api::GitState::Full;
    info.levels = Vec::new();
    s.set_repo(Some(info));
    assert_eq!(s.state().snapshot().repo.clone().unwrap().levels, want);
}

/// #319: a pan at a fixed distance across the city and 40 cells past its
/// edges, as a minimap drag does. Where the building nearest the centre is
/// smaller or farther than the one the level was set on, SDD 4.2 steps
/// back from Symbols to Files; nothing drops it further. Empty ground with
/// no building in view (between the fixture's rows, past the edge) holds
/// the level.
#[test]
fn a_pan_never_drops_the_level_past_the_centre_rule() {
    let mut rig = Rig::new();
    rig.go(fly_to(120, None));
    rig.go(NavCommand::JumpToLevel(to_api(ZoomLevel::Symbols)));
    let distance = rig.camera.distance;
    assert_eq!(rig.nav.level(&rig.camera.clone(), None), ZoomLevel::Symbols);
    let mut empty = 0;
    for row in (-40..=280).step_by(20) {
        for col in (-40..=440).step_by(20) {
            let at = [f64::from(col), -f64::from(row)];
            rig.cmd(NavCommand::PanTo(at)).unwrap();
            assert_eq!(rig.camera.distance, distance, "a pan keeps the distance");
            let level = rig.nav.level(&rig.camera.clone(), None);
            let probe = levels().probe(&rig.camera);
            empty += usize::from(probe.median_building_px.is_nan());
            assert!(level >= ZoomLevel::Files, "{at:?}: {level:?} {probe:?}");
        }
    }
    assert!(empty > 0, "some views have no building in them");
}

// Tilt follows zoom (#133).

impl Rig {
    /// Turns tilt-follows-zoom on, as the shell does each frame.
    fn follow_zoom(&mut self) -> auto_tilt::TiltCurve {
        let curve = self.nav.tilt_curve(&self.camera, VIEW).expect("a city");
        self.nav.set_auto_tilt(Some(curve));
        curve
    }
}

#[test]
fn flights_land_on_the_tilt_curve_while_it_is_on() {
    let mut rig = Rig::new();
    let curve = rig.follow_zoom();
    rig.go(NavCommand::FitAll);
    assert!((rig.camera.tilt - auto_tilt::FAR_TILT).abs() < 1e-9);
    assert_eq!(rig.level(), ZoomLevel::Systems);
    for n in [11u64, 21] {
        rig.go(fly_to(n, None));
        let want = curve.tilt_for(rig.camera.distance);
        assert!((rig.camera.tilt - want).abs() < 1e-9, "{n}");
    }
    // Closer is lower, farther is steeper.
    let module = rig.camera.tilt;
    rig.go(NavCommand::FitAll);
    assert!(rig.camera.tilt < module);
    // Code keeps its facade view.
    rig.go(fly_to(150, Some(atlas_api::ZoomLevel::Code)));
    assert!((rig.camera.tilt - target::CODE_TILT).abs() < 1e-9);
}

#[test]
fn flights_keep_the_tilt_once_the_user_set_it() {
    let mut rig = Rig::new();
    rig.follow_zoom();
    rig.nav.set_auto_tilt(None);
    rig.camera.set_tilt(0.33);
    rig.go(NavCommand::FitAll);
    assert!((rig.camera.tilt - 0.33).abs() < 1e-9);
    rig.go(fly_to(21, None));
    assert!((rig.camera.tilt - 0.33).abs() < 1e-9);
}

#[test]
fn the_tilt_curve_is_kept_until_the_city_or_view_changes() {
    let mut rig = Rig::new();
    let a = rig.nav.tilt_curve(&rig.camera, VIEW).unwrap();
    assert_eq!(rig.nav.tilt_curve(&rig.camera, VIEW), Some(a));
    rig.camera.set_viewport(800, 500);
    let b = rig.nav.tilt_curve(&rig.camera, VIEW).unwrap();
    assert_ne!(a, b);
    rig.nav.set_world(Arc::new(world()));
    assert_eq!(rig.nav.tilt_curve(&rig.camera, VIEW), Some(b));
    rig.nav.clear();
    assert_eq!(rig.nav.tilt_curve(&rig.camera, VIEW), None);
}

#[test]
fn reveal_moves_only_for_a_node_off_screen_and_records_no_place() {
    let mut rig = Rig::new();
    rig.go(fly_to(120, None));
    let back = rig.nav.history().back_len();
    // On screen: nothing moves.
    let here = rig.camera;
    rig.cmd(NavCommand::Reveal(id(120))).unwrap();
    assert!(!rig.nav.flying());
    assert_eq!(rig.camera, here);
    // A symbol is revealed by its file, which is on screen.
    rig.cmd(NavCommand::Reveal(id(9000))).unwrap();
    assert!(!rig.nav.flying());
    // Off screen: a flight that keeps the distance, heading and tilt and
    // ends with the plot's centre in view.
    let far = 210;
    let (min, max) = {
        let world = rig.nav.world().unwrap();
        let slot = world.find(atlas_core::NodeId(far)).unwrap();
        world_rect(world.rect(slot).unwrap())
    };
    let centre = (min + max) * 0.5;
    assert!(
        !crate::session::focus::in_view(&rig.camera, VIEW, centre),
        "the test needs a plot off screen"
    );
    rig.go(NavCommand::Reveal(id(far)));
    assert!(crate::session::focus::in_view(&rig.camera, VIEW, centre));
    assert_eq!(rig.camera.distance, here.distance);
    assert_eq!(rig.camera.heading, here.heading);
    assert_eq!(rig.camera.tilt, here.tilt);
    // A preview is not a place: Back still returns to where the last
    // navigation started.
    assert_eq!(rig.nav.history().back_len(), back);
    assert_eq!(
        rig.cmd(NavCommand::Reveal(id(20_000))).unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[test]
fn a_preview_lights_the_hover_and_none_ends_it() {
    let (mut s, h, hub, log) = session();
    let mut main = Main::new();
    main.call(&mut s, &h, SessionCommand::Nav(fly_to(120, None)))
        .unwrap();
    main.call(
        &mut s,
        &h,
        SessionCommand::Preview {
            node: Some(id(150)),
            restore: false,
        },
    )
    .unwrap();
    assert_eq!(
        s.state().snapshot().hover.as_ref().map(|n| n.id.clone()),
        Some(id(150))
    );
    main.call(
        &mut s,
        &h,
        SessionCommand::Preview {
            node: None,
            restore: false,
        },
    )
    .unwrap();
    assert_eq!(s.state().snapshot().hover, None);
    let err = main
        .call(
            &mut s,
            &h,
            SessionCommand::Preview {
                node: Some(id(20_000)),
                restore: false,
            },
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    hub.flush();
    let hovers: Vec<Option<NodeId>> = log
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match &e.event {
            ApiEvent::HoverChanged { hover } => Some(hover.as_ref().map(|n| n.id.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(hovers, vec![Some(id(150)), None]);
    // A preview is not a place in the history.
    assert_eq!(s.nav_mut().history().back_len(), 1);
}

#[test]
fn ending_a_preview_with_restore_flies_back_and_without_stays() {
    let mut rig = Rig::new();
    rig.go(fly_to(120, None));
    let home = Pose::of(&rig.camera);
    let back = rig.nav.history().back_len();
    // Two previews that move, then Esc: back where the box opened.
    rig.go(NavCommand::Reveal(id(210)));
    let first = Pose::of(&rig.camera);
    assert!(!first.same_place(&home));
    rig.go(NavCommand::Reveal(id(11)));
    rig.go(NavCommand::EndPreview { restore: true });
    assert!(Pose::of(&rig.camera).same_place(&home));
    assert_eq!(rig.nav.history().back_len(), back);
    // Ending again does nothing: home was forgotten.
    let here = rig.camera;
    rig.cmd(NavCommand::EndPreview { restore: true }).unwrap();
    assert!(!rig.nav.flying());
    assert_eq!(rig.camera, here);
    // Enter: the preview ends without restore and the camera stays.
    rig.go(NavCommand::Reveal(id(210)));
    let there = rig.camera;
    rig.go(NavCommand::EndPreview { restore: false });
    assert_eq!(rig.camera, there);
    // A navigation during a preview forgets home too.
    rig.go(fly_to(120, None));
    rig.go(NavCommand::Reveal(id(210)));
    rig.go(fly_to(150, None));
    let after = rig.camera;
    rig.go(NavCommand::EndPreview { restore: true });
    assert_eq!(rig.camera, after);
}

#[test]
fn a_preview_during_a_navigation_keeps_its_place_and_returns_to_it() {
    let mut rig = Rig::new();
    rig.go(fly_to(120, None));
    let back = rig.nav.history().back_len();
    // Enter on a result starts a flight; a preview cuts it short.
    rig.cmd(fly_to(150, None)).unwrap();
    let (going, _) = rig.nav.flight.unwrap();
    rig.now += 3.0 * FRAME_MS;
    let sel = rig.selection.clone();
    let mut nav = std::mem::take(&mut rig.nav);
    nav.frame(&mut rig.ctx_ref(), sel);
    rig.nav = nav;
    rig.go(NavCommand::Reveal(id(210)));
    // The navigation's destination is a place, and Esc returns there.
    assert_eq!(rig.nav.history().back_len(), back + 1);
    rig.go(NavCommand::EndPreview { restore: true });
    assert!(Pose::of(&rig.camera).same_place(&going.to));
}
