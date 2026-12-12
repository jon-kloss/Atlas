//! The Tauri side of `atlas-api` (#121): one `async` command wrapper per
//! API command, generic over the Tauri runtime so tests run them under
//! `tauri::test`'s mock runtime, and the event stream ([`EventHub`]).
//!
//! Every wrapper is `async`: Tauri runs sync commands on the main thread,
//! which renders and handles input and must never wait (SDD 18.6). Work that
//! blocks runs on the async runtime's blocking pool.
//!
//! The rule for adding a command or event is in the `atlas-api` crate
//! documentation. The M0 input commands (`crate::input`) are not part of
//! the API: they are a shell-private transport measured by decision 0006.

mod binary;
mod hub;

use std::path::Path;
use std::sync::Arc;

use atlas_api::{ApiError, Backend, Envelope, ErrorCode, Snapshot};
use specta_typescript::Typescript;
use tauri::ipc::{Channel, Invoke};
use tauri::{AppHandle, Manager, Runtime, Webview};
use tauri_specta::{ErrorHandlingMode, collect_commands};

pub use binary::{BINARY_COMMANDS, request_bytes};
pub use hub::{EventHub, Sink};

/// The commands of the API, by the name Tauri routes them on. Every entry
/// of `collect_commands!` in [`builder`] is listed here; a test checks it.
pub const API_COMMANDS: &[&str] = &["get_snapshot", "subscribe"];

/// The tauri-specta builder holding every API command, for the invoke
/// handler and the TypeScript export.
pub fn builder<R: Runtime>() -> tauri_specta::Builder<R> {
    tauri_specta::Builder::<R>::new()
        .commands(collect_commands![get_snapshot::<R>, subscribe::<R>])
        // Metadata of the binary frames (`atlas_api::frame`).
        .typ::<atlas_api::frame::BytesMeta>()
        .typ::<atlas_api::frame::NodeListMeta>()
        .typ::<atlas_api::frame::SpansMeta>()
        .typ::<atlas_api::NodeId>()
        .typ::<atlas_api::NodeKind>()
        .error_handling(ErrorHandlingMode::Result)
}

const BINDINGS_HEADER: &str = "// Generated from crates/atlas-api by `cargo run -p atlas-app --example export-bindings`.\n// Do not edit: crates/atlas-app/tests/bindings.rs fails when this file is stale.";

/// Writes the TypeScript bindings to `path` (normally
/// `ui/src/api/bindings.ts`), with `\n` line endings on every system.
pub fn export_bindings(path: &Path) -> Result<(), String> {
    builder::<tauri::Wry>()
        .export(Typescript::default().header(BINDINGS_HEADER), path)
        .map_err(|e| e.to_string())?;
    // Normalise line endings so the committed file compares byte for byte
    // on Windows too.
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    if text.contains('\r') {
        std::fs::write(path, text.replace("\r\n", "\n")).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// An invoke handler that sends API commands to `api`, raw-byte commands to
/// the binary handler and everything else to `other` (the M0 input commands).
pub fn merge_handlers<R: Runtime>(
    api: impl Fn(Invoke<R>) -> bool + Send + Sync + 'static,
    other: impl Fn(Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    let binary = binary::handler::<R>();
    move |invoke| {
        let cmd = invoke.message.command();
        if API_COMMANDS.contains(&cmd) {
            api(invoke)
        } else if BINARY_COMMANDS.contains(&cmd) {
            binary(invoke)
        } else {
            other(invoke)
        }
    }
}

/// The desktop backend. Its state arrives with #124; today the snapshot is
/// only its sequence number.
pub struct AppBackend;

impl Backend for AppBackend {
    fn get_snapshot(&self) -> Result<Snapshot, ApiError> {
        Ok(Snapshot::default())
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

fn hub<R: Runtime>(app: &AppHandle<R>) -> Result<EventHub, ApiError> {
    app.try_state::<EventHub>()
        .map(|h| h.inner().clone())
        .ok_or_else(|| ApiError::new(ErrorCode::Internal, "no event hub"))
}

/// The current state the interface mirrors, with the `seq` of the last
/// event it reflects.
#[tauri::command]
pub async fn get_snapshot<R: Runtime>(app: AppHandle<R>) -> Result<Snapshot, ApiError> {
    let hub = hub(&app)?;
    blocking(move || hub.snapshot()).await
}

/// Opens this webview's event stream on `channel` and returns the snapshot
/// it starts from. Events on the channel with `seq` at or below the
/// snapshot's are already in it. A `hello` event arrives first; it may
/// arrive before this call resolves. Call again with a fresh channel after
/// a page reload: a channel serves one call, and the new channel replaces
/// this webview's earlier one.
#[tauri::command]
pub async fn subscribe<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    channel: Channel<Envelope>,
) -> Result<Snapshot, ApiError> {
    let hub = hub(&app)?;
    let label = webview.label().to_owned();
    blocking(move || hub.subscribe(&label, channel)).await
}

/// Starts the hub with the desktop backend.
pub fn spawn_hub() -> std::io::Result<EventHub> {
    EventHub::spawn(Arc::new(AppBackend))
}

#[cfg(test)]
mod tests;
