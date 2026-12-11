//! Input forwarding from the web layer to the renderer (SDD 18.8, #12).
//!
//! The page's full-window input surface turns each pointer, wheel and key
//! event into one 40-byte record ([`message`]) and sends it on the selected
//! [`transport`]. Rust stamps it into the [`queue`] on the main thread; the
//! render loop drains the queue at the start of each frame and moves the
//! camera ([`control`]). `--bench input` measures the delay ([`bench`]).
//!
//! Only the commands registered in [`commands`] are exposed to the page:
//! one input record, the Rust clock, the page's start-up facts, the input
//! configuration and, in bench mode, the results of one transport.

pub mod bench;
pub mod control;
pub mod message;
pub mod queue;
pub mod transport;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::ipc::{InvokeBody, Request};
use tauri::{AppHandle, State, Wry};

use self::bench::{Bench, BenchPart};
use self::message::{InputMessage, TransportId};
use self::queue::{InputQueue, Path, Pushed};
use self::transport::Transport;

/// Shared by the commands; built on the main thread before the app starts.
pub struct InputState {
    pub queue: Arc<InputQueue>,
    /// The transport in use, or every transport in bench order.
    transports: Vec<Arc<dyn Transport>>,
    current: AtomicUsize,
    bench: Option<Mutex<Bench>>,
    watch: Arc<crate::pagewatch::PageWatch>,
}

impl InputState {
    #[must_use]
    pub fn new(
        queue: Arc<InputQueue>,
        transports: Vec<Arc<dyn Transport>>,
        bench: Option<Bench>,
    ) -> Self {
        assert!(!transports.is_empty(), "at least one transport");
        Self {
            queue,
            transports,
            current: AtomicUsize::new(0),
            bench: bench.map(Mutex::new),
            watch: Arc::default(),
        }
    }

    /// Marked when the page first asks for its configuration.
    #[must_use]
    pub fn watch(&self) -> Arc<crate::pagewatch::PageWatch> {
        self.watch.clone()
    }

    fn current(&self) -> &Arc<dyn Transport> {
        let i = self.current.load(Ordering::Relaxed);
        &self.transports[i.min(self.transports.len() - 1)]
    }

    /// The reply to `input_config`.
    fn config(&self) -> Value {
        let mut v = self.current().page_config();
        if let Some(b) = &self.bench {
            let b = lock(b);
            v["bench"] = b.page_config(self.current.load(Ordering::Relaxed), self.transports.len());
        }
        v
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The record bytes and the path they came by: a raw body is Tauri's
/// `fetch` path, a JSON array of bytes is its `postMessage` path (Tauri
/// serialises a `Uint8Array` payload that way there).
pub fn record_bytes(body: &InvokeBody) -> Result<(Vec<u8>, Path), String> {
    match body {
        InvokeBody::Raw(bytes) => Ok((bytes.clone(), Path::Fetch)),
        InvokeBody::Json(Value::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or_else(|| "input record: not a byte array".to_owned())
            })
            .collect::<Result<Vec<u8>, _>>()
            .map(|b| (b, Path::PostMessage)),
        InvokeBody::Json(_) => Err("input record: expected bytes".into()),
    }
}

/// Wakes the event loop on the main thread and promotes staged events there.
pub fn wake_main(app: &AppHandle<Wry>, queue: &Arc<InputQueue>) {
    let q = queue.clone();
    let _ = app.run_on_main_thread(move || q.promote());
}

/// The commands the page may call. Sync commands, so Tauri runs them on
/// the thread that received the IPC message.
pub mod commands {
    use super::*;

    #[tauri::command]
    pub fn input_event(
        request: Request<'_>,
        state: State<'_, InputState>,
        app: AppHandle<Wry>,
    ) -> Result<(), String> {
        let started = state.queue.clock().now_ms();
        let (bytes, path) = record_bytes(request.body())?;
        let msg = InputMessage::decode(&bytes).map_err(|e| e.to_string())?;
        let pushed = state.queue.push(msg, path);
        if pushed == Pushed::Staged {
            wake_main(&app, &state.queue);
        }
        state
            .queue
            .note_handler(state.queue.clock().now_ms() - started);
        Ok(())
    }

    /// The shell's clock, ms, for the page's offset estimate.
    #[tauri::command]
    pub fn input_clock(state: State<'_, InputState>) -> f64 {
        state.queue.clock().now_ms()
    }

    #[tauri::command]
    pub fn input_config(state: State<'_, InputState>) -> Value {
        state.watch.contact();
        // Each transport's passes start with its page load, so start-up and
        // the previous transport's reload are not counted (#50).
        if let Some(b) = &state.bench {
            let b = lock(b);
            let _ = b.frame_log.take();
            b.frame_log.reset_ready();
            let _ = state.queue.take_handler_log();
        }
        state.config()
    }

    /// What the page found at start-up, logged once per page load.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct PageInfo {
        cross_origin_isolated: bool,
        timer_step_ms: Option<f64>,
        transport: String,
    }

    #[tauri::command]
    pub fn input_page_info(info: PageInfo) {
        eprintln!(
            "atlas input: transport={} cross_origin_isolated={} timer_step_ms={}",
            info.transport,
            info.cross_origin_isolated,
            info.timer_step_ms
                .map_or_else(|| "unknown".to_owned(), |s| s.to_string())
        );
    }

    /// Bench mode: whether the window is visible to the system (it drew
    /// several frames in a row, none occluded, minimised or timed out), so a transport's
    /// measurement may start (#50). Always true outside bench mode.
    #[tauri::command]
    pub fn input_window_ready(state: State<'_, InputState>) -> bool {
        state
            .bench
            .as_ref()
            .is_none_or(|b| lock(b).frame_log.window_ready())
    }

    /// Bench mode: the page gives up (the window never became visible). No
    /// report: nothing valid was measured; the shell exits with 1.
    #[tauri::command]
    pub fn input_bench_abort(
        reason: String,
        state: State<'_, InputState>,
        app: AppHandle<Wry>,
    ) -> Result<(), String> {
        if state.bench.is_none() {
            return Err("not in bench mode".into());
        }
        eprintln!("atlas input bench: {reason}; no report was written");
        app.exit(1);
        Ok(())
    }

    /// Bench mode: the window is visible and this transport's measurement
    /// starts. Drops what was logged while the page waited (render passes,
    /// events such as the click that raised the window, handler times), so
    /// the transport's numbers cover the measurement only (#50).
    #[tauri::command]
    pub fn input_bench_begin(state: State<'_, InputState>) -> Result<(), String> {
        let Some(bench) = &state.bench else {
            return Err("not in bench mode".into());
        };
        state.queue.promote();
        let _ = state.queue.take_log();
        let _ = state.queue.take_handler_log();
        let b = lock(bench);
        let _ = b.frame_log.take();
        b.frame_log.begin_measurement();
        Ok(())
    }

    /// Bench mode: brings the main window to the front before a transport is
    /// measured again after a disturbed attempt (#50). On macOS tao does this
    /// with `makeKeyAndOrderFront` and `activateIgnoringOtherApps`.
    #[tauri::command]
    pub fn input_bench_focus(
        state: State<'_, InputState>,
        app: AppHandle<Wry>,
    ) -> Result<(), String> {
        if state.bench.is_none() {
            return Err("not in bench mode".into());
        }
        use tauri::Manager;
        let window = app.get_window("main").ok_or("no main window")?;
        window.set_focus().map_err(|e| e.to_string())
    }

    /// Bench mode: whether the window stayed visible to the system since the
    /// measurement began (no pass occluded or minimised). The page
    /// discards and repeats a measurement that was not (#50). Always true
    /// outside bench mode.
    #[tauri::command]
    pub fn input_measurement_clean(state: State<'_, InputState>) -> bool {
        state
            .bench
            .as_ref()
            .is_none_or(|b| lock(b).frame_log.measurement_clean())
    }

    /// Bench mode: one transport's results. Replies whether the page should
    /// reload for the next transport; after the last one the report is
    /// written and the shell exits.
    #[tauri::command]
    pub fn input_bench_part(
        part: BenchPart,
        state: State<'_, InputState>,
        app: AppHandle<Wry>,
    ) -> Result<Value, String> {
        let Some(bench) = &state.bench else {
            return Err("not in bench mode".into());
        };
        let index = state.current.load(Ordering::Relaxed);
        let id: TransportId = state.current().id();
        if part.transport != id.as_str() {
            return Err(format!(
                "results for {} while measuring {}",
                part.transport,
                id.as_str()
            ));
        }
        state.queue.promote();
        let log = state.queue.take_log();
        let handler_ms = state.queue.take_handler_log();
        let mut b = lock(bench);
        b.add_part(id, part, &log, handler_ms);
        if index + 1 < state.transports.len() {
            state.current.store(index + 1, Ordering::Relaxed);
            return Ok(json!({ "done": false }));
        }
        let code = match b.finish() {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("atlas input bench: {e:#}");
                1
            }
        };
        app.exit(code);
        Ok(json!({ "done": true }))
    }
}

/// Adds `source` to the `connect-src` directive of a CSP string, creating
/// the directive from `default-src` when it is missing (CSP falls back to
/// `default-src` for connections).
#[must_use]
pub fn add_connect_src(csp: &str, source: &str) -> String {
    let mut directives: Vec<(String, Vec<String>)> = csp
        .split(';')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| {
            let mut parts = d.split_whitespace();
            let name = parts.next().unwrap_or_default().to_owned();
            (name, parts.map(str::to_owned).collect())
        })
        .collect();
    if let Some((_, sources)) = directives.iter_mut().find(|(n, _)| n == "connect-src") {
        if !sources.iter().any(|s| s == source) {
            sources.push(source.to_owned());
        }
    } else {
        let mut sources = directives
            .iter()
            .find(|(n, _)| n == "default-src")
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| vec!["'self'".to_owned()]);
        sources.retain(|s| s != "'none'");
        sources.push(source.to_owned());
        directives.push(("connect-src".to_owned(), sources));
    }
    directives
        .into_iter()
        .map(|(n, s)| {
            if s.is_empty() {
                n
            } else {
                format!("{n} {}", s.join(" "))
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::message::{Kind, sample};

    #[test]
    fn record_bytes_tells_the_paths_apart() {
        let rec = sample(Kind::Wheel, 3).encode().to_vec();
        let (b, p) = record_bytes(&InvokeBody::Raw(rec.clone())).unwrap();
        assert_eq!((b, p), (rec.clone(), Path::Fetch));
        let json = Value::Array(rec.iter().map(|&x| json!(x)).collect());
        let (b, p) = record_bytes(&InvokeBody::Json(json)).unwrap();
        assert_eq!((b, p), (rec, Path::PostMessage));
        assert!(record_bytes(&InvokeBody::Json(json!([1, 256]))).is_err());
        assert!(record_bytes(&InvokeBody::Json(json!([1, -1]))).is_err());
        assert!(record_bytes(&InvokeBody::Json(json!({"a": 1}))).is_err());
    }

    #[test]
    fn connect_src_is_added_once() {
        let base =
            "default-src 'self'; connect-src 'self' ipc: http://ipc.localhost; object-src 'none'";
        let out = add_connect_src(base, "ws://127.0.0.1:4000");
        assert_eq!(
            out,
            "default-src 'self'; connect-src 'self' ipc: http://ipc.localhost ws://127.0.0.1:4000; object-src 'none'"
        );
        assert_eq!(add_connect_src(&out, "ws://127.0.0.1:4000"), out);
        assert_eq!(
            add_connect_src("default-src 'self'; object-src 'none'", "ws://127.0.0.1:1"),
            "default-src 'self'; object-src 'none'; connect-src 'self' ws://127.0.0.1:1"
        );
        assert_eq!(
            add_connect_src("default-src 'none'", "ws://127.0.0.1:1"),
            "default-src 'none'; connect-src ws://127.0.0.1:1"
        );
    }
}
