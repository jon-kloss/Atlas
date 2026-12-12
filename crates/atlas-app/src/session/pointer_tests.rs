//! Select and hover through the session with a fake picker and a frame
//! driver (#131): the order the shell runs them in, on the navigation
//! fixture city, with no renderer.

use std::sync::{Arc, Mutex};

use atlas_api::{ApiError, ApiEvent, ErrorCode, NodeId, NodeKind, NodeRef};
use atlas_render::{MapCamera, PickMode, PickResult};
use glam::DVec2;

use super::pick::{Hovering, Picker, Pointing, cpu_pick};
use super::*;
use crate::api::{EventHub, Sink, spawn_hub};
use crate::layout::PxRect;
use crate::native_input::NavKey;
use crate::nav::NavCtx;
use crate::nav::level::fixture::levels;
use crate::nav::world::{NavWorld, fixture::world, world_rect};

type Log = Arc<Mutex<Vec<atlas_api::Envelope>>>;

struct Recorder(Log);
impl Sink for Recorder {
    fn send(&self, e: atlas_api::Envelope) -> bool {
        self.0.lock().unwrap().push(e);
        true
    }
}

/// Ids under 10,000 are files named after their id.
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

const FRAME_MS: f64 = 1000.0 / 60.0;
const VIEW: PxRect = PxRect {
    x: 0,
    y: 0,
    width: 1600,
    height: 1000,
};

/// Answers from the fixture city on the CPU, `delay` frames late.
struct FakePicker {
    world: Arc<NavWorld>,
    camera: MapCamera,
    delay: u32,
    waiting: Vec<(u32, u64, PickResult)>,
    hovers: u32,
}

impl Picker for FakePicker {
    fn pick(&mut self, px: (u32, u32), mode: PickMode, token: u64) {
        if mode == PickMode::Hover {
            self.hovers += 1;
        }
        let at = DVec2::new(f64::from(px.0), f64::from(px.1));
        let r = cpu_pick(&self.world, &self.camera, at);
        self.waiting.push((self.delay, token, r));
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

/// The main thread: session, camera, clock, pointer and picker.
struct Main {
    s: Session,
    hub: EventHub,
    log: Log,
    camera: MapCamera,
    now: f64,
    pointing: Pointing,
    picker: FakePicker,
}

impl Main {
    fn new(delay: u32) -> Main {
        let hub = spawn_hub().unwrap();
        let (mut s, _h) = Session::new(hub.clone(), Arc::new(|| {}));
        s.set_lookup(Box::new(Lookup));
        let w = Arc::new(world());
        s.set_nav_world(w.clone());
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
            pointing: Pointing::default(),
            picker: FakePicker {
                world: w,
                camera,
                delay,
                waiting: Vec::new(),
                hovers: 0,
            },
        }
    }

    /// Frames file `id` filling most of the view.
    fn look_at(&mut self, id: u64) {
        let w = world();
        let slot = w.find(atlas_core::NodeId(id)).unwrap();
        let (min, max) = world_rect(w.rect(slot).unwrap());
        self.camera
            .fit(min - DVec2::splat(30.0), max + DVec2::splat(30.0));
    }

    /// Where file `id`'s centre is on screen.
    fn screen_of(&self, id: u64) -> DVec2 {
        let w = world();
        let slot = w.find(atlas_core::NodeId(id)).unwrap();
        let (min, max) = world_rect(w.rect(slot).unwrap());
        self.camera
            .project(((min + max) * 0.5).extend(0.0))
            .unwrap()
    }

    /// One pass of the frame loop as the shell runs it: clicks, the hover,
    /// the answers, then navigation. Returns the events published in it.
    fn frame(&mut self, clicks: &[(DVec2, bool)], hover: Hovering) -> Vec<ApiEvent> {
        self.now += FRAME_MS;
        let before = self.published();
        self.picker.camera = self.camera;
        for &(at, double) in clicks {
            self.pointing.click(&mut self.picker, at, double);
        }
        let gone = self.pointing.hover(&mut self.picker, hover, self.now);
        let actions = self.pointing.take(&mut self.picker);
        let now = self.now;
        for a in gone.into_iter().chain(actions) {
            let mut ctx = NavCtx {
                camera: &mut self.camera,
                view: VIEW,
                now_ms: now,
                map_level: None,
                bounds: (DVec2::ZERO, DVec2::ONE),
            };
            self.s.pointer(a, Some(&mut ctx), now);
        }
        self.s.flush_hover(now);
        let mut ctx = NavCtx {
            camera: &mut self.camera,
            view: VIEW,
            now_ms: now,
            map_level: None,
            bounds: (DVec2::ZERO, DVec2::ONE),
        };
        self.s.nav_frame(&mut ctx);
        self.events()[before..].to_vec()
    }

    fn step(&mut self, key: NavKey) {
        let mut ctx = NavCtx {
            camera: &mut self.camera,
            view: VIEW,
            now_ms: self.now,
            map_level: None,
            bounds: (DVec2::ZERO, DVec2::ONE),
        };
        self.s.history_step(key, &mut ctx);
    }

    fn events(&self) -> Vec<ApiEvent> {
        self.hub.flush();
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|e| {
                matches!(
                    e.event,
                    ApiEvent::SelectionChanged { .. } | ApiEvent::HoverChanged { .. }
                )
            })
            .map(|e| e.event.clone())
            .collect()
    }

    fn published(&self) -> usize {
        self.events().len()
    }

    fn selected(&self) -> Option<u64> {
        let s = self.s.state().snapshot().selection.as_ref()?;
        Some(s.id.parse().unwrap().0)
    }

    fn fly_out(&mut self) {
        for _ in 0..120 {
            if !self.s.nav().flying() {
                return;
            }
            self.frame(&[], Hovering::Paused);
        }
        panic!("the flight never ended");
    }
}

fn selection(e: &ApiEvent) -> Option<Option<u64>> {
    match e {
        ApiEvent::SelectionChanged { selection } => {
            Some(selection.as_ref().map(|n| n.id.parse().unwrap().0))
        }
        _ => None,
    }
}

#[test]
fn a_click_selects_within_a_frame_of_the_answer() {
    for delay in [0, 2] {
        let mut m = Main::new(delay);
        m.look_at(150);
        let at = m.screen_of(150);
        let mut frames = vec![m.frame(&[(at, false)], Hovering::Away)];
        for _ in 0..delay {
            frames.push(m.frame(&[], Hovering::Away));
        }
        // The answer is taken in frame `delay`, and its event is out in
        // that same frame.
        let sel: Vec<_> = frames
            .iter()
            .map(|f| f.iter().find_map(selection))
            .collect();
        assert_eq!(sel[delay as usize], Some(Some(150)), "{sel:?}");
        assert!(sel[..delay as usize].iter().all(Option::is_none));
        assert_eq!(m.selected(), Some(150));
        // The highlight finds the pick that made it.
        let id = NodeId::from(atlas_core::NodeId(150));
        assert!(matches!(
            m.s.highlight_of(&id, None),
            Some(PickResult::File { .. })
        ));
    }
}

#[test]
fn a_click_on_empty_ground_clears_and_a_double_click_there_goes_up() {
    let mut m = Main::new(0);
    // The west edge of the city: plots of module 20 and the ground beside.
    m.camera
        .fit(DVec2::new(-30.0, -60.0), DVec2::new(30.0, -5.0));
    let file = m.screen_of(100);
    m.frame(&[(file, false)], Hovering::Away);
    assert_eq!(m.selected(), Some(100));
    let ground = m
        .camera
        .project(DVec2::new(-15.0, -30.0).extend(0.0))
        .unwrap();
    let ev = m.frame(&[(ground, false)], Hovering::Away);
    assert_eq!(ev.iter().find_map(selection), Some(None));
    assert_eq!(m.selected(), None);

    // A double-click on the ground goes up one level.
    let level = |m: &mut Main| m.s.nav_mut().level(&m.camera, None);
    let before = level(&mut m);
    m.frame(&[(ground, true)], Hovering::Away);
    assert!(m.s.nav().flying(), "go up starts a flight");
    m.fly_out();
    assert!(level(&mut m) < before, "{before:?}");
}

#[test]
fn a_double_click_on_a_building_zooms_into_it_and_back_returns() {
    let mut m = Main::new(1);
    let fit = m.s.nav().fit_pose(&NavCtx {
        camera: &mut m.camera.clone(),
        view: VIEW,
        now_ms: 0.0,
        map_level: None,
        bounds: (DVec2::ZERO, DVec2::ONE),
    });
    fit.apply(&mut m.camera);
    let start = m.camera;
    let at = m.screen_of(170);
    m.frame(&[(at, false), (at, true)], Hovering::Away);
    m.frame(&[], Hovering::Away);
    assert_eq!(m.selected(), Some(170));
    assert!(m.s.nav().flying(), "zoom into starts a flight");
    m.fly_out();
    assert!(m.camera.distance < start.distance * 0.5);
    // The back side button returns to where the camera was.
    m.step(NavKey::Back);
    m.fly_out();
    assert!((m.camera.distance - start.distance).abs() < 1e-6 * start.distance);
    m.step(NavKey::Forward);
    m.fly_out();
    assert!(m.camera.distance < start.distance * 0.5);
}

#[test]
fn hover_is_published_on_change_at_most_30_a_second_and_never_while_held() {
    let mut m = Main::new(0);
    m.look_at(150);
    let a = m.screen_of(150);
    let b = m.screen_of(151);
    let hovers = |ev: &[ApiEvent]| {
        ev.iter()
            .filter_map(|e| match e {
                ApiEvent::HoverChanged { hover } => {
                    Some(hover.as_ref().map(|n| n.id.parse().unwrap().0))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let mut all = Vec::new();
    // The pointer sweeps back and forth between two buildings every frame
    // for a second, at 60 Hz, with a wiggle inside each.
    for i in 0..60 {
        let p = if i % 2 == 0 { a } else { b } + DVec2::new(f64::from(i % 3), 0.0);
        all.push((m.now, hovers(&m.frame(&[], Hovering::Over(p)))));
    }
    let times: Vec<f64> = all
        .iter()
        .filter(|(_, h)| !h.is_empty())
        .map(|(t, _)| *t)
        .collect();
    assert!(times.len() >= 10, "{}", times.len());
    assert!(times.len() <= 31, "at most 30 a second: {}", times.len());
    for w in times.windows(2) {
        assert!(w[1] - w[0] >= 1000.0 / MAX_HOVER_HZ - 1e-9, "{w:?}");
    }
    // Staying on one building publishes nothing more.
    let calm: Vec<_> = (0..20)
        .map(|_| hovers(&m.frame(&[], Hovering::Over(a))))
        .collect();
    assert!(calm.iter().skip(2).all(Vec::is_empty), "{calm:?}");
    assert_eq!(
        m.s.state()
            .snapshot()
            .hover
            .as_ref()
            .map(|n| n.name.as_str()),
        Some("n150")
    );
    // While a button is held, nothing is asked or published.
    let asked = m.picker.hovers;
    for _ in 0..10 {
        assert!(hovers(&m.frame(&[], Hovering::Paused)).is_empty());
    }
    assert_eq!(m.picker.hovers, asked);
    // Leaving the map clears it once.
    let gone = hovers(&m.frame(&[], Hovering::Away));
    assert_eq!(gone, vec![None]);
    assert!(hovers(&m.frame(&[], Hovering::Away)).is_empty());
    assert!(!m.s.wants_frame());
}
