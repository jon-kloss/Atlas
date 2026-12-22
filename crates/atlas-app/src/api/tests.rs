//! The API commands under `tauri::test`'s mock runtime.

use std::sync::{Arc, Mutex};

use atlas_api::{ApiEvent, Envelope, ErrorCode, Snapshot};
use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody, InvokeResponseBody};
use tauri::test::{
    INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
};
use tauri::webview::InvokeRequest;
use tauri::{App, WebviewWindow, WebviewWindowBuilder};

use super::*;

/// Channel messages seen by the interceptor: (channel id, index, message).
type Seen = Arc<Mutex<Vec<(u32, usize, Envelope)>>>;

#[tauri::command]
fn m0_ping() -> &'static str {
    "pong"
}

fn app(with_hub: bool) -> (App<MockRuntime>, Seen) {
    let seen = Seen::default();
    let log = seen.clone();
    let mut builder = mock_builder()
        .invoke_handler(merge_handlers(
            builder::<MockRuntime>().invoke_handler(),
            tauri::generate_handler![m0_ping],
        ))
        .channel_interceptor(move |_webview, callback, index, body| {
            let InvokeResponseBody::Json(json) = body else {
                panic!("API events are JSON");
            };
            let envelope: Envelope = serde_json::from_str(json).unwrap();
            log.lock().unwrap().push((callback.0, index, envelope));
            true
        });
    if with_hub {
        builder = builder.manage(spawn_hub().unwrap());
    }
    let app = builder.build(mock_context(noop_assets())).unwrap();
    (app, seen)
}

fn webview(app: &App<MockRuntime>, label: &str) -> WebviewWindow<MockRuntime> {
    WebviewWindowBuilder::new(app, label, Default::default())
        .build()
        .unwrap()
}

fn invoke(webview: &WebviewWindow<MockRuntime>, cmd: &str, body: Value) -> Result<Value, Value> {
    let request = InvokeRequest {
        cmd: cmd.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: if cfg!(any(windows, target_os = "android")) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        }
        .parse()
        .unwrap(),
        body: InvokeBody::Json(body),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    };
    get_ipc_response(webview, request).map(|b| b.deserialize::<Value>().unwrap())
}

fn snapshot(v: Value) -> Snapshot {
    serde_json::from_value(v).unwrap()
}

fn hub_of(app: &App<MockRuntime>) -> EventHub {
    app.state::<EventHub>().inner().clone()
}

#[test]
fn get_snapshot_carries_a_seq() {
    let (app, _) = app(true);
    let w = webview(&app, "main");
    let first = snapshot(invoke(&w, "get_snapshot", json!({})).unwrap());
    hub_of(&app).publish(ApiEvent::Hello { seq: 0 });
    let second = snapshot(invoke(&w, "get_snapshot", json!({})).unwrap());
    assert!(second.seq > first.seq, "{first:?} then {second:?}");
}

#[test]
fn subscribe_streams_ordered_events_to_each_webview() {
    let (app, seen) = app(true);
    let a = webview(&app, "a");
    let b = webview(&app, "b");
    let snap_a = snapshot(invoke(&a, "subscribe", json!({"channel": "__CHANNEL__:11"})).unwrap());
    let snap_b = snapshot(invoke(&b, "subscribe", json!({"channel": "__CHANNEL__:22"})).unwrap());
    let hub = hub_of(&app);
    hub.publish(ApiEvent::Hello { seq: 500 });
    hub.publish(ApiEvent::Hello { seq: 501 });
    hub.flush();

    let seen = seen.lock().unwrap();
    let on = |id: u32| -> Vec<(usize, Envelope)> {
        seen.iter()
            .filter(|(c, _, _)| *c == id)
            .map(|(_, i, e)| (*i, e.clone()))
            .collect()
    };
    let (ev_a, ev_b) = (on(11), on(22));
    // Hello first, carrying the snapshot's seq, then the published events.
    assert_eq!(ev_a[0].1.event, ApiEvent::Hello { seq: snap_a.seq });
    assert_eq!(ev_b[0].1.event, ApiEvent::Hello { seq: snap_b.seq });
    assert_eq!(ev_a.len(), 3);
    assert_eq!(ev_b.len(), 3);
    assert_eq!(ev_a[1..], ev_b[1..]);
    assert_eq!(ev_a[1].1.event, ApiEvent::Hello { seq: 500 });
    assert_eq!(ev_a[2].1.event, ApiEvent::Hello { seq: 501 });
    for (events, snap) in [(&ev_a, snap_a), (&ev_b, snap_b)] {
        assert!(events.iter().all(|(_, e)| e.seq > snap.seq));
        assert!(events.windows(2).all(|w| w[0].1.seq < w[1].1.seq));
        // Tauri's per-channel message index counts up from 0.
        assert_eq!(
            events.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            [0, 1, 2]
        );
    }
}

#[test]
fn subscribe_refuses_a_bad_channel() {
    let (app, seen) = app(true);
    let w = webview(&app, "main");
    assert!(invoke(&w, "subscribe", json!({"channel": "nope"})).is_err());
    assert!(invoke(&w, "subscribe", json!({})).is_err());
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn without_a_hub_commands_fail_with_an_api_error() {
    let (app, _) = app(false);
    let w = webview(&app, "main");
    let err = invoke(&w, "get_snapshot", json!({})).unwrap_err();
    let err: atlas_api::ApiError = serde_json::from_value(err).unwrap();
    assert_eq!(err.code, ErrorCode::Internal);
}

#[test]
fn other_commands_still_reach_their_handler() {
    let (app, _) = app(true);
    let w = webview(&app, "main");
    assert_eq!(invoke(&w, "m0_ping", json!({})).unwrap(), json!("pong"));
    assert!(invoke(&w, "no_such_command", json!({})).is_err());
}

#[test]
fn api_commands_list_matches_the_builder() {
    // Every listed name is routed by the API handler, and the exported
    // bindings invoke exactly these names.
    let dir = std::env::temp_dir().join(format!("atlas-api-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bindings.ts");
    export_bindings(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let mut invoked: Vec<&str> = text
        .match_indices("__TAURI_INVOKE(\"")
        .map(|(i, m)| {
            let rest = &text[i + m.len()..];
            &rest[..rest.find('"').unwrap()]
        })
        .collect();
    invoked.sort_unstable();
    let mut listed = API_COMMANDS.to_vec();
    listed.sort_unstable();
    assert_eq!(invoked, listed);
}

#[test]
fn a_reload_replaces_the_webviews_channel() {
    let (app, seen) = app(true);
    let w = webview(&app, "main");
    invoke(&w, "subscribe", json!({"channel": "__CHANNEL__:1"})).unwrap();
    invoke(&w, "subscribe", json!({"channel": "__CHANNEL__:2"})).unwrap();
    let hub = hub_of(&app);
    hub.publish(ApiEvent::Hello { seq: 7 });
    hub.flush();
    let seen = seen.lock().unwrap();
    let count = |id: u32| seen.iter().filter(|(c, _, _)| *c == id).count();
    assert_eq!(count(1), 1, "the old channel got only its hello");
    assert_eq!(count(2), 2);
}

/// Manages a session handle and plays its main thread on another thread;
/// with `drain` false the main thread is busy and never answers.
fn with_session(app: &App<MockRuntime>, drain: bool) -> std::thread::JoinHandle<()> {
    with_session_in(app, drain, false)
}

/// As [`with_session`], with the docked layout in force or not (#128).
fn with_session_in(
    app: &App<MockRuntime>,
    drain: bool,
    docked: bool,
) -> std::thread::JoinHandle<()> {
    use crate::session::Session;
    let (wake_tx, wake_rx) = std::sync::mpsc::channel::<()>();
    let wake_tx = Mutex::new(wake_tx);
    let (mut session, handle) = Session::new(
        hub_of(app),
        Arc::new(move || {
            let _ = wake_tx.lock().unwrap().send(());
        }),
    );
    session.set_docked_layout(docked);
    app.manage(handle);
    std::thread::spawn(move || {
        // A busy main thread: it holds the session and never drains.
        while wake_rx.recv().is_ok() {
            if drain {
                session.drain();
            }
        }
    })
}

#[test]
fn state_commands_round_trip_through_the_main_thread() {
    let (app, seen) = app(true);
    let _main = with_session(&app, true);
    let w = webview(&app, "main");
    let snap = snapshot(invoke(&w, "subscribe", json!({"channel": "__CHANNEL__:5"})).unwrap());
    assert_eq!(snap.lens, atlas_api::LensId::Structure);
    for (cmd, body) in [
        ("set_lens", json!({"lens": "size"})),
        ("set_lens", json!({"lens": "size"})),
        ("set_mode", json!({"mode": "2d"})),
        ("set_theme", json!({"theme": "blueprint"})),
        ("set_reduced_motion", json!({"on": true})),
        ("set_reduced_motion", json!({"on": true})),
        (
            "set_map_insets",
            json!({"insets": {"left": 0, "top": 0, "right": 420, "bottom": 0}}),
        ),
        ("clear_selection", json!({})),
    ] {
        assert_eq!(invoke(&w, cmd, body).unwrap(), Value::Null, "{cmd}");
    }
    // No repository is open: select is refused, and nothing changes.
    let err = invoke(&w, "select", json!({"id": "0000000000000001"})).unwrap_err();
    assert_eq!(err["code"], "noRepository");
    assert!(invoke(&w, "set_lens", json!({"lens": "nope"})).is_err());
    // The Custom lens file (#561): a plain refusal for a path that is not a
    // full path, and no repository first.
    let err = invoke(&w, "load_custom_lens", json!({"path": "lens.csv"})).unwrap_err();
    assert_eq!(err["code"], "noRepository");

    let after = snapshot(invoke(&w, "get_snapshot", json!({})).unwrap());
    assert_eq!(after.lens, atlas_api::LensId::Size);
    assert_eq!(after.mode, atlas_api::MapMode::TwoD);
    assert_eq!(after.theme, atlas_api::Theme::Blueprint);
    assert!(after.reduced_motion);
    assert_eq!(after.insets.right, 420);
    hub_of(&app).flush();
    let events: Vec<ApiEvent> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(c, _, _)| *c == 5)
        .map(|(_, _, e)| e.event.clone())
        .collect();
    // Hello, then one event per change despite repeated commands.
    assert_eq!(
        events[1..],
        [
            ApiEvent::LensChanged {
                lens: atlas_api::LensId::Size
            },
            ApiEvent::ModeChanged {
                mode: atlas_api::MapMode::TwoD
            },
            ApiEvent::ThemeChanged {
                theme: atlas_api::Theme::Blueprint
            },
            ApiEvent::ReducedMotionChanged {
                reduced_motion: true
            },
            ApiEvent::InsetsChanged {
                insets: atlas_api::MapInsets {
                    right: 420,
                    ..Default::default()
                }
            },
        ]
    );
}

#[test]
fn docked_sizes_are_clamped_kept_per_side_and_published() {
    let (app, seen) = app(true);
    let _main = with_session_in(&app, true, true);
    let top = webview(&app, "topbar");
    let rail = webview(&app, "rail");
    let snap = snapshot(invoke(&top, "subscribe", json!({"channel": "__CHANNEL__:7"})).unwrap());
    assert_eq!(
        (snap.docked.left, snap.docked.right),
        (72, 420),
        "the rail alone and a 420 px inspector to start"
    );
    let sizes = |w: &WebviewWindow<MockRuntime>| {
        let s = snapshot(invoke(w, "get_snapshot", json!({})).unwrap()).docked;
        (s.left, s.right)
    };
    // The rail opens a tool panel; the inspector's side is kept.
    invoke(&rail, "set_docked_sizes", json!({"left": 352})).unwrap();
    assert_eq!(sizes(&rail), (352, 420));
    // The inspector is dragged narrower than its minimum, then collapsed.
    invoke(&top, "set_docked_sizes", json!({"right": 100})).unwrap();
    assert_eq!(sizes(&top), (352, 320));
    invoke(&top, "set_docked_sizes", json!({"left": null, "right": 0})).unwrap();
    assert_eq!(sizes(&rail), (352, 0));
    // Absurd values are clamped, never refused.
    invoke(
        &rail,
        "set_docked_sizes",
        json!({"left": 4_000_000_000_u32, "right": 99_999}),
    )
    .unwrap();
    assert_eq!(
        sizes(&rail),
        (
            crate::layout::MAX_LEFT_WIDTH,
            crate::layout::MAX_RIGHT_WIDTH
        )
    );
    // Nothing to change: no event.
    invoke(&rail, "set_docked_sizes", json!({})).unwrap();
    assert!(invoke(&rail, "set_docked_sizes", json!({"left": -1})).is_err());

    hub_of(&app).flush();
    let events: Vec<ApiEvent> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(c, _, _)| *c == 7)
        .map(|(_, _, e)| e.event.clone())
        .collect();
    let docked: Vec<(u32, u32)> = events
        .iter()
        .filter_map(|e| match e {
            ApiEvent::DockedSizesChanged { docked } => Some((docked.left, docked.right)),
            _ => None,
        })
        .collect();
    assert_eq!(docked, [(352, 420), (352, 320), (352, 0), (552, 1600)]);
}

#[test]
fn docked_sizes_are_refused_in_overlay_layout() {
    let (app, _) = app(true);
    let _main = with_session(&app, true);
    let w = webview(&app, "main");
    let err = invoke(&w, "set_docked_sizes", json!({"right": 0})).unwrap_err();
    assert_eq!(err["code"], "refused");
    let after = snapshot(invoke(&w, "get_snapshot", json!({})).unwrap());
    assert_eq!(after.docked, atlas_api::DockedSizes::default());
}

#[test]
fn snapshot_and_subscribe_answer_while_the_main_thread_is_busy() {
    let (app, _) = app(true);
    let _main = with_session(&app, false);
    let w = webview(&app, "main");
    let started = std::time::Instant::now();
    snapshot(invoke(&w, "get_snapshot", json!({})).unwrap());
    snapshot(invoke(&w, "subscribe", json!({"channel": "__CHANNEL__:3"})).unwrap());
    // Well under the command timeout: neither went near the main thread.
    assert!(started.elapsed() < crate::session::command::REPLY_TIMEOUT / 5);
}

#[test]
fn without_a_session_state_commands_fail_with_an_api_error() {
    let (app, _) = app(true);
    let w = webview(&app, "main");
    let err: atlas_api::ApiError =
        serde_json::from_value(invoke(&w, "set_lens", json!({"lens": "size"})).unwrap_err())
            .unwrap();
    assert_eq!(err.code, ErrorCode::Internal);
}

/// Calls `cmd` with a raw body and returns the raw response bytes.
fn invoke_raw(
    webview: &WebviewWindow<MockRuntime>,
    cmd: &str,
    body: InvokeBody,
    headers: &[(&str, &str)],
) -> Result<Vec<u8>, Value> {
    let mut map = tauri::http::HeaderMap::new();
    for (k, v) in headers {
        map.insert(
            tauri::http::header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
            v.parse().unwrap(),
        );
    }
    let request = InvokeRequest {
        cmd: cmd.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: if cfg!(any(windows, target_os = "android")) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        }
        .parse()
        .unwrap(),
        body,
        headers: map,
        invoke_key: INVOKE_KEY.to_string(),
    };
    match get_ipc_response(webview, request)? {
        InvokeResponseBody::Raw(bytes) => Ok(bytes),
        InvokeResponseBody::Json(j) => panic!("expected raw bytes, got JSON {j}"),
    }
}

#[cfg(debug_assertions)]
#[test]
fn echo_frame_proves_both_carriers() {
    use atlas_api::frame::{BytesMeta, Frame};
    let (app, _) = app(true);
    let w = webview(&app, "main");
    for len in [0usize, 1024, 5 * 1024 * 1024] {
        let bytes: Vec<u8> = (0..len).map(|i| (i % 253) as u8).collect();
        let out = invoke_raw(
            &w,
            "debug_echo_frame",
            InvokeBody::Raw(bytes.clone()),
            &[("x-atlas-media-type", "text/utf-8")],
        )
        .unwrap();
        let frame = Frame::<BytesMeta>::decode(&out).unwrap();
        assert_eq!(frame.meta.media_type, "text/utf-8");
        assert!(frame.payload == bytes, "{len} bytes differ");
    }
    // The postMessage fallback delivers the same bytes as a JSON array.
    let out = invoke_raw(
        &w,
        "debug_echo_frame",
        InvokeBody::Json(json!([1, 2, 255])),
        &[],
    )
    .unwrap();
    let frame = Frame::<BytesMeta>::decode(&out).unwrap();
    assert_eq!(frame.payload, [1, 2, 255]);
    assert_eq!(frame.meta.media_type, "application/octet-stream");
    // Not bytes: an API error, not a panic.
    assert!(
        invoke_raw(
            &w,
            "debug_echo_frame",
            InvokeBody::Json(json!({"a": 1})),
            &[]
        )
        .is_err()
    );
    assert!(
        invoke_raw(
            &w,
            "debug_echo_frame",
            InvokeBody::Json(json!([1, 256])),
            &[]
        )
        .is_err()
    );
}

#[cfg(debug_assertions)]
#[test]
fn node_list_frame_reaches_the_page_as_raw_bytes() {
    let (app, _) = app(true);
    let w = webview(&app, "main");
    let out = {
        let request = InvokeRequest {
            cmd: "debug_node_list_frame".into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: if cfg!(any(windows, target_os = "android")) {
                "http://tauri.localhost"
            } else {
                "tauri://localhost"
            }
            .parse()
            .unwrap(),
            body: InvokeBody::Json(json!({"count": 100_000})),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        };
        match get_ipc_response(&w, request).unwrap() {
            InvokeResponseBody::Raw(b) => b,
            InvokeResponseBody::Json(_) => panic!("expected raw bytes"),
        }
    };
    let (meta, rows) = atlas_api::frame::decode_node_list(&out).unwrap();
    assert_eq!((meta.total, rows.len()), (100_000, 100_000));
    assert!(rows.iter().any(|r| r.id > (1 << 53)));
}

#[test]
fn binary_commands_list_is_routed() {
    // Every listed raw-byte command is reachable; the list and the handler
    // cannot drift apart silently.
    let (app, _) = app(true);
    let w = webview(&app, "main");
    for cmd in BINARY_COMMANDS {
        let err = invoke_raw(&w, cmd, InvokeBody::Raw(vec![]), &[]);
        // Reaching the command means its error is an ApiError or it answers;
        // an unrouted name would say "not found".
        if let Err(e) = err {
            assert!(!e.to_string().contains("not found"), "{cmd}: {e}");
        }
    }
}

/// A main thread with the navigation fixture city: it drains with the
/// camera and flies each flight out at 60 Hz on a fake clock.
fn with_nav_session(app: &App<MockRuntime>) -> std::thread::JoinHandle<()> {
    use crate::nav::{NavCtx, level::fixture::levels, world::fixture::world};
    use crate::session::Session;
    let (wake_tx, wake_rx) = std::sync::mpsc::channel::<()>();
    let wake_tx = Mutex::new(wake_tx);
    let (mut session, handle) = Session::new(
        hub_of(app),
        Arc::new(move || {
            let _ = wake_tx.lock().unwrap().send(());
        }),
    );
    session.set_nav_world(Arc::new(world()));
    session.nav_mut().set_scene(levels().data);
    app.manage(handle);
    std::thread::spawn(move || {
        let mut camera = atlas_render::MapCamera::default();
        camera.set_viewport(1600, 1000);
        let mut now = 0.0;
        while wake_rx.recv().is_ok() {
            loop {
                let mut ctx = NavCtx {
                    camera: &mut camera,
                    view: crate::layout::PxRect::default(),
                    now_ms: now,
                    map_level: None,
                    bounds: (glam::DVec2::ZERO, glam::DVec2::ONE),
                };
                session.drain_with(Some(&mut ctx));
                session.nav_frame(&mut ctx);
                session.map_camera(&camera, now);
                now += 1000.0 / 60.0;
                if !session.wants_frame() {
                    break;
                }
            }
        }
    })
}

#[test]
fn navigation_commands_round_trip_through_the_main_thread() {
    let (app, _) = app(true);
    let _main = with_nav_session(&app);
    let w = webview(&app, "main");
    let file = "0000000000000096"; // 150
    for (cmd, body) in [
        ("fit_all", json!({})),
        ("fly_to", json!({"target": {"node": file, "level": null}})),
        ("jump_to_level", json!({"level": "files"})),
        ("go_up", json!({})),
        ("zoom_into", json!({"node": "0000000000000015"})),
        ("set_heading", json!({"heading": 0.5})),
        ("pan_to", json!({"centre": [30.0, -40.0]})),
        ("history_back", json!({})),
        ("history_forward", json!({})),
    ] {
        assert_eq!(invoke(&w, cmd, body).unwrap(), Value::Null, "{cmd}");
        // The fake clock flies a flight out in well under this.
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let snap = snapshot(invoke(&w, "get_snapshot", json!({})).unwrap());
    let c = snap.camera.centre;
    assert!(
        (c[0] - 30.0).abs() < 1e-3 && (c[1] + 40.0).abs() < 1e-3,
        "{c:?}"
    );
    assert_eq!(
        snap.location.unit.map(|u| u.name),
        Some("core".to_owned()),
        "the district's name from the layout"
    );

    let err = invoke(
        &w,
        "fly_to",
        json!({"target": {"node": "00000000000fffff", "level": null}}),
    )
    .unwrap_err();
    assert_eq!(err["code"], "notFound");
    assert!(invoke(&w, "set_heading", json!({"heading": null})).is_err());
    assert!(invoke(&w, "jump_to_level", json!({"level": "street"})).is_err());
    assert!(invoke(&w, "pan_to", json!({"centre": [1.0]})).is_err());
}

/// Calls `cmd` and returns whatever body it answers with.
fn invoke_any(
    webview: &WebviewWindow<MockRuntime>,
    cmd: &str,
    body: InvokeBody,
    headers: &[(&str, &str)],
) -> Result<InvokeResponseBody, Value> {
    let mut map = tauri::http::HeaderMap::new();
    for (k, v) in headers {
        map.insert(
            tauri::http::header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
            v.parse().unwrap(),
        );
    }
    let request = InvokeRequest {
        cmd: cmd.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: if cfg!(any(windows, target_os = "android")) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        }
        .parse()
        .unwrap(),
        body,
        headers: map,
        invoke_key: INVOKE_KEY.to_string(),
    };
    get_ipc_response(webview, request)
}

/// The file commands (#142) under the mock runtime: read, open, save with
/// a stale and a fresh hash, stat, close, and `fileChangedOnDisk` on the
/// event stream for a change that is not Atlas's own.
#[test]
fn file_commands_read_save_and_watch() {
    use crate::files::resolve::tests::FakePaths;
    use atlas_api::frame::{FileMeta, Frame};
    use atlas_api::{ChangedFiles, SaveOutcome};
    use std::sync::Arc;

    let (app, seen) = app(true);
    let w = webview(&app, "main");
    let node = atlas_api::NodeId::from(atlas_core::NodeId(7));
    // No repository yet.
    let err = invoke_raw(
        &w,
        "read_file",
        InvokeBody::Json(json!({"node": node})),
        &[],
    );
    assert_eq!(err.unwrap_err()["code"], "noRepository");

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.rs"), "fn a() {}\r\n").unwrap();
    let paths: Arc<dyn NodePaths> = Arc::new(FakePaths::new(dir.path(), &[(7, "a.rs")]));
    app.manage(paths);
    let hub = hub_of(&app);
    invoke(&w, "subscribe", json!({"channel": "__CHANNEL__:3"})).unwrap();

    let read = |cmd: &str| {
        let out = invoke_raw(&w, cmd, InvokeBody::Json(json!({"node": node})), &[]).unwrap();
        Frame::<FileMeta>::decode(&out).unwrap()
    };
    let f = read("open_file");
    assert_eq!(f.payload, b"fn a() {}\n");
    assert_eq!(f.meta.name, "a.rs");
    assert_eq!(read("read_file").meta, f.meta);
    let stat: FileMeta =
        serde_json::from_value(invoke(&w, "stat_file", json!({"node": node})).unwrap()).unwrap();
    assert_eq!(stat, f.meta);

    let save = |hash: &str, text: &str| {
        let body = invoke_any(
            &w,
            "save_file",
            InvokeBody::Raw(text.as_bytes().to_vec()),
            &[("x-atlas-node", &node.0), ("x-atlas-expected-hash", hash)],
        )
        .unwrap();
        body.deserialize::<SaveOutcome>().unwrap()
    };
    let stale = "0".repeat(64);
    assert!(matches!(save(&stale, "x"), SaveOutcome::Conflict { .. }));
    let SaveOutcome::Saved { disk_hash } = save(&f.meta.disk_hash, "fn b() {}\n") else {
        panic!("not saved");
    };
    assert_eq!(
        std::fs::read(dir.path().join("a.rs")).unwrap(),
        b"fn b() {}\r\n"
    );
    // A missing header is an API error.
    assert!(invoke_any(&w, "save_file", InvokeBody::Raw(vec![]), &[]).is_err());

    // The watcher names the file after our own save: no event. Then
    // someone else writes it: one event.
    let changed = |generation| ApiEvent::FilesChanged {
        changed_files: ChangedFiles {
            generation,
            nodes: vec![node.clone()],
            more: false,
        },
    };
    hub.publish(changed(1));
    // Atomically (a rename), so the check of the first change cannot see a
    // half-written file and report it as a change of its own.
    std::fs::write(dir.path().join("a.rs.tmp"), "theirs\n").unwrap();
    std::fs::rename(dir.path().join("a.rs.tmp"), dir.path().join("a.rs")).unwrap();
    hub.publish(changed(2));
    let start = std::time::Instant::now();
    let disk_events = || {
        seen.lock()
            .unwrap()
            .iter()
            .filter_map(|(_, _, e)| match &e.event {
                ApiEvent::FileChangedOnDisk { disk_change } => Some(disk_change.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    while disk_events().is_empty() {
        assert!(start.elapsed().as_secs() < 10, "no fileChangedOnDisk");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let ev = disk_events();
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].node.as_ref(), Some(&node));
    assert_ne!(ev[0].disk_hash.as_deref(), Some(disk_hash.as_str()));
    assert!(!ev[0].deleted);
    assert_eq!(hub.snapshot().unwrap().disk_change, ev[0]);

    invoke(&w, "close_file", json!({"node": node})).unwrap();
}

fn temp_folder(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("atlas-api-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

#[test]
fn recent_commands_list_open_and_forget_by_id() {
    let (app, _seen) = app(true);
    let cache = temp_folder("recent-cache");
    let _ = std::fs::remove_file(cache.join("recent.json"));
    let store = Arc::new(crate::recent::RecentStore::new(&cache));
    let here = temp_folder("recent-here");
    let gone = cache.join("never-made");
    store.record(&gone).unwrap();
    store.record(&here).unwrap();
    app.manage(store.clone());
    let _main = with_session(&app, true);
    let w = webview(&app, "main");

    let list = invoke(&w, "list_recent", json!({})).unwrap();
    let rows = list.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["exists"], true);
    assert_eq!(
        rows[1]["exists"], false,
        "a missing folder is listed, not dropped"
    );
    assert!(
        rows[0].get("path").is_none(),
        "no raw path goes to the page"
    );
    let (id_here, id_gone) = (rows[0]["id"].clone(), rows[1]["id"].clone());

    // A folder that is gone is refused; an id the list lacks is not found.
    let err = invoke(&w, "open_recent", json!({"id": id_gone})).unwrap_err();
    assert_eq!(err["code"], "refused");
    let err = invoke(&w, "open_recent", json!({"id": 999})).unwrap_err();
    assert_eq!(err["code"], "notFound");
    assert_eq!(
        invoke(&w, "open_recent", json!({"id": id_here})).unwrap(),
        Value::Null
    );

    assert_eq!(
        invoke(&w, "forget_recent", json!({"id": id_gone})).unwrap(),
        Value::Null
    );
    let err = invoke(&w, "forget_recent", json!({"id": id_gone})).unwrap_err();
    assert_eq!(err["code"], "notFound");
    let list = invoke(&w, "list_recent", json!({})).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn recent_commands_without_a_cache_folder_list_nothing() {
    let (app, _seen) = app(true);
    let _main = with_session(&app, true);
    let w = webview(&app, "main");
    assert_eq!(invoke(&w, "list_recent", json!({})).unwrap(), json!([]));
    let err = invoke(&w, "open_recent", json!({"id": 0})).unwrap_err();
    assert_eq!(err["code"], "notFound");
}

#[test]
fn open_in_editor_launches_through_the_state_launcher() {
    use crate::editor::SharedLauncher;
    use atlas_bridge::{Launch, RecordingLauncher};

    let (app, _seen) = app(true);
    let w = webview(&app, "main");
    let node = atlas_api::NodeId::from(atlas_core::NodeId(7));
    // No repository yet.
    let err = invoke(&w, "open_in_editor", json!({"node": node}));
    assert_eq!(err.unwrap_err()["code"], "noRepository");

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.rs"), "fn a() {}\n").unwrap();
    let paths: Arc<dyn NodePaths> = Arc::new(crate::files::resolve::tests::FakePaths::new(
        dir.path(),
        &[(7, "a.rs")],
    ));
    app.manage(paths);
    let recorder = Arc::new(RecordingLauncher::default());
    let shared: SharedLauncher = recorder.clone();
    app.manage(shared);

    invoke(
        &w,
        "open_in_editor",
        json!({"node": node, "line": 4, "column": 2}),
    )
    .unwrap();
    let launched = recorder.launched.lock().unwrap().clone();
    let [Launch::Url(url)] = launched.as_slice() else {
        panic!("one URL launch expected: {launched:?}");
    };
    assert!(
        url.starts_with("vscode://file/") && url.ends_with("/a.rs:4:2"),
        "{url}"
    );

    // An id the graph does not have starts nothing.
    let other = atlas_api::NodeId::from(atlas_core::NodeId(8));
    let err = invoke(&w, "open_in_editor", json!({"node": other})).unwrap_err();
    assert_eq!(err["code"], "notFound");
    assert_eq!(recorder.launched.lock().unwrap().len(), 1);

    let _main = with_session(&app, true);
    app.manage(crate::editor::Settings {
        file: Some(dir.path().join("settings.toml")),
        override_id: None,
        ..Default::default()
    });
    let set = |id: &str| {
        invoke(
            &w,
            "set_editor",
            json!({"id": id, "args": [], "browse": false}),
        )
    };
    assert_eq!(set("cursor").unwrap(), true);
    assert_eq!(set("unknown").unwrap_err()["code"], "refused");
    let options = invoke(&w, "editor_options", json!({})).unwrap();
    assert_eq!(options["selected"], "cursor");
    invoke(&w, "open_in_editor", json!({"node": node})).unwrap();
    let recorded = recorder.launched.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert!(matches!(&recorded[1], Launch::Url(u) if u.starts_with("cursor://file/")));
}

/// The bytes on disk after the editor's exact output is saved through the
/// real `save_file` command (#144): the cases in
/// `ui/src/code/save-fixture.json`, whose editor side
/// `ui/src/code/save.test.ts` checks with CodeMirror.
#[test]
fn editor_output_saves_exactly_through_save_file() {
    use crate::files::resolve::tests::FakePaths;
    use atlas_api::SaveOutcome;
    use atlas_api::frame::{FileMeta, Frame};

    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../ui/src/code/save-fixture.json");
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    assert!(cases.len() >= 3);

    let (app, _) = app(true);
    let w = webview(&app, "main");
    let dir = tempfile::tempdir().unwrap();
    let ids: Vec<(u64, String)> = (0..cases.len())
        .map(|i| (i as u64 + 1, format!("f{i}.txt")))
        .collect();
    for ((_, name), c) in ids.iter().zip(cases) {
        std::fs::write(dir.path().join(name), c["disk"].as_str().unwrap()).unwrap();
    }
    let refs: Vec<(u64, &str)> = ids.iter().map(|(i, n)| (*i, n.as_str())).collect();
    let paths: Arc<dyn NodePaths> = Arc::new(FakePaths::new(dir.path(), &refs));
    app.manage(paths);

    for ((n, name), c) in ids.iter().zip(cases) {
        let label = c["name"].as_str().unwrap();
        let node = atlas_api::NodeId::from(atlas_core::NodeId(*n));
        let out = invoke_raw(
            &w,
            "open_file",
            InvokeBody::Json(json!({"node": node})),
            &[],
        )
        .unwrap();
        let f = Frame::<FileMeta>::decode(&out).unwrap();
        assert_eq!(
            std::str::from_utf8(&f.payload).unwrap(),
            c["before"].as_str().unwrap(),
            "{label}: editor text"
        );
        let saved = invoke_any(
            &w,
            "save_file",
            InvokeBody::Raw(c["after"].as_str().unwrap().as_bytes().to_vec()),
            &[
                ("x-atlas-node", &node.0),
                ("x-atlas-expected-hash", &f.meta.disk_hash),
            ],
        )
        .unwrap()
        .deserialize::<SaveOutcome>()
        .unwrap();
        assert!(matches!(saved, SaveOutcome::Saved { .. }), "{label}");
        assert_eq!(
            std::fs::read(dir.path().join(name)).unwrap(),
            c["saved"].as_str().unwrap().as_bytes(),
            "{label}: bytes on disk"
        );
        invoke(&w, "close_file", json!({"node": node})).unwrap();
    }
}

/// What the test's main thread does with the session besides draining.
type MainJob = Box<dyn FnOnce(&mut crate::session::Session) + Send>;

/// A session on its own "main thread" with a lookup where ids 1 to 9 are
/// files; `jobs` runs work on it as the shell would.
fn with_file_session(
    app: &App<MockRuntime>,
) -> (
    std::sync::mpsc::Sender<Option<MainJob>>,
    std::thread::JoinHandle<()>,
) {
    use crate::session::{NodeLookup, Session};
    struct Files;
    impl NodeLookup for Files {
        fn node(&self, id: &atlas_api::NodeId) -> Result<atlas_api::NodeRef, atlas_api::ApiError> {
            let n = id.parse()?.0;
            if (1..10).contains(&n) {
                Ok(atlas_api::NodeRef {
                    id: id.clone(),
                    kind: atlas_api::NodeKind::File,
                    name: format!("f{n}.rs"),
                    path: None,
                })
            } else {
                Err(atlas_api::ApiError::new(
                    ErrorCode::NotFound,
                    "no such node",
                ))
            }
        }
    }
    let (tx, rx) = std::sync::mpsc::channel::<Option<MainJob>>();
    let wake = Mutex::new(tx.clone());
    let (mut session, handle) = Session::new(
        hub_of(app),
        Arc::new(move || {
            let _ = wake.lock().unwrap().send(None);
        }),
    );
    session.set_lookup(Box::new(Files));
    app.manage(handle);
    let main = std::thread::spawn(move || {
        while let Ok(job) = rx.recv() {
            session.drain();
            if let Some(job) = job {
                job(&mut session);
            }
        }
    });
    (tx, main)
}

/// The close handshake (#144) through the real commands: the page marks a
/// file unsaved, the shell's close is held and the page told, Cancel keeps
/// the window, and `confirm_close` lets the shell close it.
#[test]
fn close_handshake_through_the_commands() {
    let (app, seen) = app(true);
    let (jobs, _main) = with_file_session(&app);
    let on_main = |f: fn(&mut crate::session::Session) -> bool| {
        let (tx, rx) = std::sync::mpsc::channel();
        jobs.send(Some(Box::new(move |s| tx.send(f(s)).unwrap())))
            .unwrap();
        rx.recv().unwrap()
    };
    let w = webview(&app, "main");
    invoke(&w, "subscribe", json!({"channel": "__CHANNEL__:4"})).unwrap();
    let node = "0000000000000003";
    // Nothing unsaved: the window closes at once.
    assert!(on_main(|s| s.request_close()));
    invoke(&w, "set_unsaved", json!({"node": node, "unsaved": true})).unwrap();
    // A malformed id is refused.
    assert!(invoke(&w, "set_unsaved", json!({"node": "xyz", "unsaved": true})).is_err());
    // A stray answer is refused.
    assert_eq!(
        invoke(&w, "confirm_close", json!({"discard": true})).unwrap_err()["code"],
        "refused"
    );
    // The close is held; the page hears of it.
    assert!(!on_main(|s| s.request_close()));
    assert!(!on_main(|s| s.take_close()));
    // Save all left the file unsaved: refused, still open.
    assert_eq!(
        invoke(&w, "confirm_close", json!({"discard": false})).unwrap_err()["code"],
        "refused"
    );
    // Saved after all: the page clears the flag and confirms.
    invoke(&w, "set_unsaved", json!({"node": node, "unsaved": false})).unwrap();
    invoke(&w, "confirm_close", json!({"discard": false})).unwrap();
    assert!(on_main(|s| s.take_close()));
    assert!(on_main(|s| s.request_close()));
    hub_of(&app).flush();
    let events: Vec<ApiEvent> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(c, _, _)| *c == 4)
        .map(|(_, _, e)| e.event.clone())
        .filter(|e| {
            matches!(
                e,
                ApiEvent::UnsavedChanged { .. } | ApiEvent::CloseRequested { .. }
            )
        })
        .collect();
    let id = atlas_api::NodeId(node.to_owned());
    assert_eq!(
        events,
        [
            ApiEvent::UnsavedChanged {
                unsaved: vec![id.clone()]
            },
            ApiEvent::CloseRequested { close_request: 1 },
            ApiEvent::UnsavedChanged { unsaved: vec![] },
        ]
    );
}

/// The connection and tool commands (#423) under the mock runtime, on the
/// queries' fixture store: each answers a `links` frame.
#[test]
fn link_commands_answer_links_frames() {
    use crate::repo::queries::{Answer, Query, run, tests as fx};
    use atlas_api::links::{Grain, LinksSummary, decode_links};
    use std::sync::Arc;

    struct Fixture {
        graph: atlas_graph::Graph,
        store: Mutex<atlas_graph::Store>,
    }
    impl NodePaths for Fixture {
        fn file(&self, _: atlas_core::NodeId) -> Option<FileEntry> {
            None
        }
        fn link_query(&self, q: &Query) -> Result<Answer, atlas_api::ApiError> {
            run(&self.graph, Some(&self.store.lock().unwrap()), q)
        }
    }

    let (app, _) = app(true);
    let w = webview(&app, "main");
    let id = |n| atlas_api::NodeId::from(atlas_core::NodeId(n));
    let err = invoke_raw(
        &w,
        "list_hubs",
        InvokeBody::Json(json!({"includePossible": false})),
        &[],
    );
    assert_eq!(err.unwrap_err()["code"], "noRepository");
    let store = fx::store();
    let graph = atlas_graph::Graph::load(&store, atlas_graph::Load::Structure).unwrap();
    let paths: Arc<dyn NodePaths> = Arc::new(Fixture {
        graph,
        store: Mutex::new(store),
    });
    app.manage(paths);
    let ask = |cmd: &str, args: Value| {
        let out = invoke_raw(&w, cmd, InvokeBody::Json(args), &[]).unwrap();
        decode_links(&out).unwrap()
    };
    let (meta, rows) = ask("get_connections", json!({"node": id(fx::ALPHA)}));
    assert_eq!((meta.grain, rows.len()), (Grain::Symbol, 4));
    let (_, rows) = ask(
        "get_edge_sites",
        json!({"src": id(fx::A1), "dst": id(fx::B1), "kind": "calls"}),
    );
    assert_eq!(
        rows.iter().map(|r| r.line).collect::<Vec<_>>(),
        vec![10, 12]
    );
    // Depth left out: 2.
    let (meta, rows) = ask(
        "get_blast_radius",
        json!({"node": id(fx::A1), "includePossible": false}),
    );
    assert!(matches!(
        meta.summary,
        LinksSummary::BlastRadius { depth: 2, .. }
    ));
    assert_eq!(rows.len(), 4);
    let (meta, _) = ask(
        "get_paths_between",
        json!({"from": id(fx::A1), "to": id(fx::B1)}),
    );
    assert!(matches!(meta.summary, LinksSummary::Paths { paths: 1, .. }));
    assert!(!meta.include_possible);
    let (meta, _) = ask(
        "get_paths_between",
        json!({"from": id(fx::A1), "to": id(fx::B1), "includePossible": true}),
    );
    assert!(meta.include_possible);
    let (meta, _) = ask(
        "list_cycles",
        json!({"modules": true, "includePossible": false}),
    );
    assert!(matches!(
        meta.summary,
        LinksSummary::Cycles { modules: true, .. }
    ));
    let (meta, rows) = ask("list_unused", json!({"includePossible": true}));
    assert_eq!((meta.total, rows.len()), (3, 3));
    let (meta, rows) = ask("list_hubs", json!({"includePossible": false}));
    assert!(rows.is_empty() && matches!(meta.summary, LinksSummary::Hubs { .. }));
    // A bad id and an unknown node.
    let bad = invoke_raw(
        &w,
        "get_connections",
        InvokeBody::Json(json!({"node": "xyz"})),
        &[],
    );
    assert_eq!(bad.unwrap_err()["code"], "notFound");
    let gone = invoke_raw(
        &w,
        "get_connections",
        InvokeBody::Json(json!({"node": id(999)})),
        &[],
    );
    assert_eq!(gone.unwrap_err()["code"], "notFound");
}
