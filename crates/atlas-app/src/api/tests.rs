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
    use crate::session::Session;
    let (wake_tx, wake_rx) = std::sync::mpsc::channel::<()>();
    let wake_tx = Mutex::new(wake_tx);
    let (mut session, handle) = Session::new(
        hub_of(app),
        Arc::new(move || {
            let _ = wake_tx.lock().unwrap().send(());
        }),
    );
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
        ("clear_selection", json!({})),
    ] {
        assert_eq!(invoke(&w, cmd, body).unwrap(), Value::Null, "{cmd}");
    }
    // No repository is open: select is refused, and nothing changes.
    let err = invoke(&w, "select", json!({"id": "0000000000000001"})).unwrap_err();
    assert_eq!(err["code"], "noRepository");
    assert!(invoke(&w, "set_lens", json!({"lens": "nope"})).is_err());

    let after = snapshot(invoke(&w, "get_snapshot", json!({})).unwrap());
    assert_eq!(after.lens, atlas_api::LensId::Size);
    assert_eq!(after.mode, atlas_api::MapMode::TwoD);
    assert_eq!(after.theme, atlas_api::Theme::Blueprint);
    hub_of(&app).flush();
    let events: Vec<ApiEvent> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(c, _, _)| *c == 5)
        .map(|(_, _, e)| e.event.clone())
        .collect();
    // Hello, then one event per change: the repeated lens and the empty
    // selection changed nothing.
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
        ]
    );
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
