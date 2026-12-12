//! Commands that move raw bytes (#122). tauri-specta cannot describe them,
//! so they are not in `collect_commands!`; each has a hand-written wrapper
//! in `ui/src/api/binary.ts`, and `BINARY_COMMANDS` lists them for routing.
//!
//! - Rust to page: return `tauri::ipc::Response` holding an encoded frame
//!   (`atlas_api::frame`); the page receives an `ArrayBuffer`.
//! - Page to Rust: take a `tauri::ipc::Request`; the page calls
//!   `invoke(cmd, Uint8Array, { headers })` and the bytes arrive as a raw
//!   body. Small arguments travel in headers. [`request_bytes`] also takes
//!   the JSON array Tauri's `postMessage` fallback produces.
//!
//! Every command is `async`, so encoding never runs on the main thread.

#[cfg(debug_assertions)]
use atlas_api::frame::{BytesMeta, Frame, NodeListMeta, NodeRow, encode_node_list};
use atlas_api::{ApiError, ErrorCode};
use serde_json::Value;
use tauri::Runtime;
use tauri::ipc::{Invoke, InvokeBody};
#[cfg(debug_assertions)]
use tauri::ipc::{Request, Response};

/// The raw-bytes commands, by the name Tauri routes them on. Debug builds
/// only: the echo pair exists for tests and the functional tester.
#[cfg(debug_assertions)]
pub const BINARY_COMMANDS: &[&str] = &["debug_echo_frame", "debug_node_list_frame"];
#[cfg(not(debug_assertions))]
pub const BINARY_COMMANDS: &[&str] = &[];

/// The bytes a request carries, by whichever path they came.
pub fn request_bytes(body: &InvokeBody) -> Result<std::borrow::Cow<'_, [u8]>, ApiError> {
    let bad = || ApiError::new(ErrorCode::Refused, "expected a raw byte body");
    match body {
        InvokeBody::Raw(bytes) => Ok(bytes.as_slice().into()),
        InvokeBody::Json(Value::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or_else(bad)
            })
            .collect::<Result<Vec<u8>, _>>()
            .map(Into::into),
        InvokeBody::Json(_) => Err(bad()),
    }
}

#[cfg(debug_assertions)]
fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::Internal, e.to_string())
}

/// Answers with the bytes it received, wrapped in a `bytes` frame whose
/// `mediaType` is the request's `x-atlas-media-type` header (default
/// `application/octet-stream`). Proves both carriers.
#[cfg(debug_assertions)]
#[tauri::command]
pub async fn debug_echo_frame(request: Request<'_>) -> Result<Response, ApiError> {
    let payload = request_bytes(request.body())?;
    let media_type = request
        .headers()
        .get("x-atlas-media-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    let bytes = Frame::new(BytesMeta { media_type }, payload.into_owned())
        .encode()
        .map_err(internal)?;
    Ok(Response::new(bytes))
}

/// Answers with a `nodeList` frame of `count` made-up rows (at most
/// 1,000,000), ids above 2^53 included.
#[cfg(debug_assertions)]
#[tauri::command]
pub async fn debug_node_list_frame(count: u32) -> Result<Response, ApiError> {
    if count > 1_000_000 {
        return Err(ApiError::new(ErrorCode::Refused, "at most 1,000,000 rows"));
    }
    let rows: Vec<NodeRow> = (0..count)
        .map(|i| NodeRow {
            id: u64::from(i).wrapping_mul(0x9E37_79B9_7F4A_7C15) | (1 << 63),
            kind: atlas_api::NodeKind::File,
            flags: (i % 256) as u8,
            value: i as f32,
            name: format!("src/dir{}/file-{i}.rs", i % 97),
        })
        .collect();
    let meta = NodeListMeta {
        total: count,
        value_unit: "lines".into(),
    };
    Ok(Response::new(
        encode_node_list(&meta, &rows).map_err(internal)?,
    ))
}

/// The handler for [`BINARY_COMMANDS`].
#[cfg(debug_assertions)]
pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![debug_echo_frame, debug_node_list_frame]
}

#[cfg(not(debug_assertions))]
pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    |_invoke| false
}
