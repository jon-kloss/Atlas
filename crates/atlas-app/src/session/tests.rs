//! The session against a real event hub: commands, coalescing, idle and the
//! shared fixture read by the web reducer's test.

use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;

use atlas_api::{
    ApiError, ApiEvent, CameraSummary, Envelope, ErrorCode, LensId, MapInsets, MapMode, NodeId,
    NodeKind, NodeRef, Snapshot, Theme,
};
use serde::{Deserialize, Serialize};

use super::*;
use crate::api::{EventHub, Sink, spawn_hub};

type Log = Arc<Mutex<Vec<Envelope>>>;

struct Recorder(Log);
impl Sink for Recorder {
    fn send(&self, e: Envelope) -> bool {
        self.0.lock().unwrap().push(e);
        true
    }
}

fn subscribe(hub: &EventHub, key: &str) -> (Snapshot, Log) {
    let log = Log::default();
    let snap = hub.subscribe(key, Recorder(log.clone())).unwrap();
    (snap, log)
}

/// The snapshot with every later event applied: what a webview's store
/// holds.
fn mirror(snap: &Snapshot, log: &Log) -> Snapshot {
    let mut m = snap.clone();
    for e in log.lock().unwrap().iter().filter(|e| e.seq > snap.seq) {
        m.apply(&e.event);
        m.seq = e.seq;
    }
    m
}

/// Ids 1 to 99 exist; the node is named after its id.
struct Fake;
impl NodeLookup for Fake {
    fn node(&self, id: &NodeId) -> Result<NodeRef, ApiError> {
        let id = id.parse()?;
        if (1..100).contains(&id.0) {
            Ok(NodeRef {
                id: id.into(),
                kind: NodeKind::File,
                name: format!("file{}.rs", id.0),
                path: Some(format!("src/file{}.rs", id.0)),
            })
        } else {
            Err(ApiError::new(ErrorCode::NotFound, "no such node"))
        }
    }
}

fn id(n: u64) -> NodeId {
    atlas_core::NodeId(n).into()
}

fn session() -> (Session, SessionHandle, EventHub) {
    let hub = spawn_hub().unwrap();
    let (mut s, h) = Session::new(hub.clone(), Arc::new(|| {}));
    s.set_lookup(Box::new(Fake));
    (s, h, hub)
}

/// Runs `command` through the handle on another thread while this thread
/// plays the main thread.
fn call(
    session: &mut Session,
    handle: &SessionHandle,
    command: SessionCommand,
) -> Result<(), ApiError> {
    let h = handle.clone();
    let caller = thread::spawn(move || h.call(command));
    while !caller.is_finished() {
        session.drain();
        thread::yield_now();
    }
    caller.join().unwrap()
}

fn events(hub: &EventHub, log: &Log) -> Vec<ApiEvent> {
    hub.flush();
    log.lock()
        .unwrap()
        .iter()
        .filter(|e| !matches!(e.event, ApiEvent::Hello { .. }))
        .map(|e| e.event.clone())
        .collect()
}

#[test]
fn each_command_changes_the_snapshot_once() {
    let (mut s, h, hub) = session();
    let (_, log) = subscribe(&hub, "main");
    let cases: Vec<(SessionCommand, ApiEvent)> = vec![
        (
            SessionCommand::Select(id(7)),
            ApiEvent::SelectionChanged {
                selection: Some(Fake.node(&id(7)).unwrap()),
            },
        ),
        (
            SessionCommand::ClearSelection,
            ApiEvent::SelectionChanged { selection: None },
        ),
        (
            SessionCommand::SetLens(LensId::Size),
            ApiEvent::LensChanged { lens: LensId::Size },
        ),
        (
            SessionCommand::SetMode(MapMode::TwoD),
            ApiEvent::ModeChanged {
                mode: MapMode::TwoD,
            },
        ),
        (
            SessionCommand::SetTheme(Theme::Blueprint),
            ApiEvent::ThemeChanged {
                theme: Theme::Blueprint,
            },
        ),
        (
            SessionCommand::SetMapInsets(MapInsets {
                right: 420,
                ..MapInsets::default()
            }),
            ApiEvent::InsetsChanged {
                insets: MapInsets {
                    right: 420,
                    ..MapInsets::default()
                },
            },
        ),
    ];
    for (command, event) in cases {
        let before = events(&hub, &log).len();
        call(&mut s, &h, command.clone()).unwrap();
        // The same command again: no change, no event.
        call(&mut s, &h, command.clone()).unwrap();
        let after = events(&hub, &log);
        assert_eq!(after[before..], [event], "{command:?}");
    }
    let snap = hub.snapshot().unwrap();
    assert_eq!(snap.selection, None);
    assert_eq!(snap.lens, LensId::Size);
    assert_eq!(snap.mode, MapMode::TwoD);
    assert_eq!(snap.theme, Theme::Blueprint);
    assert_eq!(snap.insets.right, 420);
    assert_eq!(s.published(), 6);
}

#[test]
fn a_motion_override_wins_over_system_changes() {
    let (mut s, h, hub) = session();
    for forced in [true, false] {
        s.motion_override = Some(forced);
        call(&mut s, &h, SessionCommand::SetReducedMotion(!forced)).unwrap();
        assert_eq!(hub.snapshot().unwrap().reduced_motion, forced);
    }
}

#[test]
fn select_refuses_unknown_and_malformed_ids() {
    let (mut s, h, hub) = session();
    let (_, log) = subscribe(&hub, "main");
    let err = call(&mut s, &h, SessionCommand::Select(id(500))).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    let err = call(&mut s, &h, SessionCommand::Select(NodeId("x".into()))).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert!(events(&hub, &log).is_empty());
}

#[test]
fn without_a_repository_select_fails_and_the_rest_works() {
    let hub = spawn_hub().unwrap();
    let (mut s, h) = Session::new(hub.clone(), Arc::new(|| {}));
    let err = call(&mut s, &h, SessionCommand::Select(id(1))).unwrap_err();
    assert_eq!(err.code, ErrorCode::NoRepository);
    let err = call(&mut s, &h, SessionCommand::Select(NodeId("x".into()))).unwrap_err();
    assert_eq!(
        err.code,
        ErrorCode::NoRepository,
        "malformed, but no repository first"
    );
    call(&mut s, &h, SessionCommand::SetLens(LensId::Size)).unwrap();
    assert_eq!(hub.snapshot().unwrap().lens, LensId::Size);
}

#[test]
fn a_command_wakes_the_main_thread_and_marks_a_change() {
    let hub = spawn_hub().unwrap();
    let (wake_tx, wake_rx) = mpsc::channel();
    let wake_tx = Mutex::new(wake_tx);
    let (mut s, h) = Session::new(
        hub,
        Arc::new(move || {
            let _ = wake_tx.lock().unwrap().send(());
        }),
    );
    let caller = thread::spawn(move || h.call(SessionCommand::SetMode(MapMode::TwoD)));
    // The main thread sleeps until woken, then drains once.
    wake_rx.recv().unwrap();
    assert!(s.drain(), "a changed value marks the frame dirty");
    caller.join().unwrap().unwrap();
    assert!(!s.drain(), "nothing queued, nothing changed");
}

#[test]
fn a_flood_of_commands_is_spread_over_frames() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let hub = spawn_hub().unwrap();
    // The waker runs once per queued command: it counts them.
    let queued = Arc::new(AtomicUsize::new(0));
    let q = queued.clone();
    let (mut s, h) = Session::new(
        hub.clone(),
        Arc::new(move || {
            q.fetch_add(1, Ordering::SeqCst);
        }),
    );
    let n = MAX_COMMANDS_PER_FRAME * 2 + 5;
    let callers: Vec<_> = (0..n)
        .map(|i| {
            let h = h.clone();
            let lens = if i % 2 == 0 {
                LensId::Size
            } else {
                LensId::Structure
            };
            thread::spawn(move || h.call(SessionCommand::SetLens(lens)))
        })
        .collect();
    // Wait until every command is queued, then count frames.
    while queued.load(Ordering::SeqCst) < n {
        thread::yield_now();
    }
    let mut frames = 0;
    loop {
        s.drain();
        frames += 1;
        if !s.wants_frame() {
            break;
        }
    }
    assert_eq!(frames, 3);
    for c in callers {
        c.join().unwrap().unwrap();
    }
    assert!(!s.drain() && !s.wants_frame(), "idle again");
    hub.flush();
}

#[test]
fn two_subscribers_converge() {
    let (mut s, h, hub) = session();
    let (snap_a, log_a) = subscribe(&hub, "rail");
    call(&mut s, &h, SessionCommand::SetLens(LensId::Size)).unwrap();
    call(&mut s, &h, SessionCommand::Select(id(3))).unwrap();
    // The second webview subscribes half-way.
    let (snap_b, log_b) = subscribe(&hub, "inspector");
    call(&mut s, &h, SessionCommand::SetTheme(Theme::Blueprint)).unwrap();
    s.camera(
        CameraSummary {
            centre: [5.0, 6.0],
            ..CameraSummary::default()
        },
        0.0,
    );
    call(&mut s, &h, SessionCommand::ClearSelection).unwrap();
    hub.flush();
    let fin = hub.snapshot().unwrap();
    assert_eq!(mirror(&snap_a, &log_a), fin);
    assert_eq!(mirror(&snap_b, &log_b), fin);
    assert_eq!(fin.camera.centre, [5.0, 6.0]);
}

#[test]
fn a_still_camera_publishes_nothing_and_asks_for_no_frames() {
    let (mut s, _h, hub) = session();
    let (_, log) = subscribe(&hub, "main");
    let still = CameraSummary {
        centre: [10.0, 10.0],
        ..CameraSummary::default()
    };
    s.camera(still, 0.0);
    assert_eq!(events(&hub, &log).len(), 1, "the first position");
    // Two seconds of frames at 60 Hz with nothing moving, on a fake clock.
    let mut wants = 0;
    for frame in 1..=120 {
        s.drain();
        s.camera(still, frame as f64 * 1000.0 / 60.0);
        wants += usize::from(s.wants_frame());
    }
    assert_eq!(events(&hub, &log).len(), 1, "no event while still");
    assert_eq!(wants, 0, "the event loop may sleep");
}

#[test]
fn camera_events_stay_under_30_a_second_and_end_on_the_last_position() {
    let (mut s, _h, hub) = session();
    let (_, log) = subscribe(&hub, "main");
    // A camera that moves every frame at 240 Hz for two seconds.
    let frames = 480;
    let at = |n: u32| CameraSummary {
        centre: [f64::from(n), 0.0],
        ..CameraSummary::default()
    };
    for n in 0..frames {
        s.camera(at(n), f64::from(n) * 1000.0 / 240.0);
    }
    let sent = events(&hub, &log).len();
    assert!(sent <= 2 * 30 + 1, "{sent} camera events in two seconds");
    // Frames 4.2 ms apart: one every ninth frame, about 27 a second.
    assert!(
        sent >= 2 * 25,
        "{sent}: the rate limit should not starve it"
    );
    // The last move was held back: the loop comes back once and sends it.
    assert!(s.wants_frame());
    s.camera(at(frames - 1), 2100.0);
    assert!(!s.wants_frame());
    assert_eq!(hub.snapshot().unwrap().camera, at(frames - 1));
}

#[test]
fn camera_events_keep_30_a_second_at_60_hz_with_jitter() {
    let (mut s, _h, hub) = session();
    let (_, log) = subscribe(&hub, "main");
    // 60 Hz frames a little early or late, moving every frame, for 2 s.
    for n in 0..120u32 {
        let jitter = if n % 2 == 0 { -0.3 } else { 0.3 };
        let t = f64::from(n) * 1000.0 / 60.0 + jitter;
        s.camera(
            CameraSummary {
                heading: f64::from(n) * 0.01,
                ..CameraSummary::default()
            },
            t,
        );
    }
    let sent = events(&hub, &log).len();
    assert!(
        (58..=61).contains(&sent),
        "{sent} camera events in two seconds"
    );
}

#[test]
fn a_non_finite_camera_is_not_published() {
    let (mut s, _h, hub) = session();
    let (_, log) = subscribe(&hub, "main");
    let good = CameraSummary {
        centre: [1.0, 1.0],
        ..CameraSummary::default()
    };
    s.camera(good, 0.0);
    s.camera(
        CameraSummary {
            centre: [f64::NAN, 1.0],
            ..good
        },
        100.0,
    );
    let moved = CameraSummary {
        centre: [2.0, 1.0],
        ..good
    };
    s.camera(moved, 200.0);
    assert_eq!(events(&hub, &log).len(), 2);
    assert_eq!(hub.snapshot().unwrap().camera, moved);
}

/// The shared fixture: a snapshot, the envelopes that follow it, and the
/// snapshot after them. `ui/src/state/reduce.test.ts` feeds the same file
/// to the web reducer.
#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Fixture {
    /// Rust's default snapshot: the web store's `EMPTY_SNAPSHOT`.
    default: Snapshot,
    snapshot: Snapshot,
    envelopes: Vec<Envelope>,
    #[serde(rename = "final")]
    last: Snapshot,
}

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/state/fixture.json")
}

fn generate_fixture() -> Fixture {
    let (mut s, h, hub) = session();
    // Something happens before the page subscribes.
    call(&mut s, &h, SessionCommand::SetLens(LensId::Size)).unwrap();
    let (snapshot, log) = subscribe(&hub, "main");
    call(&mut s, &h, SessionCommand::Select(id(42))).unwrap();
    call(&mut s, &h, SessionCommand::SetMode(MapMode::TwoD)).unwrap();
    s.camera(
        CameraSummary {
            centre: [12.5, -3.0],
            heading: 0.5,
            tilt: 0.25,
            frame: [[0.0, 0.0], [25.0, 0.0], [25.0, -6.0], [0.0, -6.0]],
        },
        0.0,
    );
    let event = s.state.set_hover(Some(Fake.node(&id(9)).unwrap()));
    s.publish(event);
    let event = s.state.set_focus(Some(Fake.node(&id(7)).unwrap()));
    s.publish(event);
    let event = s.state.set_low_power(true);
    s.publish(event);
    call(&mut s, &h, SessionCommand::SetTheme(Theme::Blueprint)).unwrap();
    call(
        &mut s,
        &h,
        SessionCommand::SetMapInsets(MapInsets {
            right: 420,
            ..MapInsets::default()
        }),
    )
    .unwrap();
    s.set_docked_layout(true);
    call(
        &mut s,
        &h,
        SessionCommand::SetDockedSizes {
            left: Some(352),
            right: Some(0),
        },
    )
    .unwrap();
    call(&mut s, &h, SessionCommand::SetLens(LensId::Structure)).unwrap();
    call(&mut s, &h, SessionCommand::ClearSelection).unwrap();
    call(&mut s, &h, SessionCommand::Select(id(43))).unwrap();
    s.set_live_updates(atlas_api::LiveUpdates {
        on: true,
        reason: None,
    });
    s.files_changed(Some(Box::new(Fake)), vec![id(43)], false, true, &[]);
    // Connections changed, then measured again (#422).
    s.links_changed(
        atlas_api::LinksPhase::Updating,
        false,
        Some((vec![id(43)], false)),
    );
    s.links_changed(atlas_api::LinksPhase::Ready, true, None);
    // Published by the file service (#142), not the session.
    hub.publish(atlas_api::ApiEvent::FileChangedOnDisk {
        disk_change: atlas_api::DiskChange {
            generation: 1,
            node: Some(id(43)),
            disk_hash: Some("ab".repeat(32)),
            deleted: false,
        },
    });
    // The code panel's unsaved edits and a held-back close (#144).
    call(
        &mut s,
        &h,
        SessionCommand::SetUnsaved {
            node: id(43),
            unsaved: true,
        },
    )
    .unwrap();
    assert!(!s.request_close());
    // Code asked for at a line (#528).
    call(
        &mut s,
        &h,
        SessionCommand::ShowCode {
            node: id(43),
            line: 12,
        },
    )
    .unwrap();
    // A highlight set lit by the repository thread (#348).
    hub.publish(atlas_api::ApiEvent::HighlightChanged {
        highlight: Some(atlas_api::Highlight {
            label: "Search: database (topic)".into(),
            lit: 38,
            districts: 3,
            not_on_map: 1,
            generation: 1,
        }),
    });
    // A focus lit by the repository thread (#536).
    hub.publish(atlas_api::ApiEvent::FocusLinksChanged {
        focus_links: atlas_api::FocusLinks {
            include_possible: true,
            lit: Some(atlas_api::FocusLit {
                node: id(43),
                uses: 4,
                used_by: 2,
                ribbons: 6,
                grouped: false,
                symbol: false,
            }),
        },
    });
    hub.flush();
    let envelopes = log.lock().unwrap().clone();
    Fixture {
        default: Snapshot::default(),
        snapshot,
        envelopes,
        last: hub.snapshot().unwrap(),
    }
}

/// Fails when the committed fixture is not what Rust generates. Regenerate
/// with `ATLAS_WRITE_FIXTURE=1 cargo test -p atlas-app --lib session`.
#[test]
fn shared_fixture_is_fresh_and_consistent() {
    let fresh = generate_fixture();
    assert_eq!(
        mirror(
            &fresh.snapshot,
            &Arc::new(Mutex::new(fresh.envelopes.clone()))
        ),
        fresh.last
    );
    let text = serde_json::to_string_pretty(&fresh).unwrap() + "\n";
    let path = fixture_path();
    if std::env::var_os("ATLAS_WRITE_FIXTURE").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == text,
        "ui/src/state/fixture.json is stale or missing. Regenerate it with\n\n    \
         ATLAS_WRITE_FIXTURE=1 cargo test -p atlas-app --lib session\n\nand commit the result."
    );
}

/// The close handshake (#144) through the command queue, as the page and
/// the shell drive it.
#[test]
fn close_with_unsaved_edits_waits_for_the_page() {
    let (mut s, h, hub) = session();
    let unsaved = |node: u64, unsaved: bool| SessionCommand::SetUnsaved {
        node: id(node),
        unsaved,
    };
    // Nothing unsaved: the window closes at once and nothing is published.
    assert!(s.request_close());
    call(&mut s, &h, unsaved(3, true)).unwrap();
    call(&mut s, &h, unsaved(1, true)).unwrap();
    // An id the index no longer has (deleted on disk) is kept, and cleared.
    call(&mut s, &h, unsaved(500, true)).unwrap();
    call(&mut s, &h, unsaved(500, false)).unwrap();
    hub.flush();
    assert_eq!(hub.snapshot().unwrap().unsaved, [id(1), id(3)]);
    // A close is held and the page told.
    assert!(!s.request_close());
    assert!(!s.take_close());
    hub.flush();
    assert_eq!(hub.snapshot().unwrap().close_request, 1);
    // "Save all" saved one of the two: refused, the window stays open.
    call(&mut s, &h, unsaved(1, false)).unwrap();
    let confirm = |discard| SessionCommand::ConfirmClose { discard };
    assert_eq!(
        call(&mut s, &h, confirm(false)).unwrap_err().code,
        ErrorCode::Refused
    );
    assert!(!s.take_close());
    // Cancel is no answer: closing again asks again.
    assert!(!s.request_close());
    hub.flush();
    assert_eq!(hub.snapshot().unwrap().close_request, 2);
    // "Discard all": the shell closes the window, and its close passes.
    call(&mut s, &h, confirm(true)).unwrap();
    assert!(s.take_close());
    assert!(s.request_close());
}

#[test]
fn unsaved_needs_a_repository() {
    let hub = spawn_hub().unwrap();
    let (mut s, h) = Session::new(hub, Arc::new(|| {}));
    let err = call(
        &mut s,
        &h,
        SessionCommand::SetUnsaved {
            node: id(1),
            unsaved: true,
        },
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::NoRepository);
    assert!(s.request_close());
}

/// `show_code` (#528): sets the field, bumps `seq` for the same line asked
/// twice, and a bad request changes nothing.
#[test]
fn show_code_sets_the_request_and_refuses_bad_input() {
    let (mut s, h, hub) = session();
    let (snap, log) = subscribe(&hub, "main");
    let show = |node: u64, line: u32| SessionCommand::ShowCode {
        node: id(node),
        line,
    };
    call(&mut s, &h, show(7, 12)).unwrap();
    call(&mut s, &h, show(7, 12)).unwrap();
    hub.flush();
    let now = hub.snapshot().unwrap().code_request.unwrap();
    assert_eq!(
        (now.node.clone(), now.file.name.as_str(), now.line, now.seq),
        (id(7), "file7.rs", 12, 2)
    );
    assert_eq!(mirror(&snap, &log), hub.snapshot().unwrap());
    // Refused, unknown: the state stays as it was and nothing is published.
    let before = events(&hub, &log).len();
    let zero = call(&mut s, &h, show(7, 0)).unwrap_err();
    assert_eq!(zero.code, ErrorCode::Refused);
    let unknown = call(&mut s, &h, show(500, 3)).unwrap_err();
    assert_eq!(unknown.code, ErrorCode::NotFound);
    assert_eq!(events(&hub, &log).len(), before);
    assert_eq!(hub.snapshot().unwrap().code_request.unwrap().seq, 2);
}

#[test]
fn show_code_needs_a_repository() {
    let hub = spawn_hub().unwrap();
    let (mut s, h) = Session::new(hub, Arc::new(|| {}));
    let err = call(
        &mut s,
        &h,
        SessionCommand::ShowCode {
            node: id(1),
            line: 1,
        },
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::NoRepository);
}

#[test]
fn absurd_insets_are_capped_before_they_are_kept() {
    let (mut s, h, hub) = session();
    call(
        &mut s,
        &h,
        SessionCommand::SetMapInsets(MapInsets {
            left: u32::MAX,
            ..MapInsets::default()
        }),
    )
    .unwrap();
    hub.flush();
    assert_eq!(
        hub.snapshot().unwrap().insets.left,
        crate::insets::MAX_INSET
    );
}

#[test]
fn open_and_rebuild_are_queued_for_the_shell() {
    let hub = spawn_hub().unwrap();
    let (mut s, h) = Session::new(hub.clone(), Arc::new(|| {}));
    let err = call(&mut s, &h, SessionCommand::RebuildIndex).unwrap_err();
    assert_eq!(err.code, ErrorCode::NoRepository);
    let open = SessionCommand::OpenRepository {
        root: PathBuf::from("/r"),
        label: "~/r".into(),
    };
    call(&mut s, &h, open.clone()).unwrap();
    // A second open before the first is taken is refused too.
    let err = call(&mut s, &h, open.clone()).unwrap_err();
    assert_eq!(err.code, ErrorCode::Refused);
    assert_eq!(
        s.take_repo_requests(),
        [RepoRequest::Open {
            root: PathBuf::from("/r"),
            label: "~/r".into()
        }]
    );
    assert!(s.take_repo_requests().is_empty());
    // The shell opened it: one repository per window.
    assert!(s.set_repo(Some(atlas_api::RepoInfo {
        name: "r".into(),
        branch: None,
        detached_at: None,
        root_label: "~/r".into(),
        levels: atlas_api::RepoInfo::all_levels(),
        git: atlas_api::GitState::None,
    })));
    let err = call(&mut s, &h, open).unwrap_err();
    assert_eq!(err.code, ErrorCode::Refused);
    call(&mut s, &h, SessionCommand::RebuildIndex).unwrap();
    assert_eq!(s.take_repo_requests(), [RepoRequest::Rebuild]);
    assert!(hub.snapshot().unwrap().repo.is_some());
}

/// The Custom lens file (#561): refused with no repository; with one, the
/// values are queued for the shell and the lens is shown.
#[test]
fn a_custom_lens_file_is_queued_and_shows_the_lens() {
    let hub = spawn_hub().unwrap();
    let (mut s, h) = Session::new(hub.clone(), Arc::new(|| {}));
    let values = Arc::new(atlas_scene::CustomValues::default());
    let err = call(&mut s, &h, SessionCommand::LoadCustomLens(values.clone())).unwrap_err();
    assert_eq!(err.code, ErrorCode::NoRepository);
    assert!(s.take_repo_requests().is_empty());
    assert!(s.set_repo(Some(atlas_api::RepoInfo {
        name: "r".into(),
        branch: None,
        root_label: "~/r".into(),
        levels: atlas_api::RepoInfo::all_levels(),
        git: atlas_api::GitState::None,
        detached_at: None,
    })));
    call(&mut s, &h, SessionCommand::LoadCustomLens(values.clone())).unwrap();
    assert_eq!(s.take_repo_requests(), [RepoRequest::CustomLens(values)]);
    hub.flush();
    assert_eq!(hub.snapshot().unwrap().lens, LensId::Custom);
}

/// A highlight (#348): refused with no repository, queued for the shell
/// with one; what the repository thread lit is published with its marks in
/// the slot first, and a closed repository clears it.
#[test]
fn highlights_are_queued_and_published() {
    use crate::session::{HighlightAsk, HighlightShown, minimap};
    let hub = spawn_hub().unwrap();
    let (mut s, h) = Session::new(hub.clone(), Arc::new(|| {}));
    let ask = HighlightAsk {
        label: "db".into(),
        nodes: vec![atlas_core::NodeId(5)].into(),
        tiers: None,
    };
    let err = call(&mut s, &h, SessionCommand::SetHighlight(Some(ask.clone()))).unwrap_err();
    assert_eq!(err.code, ErrorCode::NoRepository);
    // Clearing is never refused.
    call(&mut s, &h, SessionCommand::SetHighlight(None)).unwrap();
    s.take_repo_requests();
    assert!(s.set_repo(Some(atlas_api::RepoInfo {
        name: "r".into(),
        branch: None,
        detached_at: None,
        root_label: "~/r".into(),
        levels: atlas_api::RepoInfo::all_levels(),
        git: atlas_api::GitState::None,
    })));
    call(&mut s, &h, SessionCommand::SetHighlight(Some(ask.clone()))).unwrap();
    assert_eq!(s.take_repo_requests(), [RepoRequest::Highlight(Some(ask))]);
    let info = atlas_api::Highlight {
        label: "db".into(),
        lit: 1,
        districts: 1,
        not_on_map: 0,
        generation: 4,
    };
    let shown = HighlightShown {
        info: info.clone(),
        counts: Arc::new(atlas_scene::HighlightCounts::default()),
        marks: minimap::HighlightMarks::default(),
    };
    assert!(s.set_highlight(Some(&shown)));
    assert!(h.marks.get().is_some());
    assert_eq!(hub.snapshot().unwrap().highlight, Some(info));
    assert!(!s.set_highlight(Some(&shown)), "unchanged: no event");
    s.set_repo(None);
    assert!(h.marks.get().is_none());
    assert_eq!(hub.snapshot().unwrap().highlight, None);
}

/// Ids 1 to 99 exist except `gone`; `renamed` has a new path.
struct After {
    gone: u64,
    renamed: u64,
}
impl NodeLookup for After {
    fn node(&self, nid: &NodeId) -> Result<NodeRef, ApiError> {
        let n = nid.parse()?.0;
        if n == self.gone {
            return Err(ApiError::new(ErrorCode::NotFound, "no such node"));
        }
        let mut r = Fake.node(nid)?;
        if n == self.renamed {
            r.path = Some("src/renamed.rs".into());
        }
        Ok(r)
    }
}

#[test]
fn a_change_on_disk_clears_a_deleted_selection_and_renames_the_hover() {
    let (mut s, h, hub) = session();
    let (_snap, log) = subscribe(&hub, "main");
    call(&mut s, &h, SessionCommand::Select(id(5))).unwrap();
    let event = s.state.set_hover(Some(Fake.node(&id(6)).unwrap()));
    s.publish(event);
    hub.flush();
    log.lock().unwrap().clear();

    assert!(s.files_changed(
        Some(Box::new(After {
            gone: 5,
            renamed: 6
        })),
        vec![id(5), id(6)],
        false,
        true,
        &[id(5)],
    ));
    let got = events(&hub, &log);
    assert_eq!(
        got[0],
        ApiEvent::FilesChanged {
            changed_files: atlas_api::ChangedFiles {
                generation: 1,
                nodes: vec![id(5), id(6)],
                more: false,
            }
        }
    );
    assert_eq!(
        got[1],
        ApiEvent::LayoutChanged {
            layout_generation: 1
        }
    );
    assert_eq!(got[2], ApiEvent::SelectionChanged { selection: None });
    let ApiEvent::HoverChanged { hover: Some(h6) } = &got[3] else {
        panic!("{got:?}");
    };
    assert_eq!(h6.path.as_deref(), Some("src/renamed.rs"));
    assert_eq!(got.len(), 4);
    // Selecting the deleted node now fails; the same nodes changing again
    // is a new value, without a layout change.
    assert!(call(&mut s, &h, SessionCommand::Select(id(5))).is_err());
    log.lock().unwrap().clear();
    s.files_changed(None, vec![id(5), id(6)], false, false, &[]);
    let got = events(&hub, &log);
    assert_eq!(got.len(), 1);
    assert!(
        matches!(&got[0], ApiEvent::FilesChanged { changed_files } if changed_files.generation == 2)
    );
}

#[test]
fn a_symbol_selection_waits_for_the_lookup_with_symbols() {
    let (mut s, h, hub) = session();
    let (_snap, log) = subscribe(&hub, "main");
    call(&mut s, &h, SessionCommand::Select(id(7))).unwrap();
    hub.flush();
    log.lock().unwrap().clear();
    // The structure-only lookup does not know node 7 (a symbol, say): it
    // stays selected until the lookup with symbols says otherwise.
    let none = After {
        gone: 7,
        renamed: 0,
    };
    s.files_changed(Some(Box::new(none)), vec![id(3)], false, false, &[]);
    assert_eq!(
        s.state.snapshot().selection.as_ref().map(|n| n.id.clone()),
        Some(id(7))
    );
    assert!(
        !s.set_nodes(Box::new(Fake)),
        "still there: nothing to publish"
    );
    assert!(s.set_nodes(Box::new(After {
        gone: 7,
        renamed: 0
    })));
    assert!(s.state.snapshot().selection.is_none());
    let got = events(&hub, &log);
    assert_eq!(
        got.last(),
        Some(&ApiEvent::SelectionChanged { selection: None })
    );
}

#[test]
fn a_new_city_reaches_the_minimap_slot_before_layout_changed() {
    let (mut s, h, hub) = session();
    let (_snap, log) = subscribe(&hub, "main");
    assert!(h.minimap.get().is_none());
    s.set_nav_world(Arc::new(crate::nav::world::fixture::world()));
    let source = h.minimap.get().expect("the city is in the slot");
    assert_eq!(source.generation, 1);
    assert_eq!(
        events(&hub, &log).last(),
        Some(&ApiEvent::LayoutChanged {
            layout_generation: 1
        })
    );
    // A live change that moves plots carries its generation to the slot.
    s.files_changed(None, vec![id(1)], false, true, &[]);
    assert_eq!(h.minimap.get().unwrap().generation, 2);
}

/// #443: the generation moves only when history data changed; counts and
/// phase alone keep it.
#[test]
fn history_changed_moves_the_generation_with_data_only() {
    use atlas_api::HistoryPhase as P;
    let (mut s, _h, _hub) = session();
    let mut u = crate::repo::HistoryUpdate::reading();
    assert!(s.history_changed(&u));
    assert_eq!(s.state().snapshot().history.generation, 0);
    assert_eq!(s.state().snapshot().history.phase, P::Reading);
    u.phase = P::Blaming;
    u.blame_total = 7;
    u.data_changed = true;
    assert!(s.history_changed(&u));
    let h = s.state().snapshot().history.clone();
    assert_eq!((h.generation, h.blame_total), (1, 7));
    u.data_changed = false;
    u.blame_done = 3;
    assert!(s.history_changed(&u));
    assert_eq!(s.state().snapshot().history.generation, 1);
    assert!(!s.history_changed(&u), "no change, no event");
}

#[test]
fn lens_value_refresh_invalidates_cached_facts_even_without_git() {
    let (mut s, _h, hub) = session();
    let (before, log) = subscribe(&hub, "main");
    let mut history = before.history.clone();
    for _ in 0..2 {
        assert!(s.lens_values_changed());
        history.generation += 1;
        assert_eq!(s.state().snapshot().history, history);
        hub.flush();
    }
    assert_eq!(events(&hub, &log).len(), 2);
    assert_eq!(mirror(&before, &log).history, history);
}

/// #422: `linksChanged` moves the generation only when files changed; a
/// phase or measures change keeps the last files.
#[test]
fn links_changed_moves_the_generation_with_files_only() {
    let (mut s, _h, _hub) = session();
    use atlas_api::LinksPhase;
    assert!(s.links_changed(LinksPhase::Ready, true, None));
    assert_eq!(s.state().snapshot().links.generation, 0);
    assert!(s.links_changed(LinksPhase::Updating, false, Some((vec![id(5)], true))));
    let l = s.state().snapshot().links.clone();
    assert_eq!(
        (l.generation, l.nodes.clone(), l.more),
        (1, vec![id(5)], true)
    );
    assert!(s.links_changed(LinksPhase::Ready, false, None));
    let l = s.state().snapshot().links.clone();
    assert_eq!(
        (l.phase, l.generation, l.nodes),
        (LinksPhase::Ready, 1, vec![id(5)])
    );
    assert!(
        !s.links_changed(LinksPhase::Ready, false, None),
        "nothing new"
    );
    assert!(s.links_changed(LinksPhase::Ready, false, Some((vec![id(6)], false))));
    assert_eq!(s.state().snapshot().links.generation, 2);
}

/// The focus (#536): with a repository open, every change of the selection
/// asks the repository thread to focus on it, with the Possible toggle as
/// it is; the toggle publishes once and asks again; what the focus lit is
/// published as `focusLinksChanged`.
#[test]
fn a_selection_asks_for_a_focus_and_the_toggle_goes_with_it() {
    use crate::session::focus_links::FocusAsk;
    let (mut s, h, hub) = session();
    // No repository: no focus asked.
    call(&mut s, &h, SessionCommand::Select(id(7))).unwrap();
    assert!(s.take_repo_requests().is_empty());
    assert!(s.set_repo(Some(atlas_api::RepoInfo {
        name: "r".into(),
        branch: None,
        root_label: "~/r".into(),
        levels: atlas_api::RepoInfo::all_levels(),
        git: atlas_api::GitState::None,
        detached_at: None,
    })));
    let (_, log) = subscribe(&hub, "main");
    call(&mut s, &h, SessionCommand::Select(id(8))).unwrap();
    let ask = |n: u64, include_possible| {
        RepoRequest::Focus(Some(FocusAsk {
            node: atlas_core::NodeId(n),
            include_possible,
        }))
    };
    assert_eq!(s.take_repo_requests(), [ask(8, false)]);
    call(&mut s, &h, SessionCommand::SetFocusPossible(true)).unwrap();
    assert_eq!(s.take_repo_requests(), [ask(8, true)]);
    // The same value again: nothing.
    call(&mut s, &h, SessionCommand::SetFocusPossible(true)).unwrap();
    assert!(s.take_repo_requests().is_empty());
    // Esc clears the selection, and the focus with it.
    call(&mut s, &h, SessionCommand::ClearSelection).unwrap();
    assert_eq!(s.take_repo_requests(), [RepoRequest::Focus(None)]);
    let lit = atlas_api::FocusLit {
        node: id(8),
        uses: 2,
        used_by: 1,
        ribbons: 3,
        grouped: false,
        symbol: false,
    };
    assert!(s.set_focus_lit(Some(lit.clone())));
    assert!(!s.set_focus_lit(Some(lit.clone())), "unchanged: no event");
    let want = atlas_api::FocusLinks {
        include_possible: true,
        lit: Some(lit),
    };
    assert_eq!(hub.snapshot().unwrap().focus_links, want);
    // Another selection: the old counts go at once, never shown for it.
    call(&mut s, &h, SessionCommand::Select(id(9))).unwrap();
    assert_eq!(s.take_repo_requests(), [ask(9, true)]);
    assert_eq!(hub.snapshot().unwrap().focus_links.lit, None);
    let got: Vec<_> = events(&hub, &log)
        .into_iter()
        .filter(|e| matches!(e, ApiEvent::FocusLinksChanged { .. }))
        .collect();
    assert_eq!(got.len(), 3, "{got:?}");
}
