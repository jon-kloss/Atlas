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

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[cfg(debug_assertions)]
use atlas_api::frame::{BytesMeta, Frame, NodeListMeta, NodeRow, encode_node_list};
use atlas_api::frame::{SpanRow, SpansMeta, encode_spans};
use atlas_api::{ApiError, ErrorCode, NodeId};
use atlas_core::Lang;
use atlas_parse::highlight::{self, CLASS_NAMES, Highlighted};
use serde_json::Value;
use tauri::ipc::{Invoke, InvokeBody, Request, Response};
use tauri::{Manager, Runtime};

/// The raw-bytes commands, by the name Tauri routes them on. Debug builds
/// only: the echo pair exists for tests and the functional tester.
#[cfg(debug_assertions)]
pub const BINARY_COMMANDS: &[&str] = &[
    "debug_echo_frame",
    "debug_node_list_frame",
    "highlight_file",
    "highlight_text",
];
#[cfg(not(debug_assertions))]
pub const BINARY_COMMANDS: &[&str] = &["highlight_file", "highlight_text"];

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

/// Where the open repository keeps a file. #124 (session state) manages one
/// as `Arc<dyn NodePaths>`; until it does, the highlight commands answer
/// `notFound`.
pub trait NodePaths: Send + Sync {
    /// The file's path on disk, or `None` if the node is not a known file.
    fn file_path(&self, node: atlas_core::NodeId) -> Option<PathBuf>;
}

/// The request in flight, so that a newer request stops an older one.
static CURRENT: Mutex<Option<Arc<AtomicUsize>>> = Mutex::new(None);

/// Starts a request: cancels the previous one and returns this one's flag.
fn begin_request() -> Arc<AtomicUsize> {
    let flag = Arc::new(AtomicUsize::new(0));
    let mut cur = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = cur.replace(flag.clone()) {
        old.store(1, Ordering::Relaxed);
    }
    flag
}

fn resolve<R: Runtime>(app: &tauri::AppHandle<R>, node: &NodeId) -> Result<PathBuf, ApiError> {
    let id = node.parse()?;
    let paths = app
        .try_state::<Arc<dyn NodePaths>>()
        .ok_or_else(|| ApiError::new(ErrorCode::NoRepository, "no repository is open"))?;
    paths
        .file_path(id)
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "not a file of this repository"))
}

/// The `spans` frame for a highlight result.
pub fn spans_frame(h: &Highlighted) -> Result<Vec<u8>, ApiError> {
    let meta = SpansMeta {
        count: 0,
        skipped: h.skipped.clone(),
        class_names: CLASS_NAMES.iter().map(|n| (*n).to_owned()).collect(),
    };
    let rows: Vec<SpanRow> = h
        .spans
        .iter()
        .map(|s| SpanRow {
            start: s.start,
            end: s.end,
            class: s.class as u8,
        })
        .collect();
    encode_spans(&meta, &rows).map_err(internal)
}

/// Highlights the file at `path` and returns the frame. A file that is not
/// UTF-8 is answered as `skipped`.
///
/// NOTE (#142): this reads the file itself. When `read_file` lands, read
/// through its reader so the text is identical to what the editor was sent
/// (line endings included); offsets depend on it.
pub fn highlight_path(path: &std::path::Path, cancel: &AtomicUsize) -> Result<Vec<u8>, ApiError> {
    // Over the limit: say so without reading a possibly huge file.
    if std::fs::metadata(path).is_ok_and(|m| m.len() > highlight::MAX_BYTES as u64) {
        return spans_frame(&Highlighted {
            spans: Vec::new(),
            skipped: Some(format!("file is over {} bytes", highlight::MAX_BYTES)),
        });
    }
    let bytes = std::fs::read(path).map_err(|e| {
        let code = if e.kind() == std::io::ErrorKind::NotFound {
            ErrorCode::NotFound
        } else {
            ErrorCode::Internal
        };
        ApiError::new(code, format!("cannot read the file: {e}"))
    })?;
    let h = match String::from_utf8(bytes) {
        Ok(text) => highlight_text_of(Lang::from_path(path), &text, cancel),
        Err(_) => Highlighted {
            spans: Vec::new(),
            skipped: Some("file is not valid UTF-8".into()),
        },
    };
    spans_frame(&h)
}

fn highlight_text_of(lang: Lang, text: &str, cancel: &AtomicUsize) -> Highlighted {
    let mut h = highlight::highlight(lang, text, Some(cancel));
    // Only a stop through the flag is renamed; a real limit keeps its reason.
    if h.skipped.as_deref() == Some("Cancelled") {
        h.skipped = Some("cancelled by a newer request".into());
    }
    h
}

/// Highlights the file `node` names, as a `spans` frame. A newer highlight
/// request stops this one.
#[tauri::command]
pub async fn highlight_file<R: Runtime>(
    app: tauri::AppHandle<R>,
    node: NodeId,
) -> Result<Response, ApiError> {
    let path = resolve(&app, &node)?;
    let cancel = begin_request();
    let bytes = tauri::async_runtime::spawn_blocking(move || highlight_path(&path, &cancel))
        .await
        .map_err(internal)??;
    Ok(Response::new(bytes))
}

/// Highlights the text in the raw request body (UTF-8, exactly what the
/// editor holds) in the language of the file named by the `x-atlas-node`
/// header. Answers with a `spans` frame.
#[tauri::command]
pub async fn highlight_text<R: Runtime>(
    app: tauri::AppHandle<R>,
    request: Request<'_>,
) -> Result<Response, ApiError> {
    let node = request
        .headers()
        .get("x-atlas-node")
        .and_then(|v| v.to_str().ok())
        .map(|v| NodeId(v.to_owned()))
        .ok_or_else(|| ApiError::new(ErrorCode::Refused, "missing x-atlas-node header"))?;
    let path = resolve(&app, &node)?;
    let body = request_bytes(request.body())?.into_owned();
    let text = String::from_utf8(body)
        .map_err(|_| ApiError::new(ErrorCode::Refused, "the text is not valid UTF-8"))?;
    let cancel = begin_request();
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        spans_frame(&highlight_text_of(Lang::from_path(&path), &text, &cancel))
    })
    .await
    .map_err(internal)??;
    Ok(Response::new(bytes))
}

/// The handler for [`BINARY_COMMANDS`].
#[cfg(debug_assertions)]
pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        debug_echo_frame,
        debug_node_list_frame,
        highlight_file,
        highlight_text
    ]
}

#[cfg(not(debug_assertions))]
pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![highlight_file, highlight_text]
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_api::frame::decode_spans;

    #[test]
    fn highlights_a_file_into_a_spans_frame() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.rs");
        std::fs::write(&p, "fn main() { let s = \"😀\"; }\n").unwrap();
        let bytes = highlight_path(&p, &AtomicUsize::new(0)).unwrap();
        let (meta, rows) = decode_spans(&bytes).unwrap();
        assert_eq!(meta.count as usize, rows.len());
        assert!(meta.skipped.is_none() && !rows.is_empty());
        assert_eq!(meta.class_names.len(), CLASS_NAMES.len());
        assert_eq!(meta.class_names[rows[0].class as usize], "keyword");
        assert_eq!((rows[0].start, rows[0].end), (0, 2));
    }

    #[test]
    fn unknown_language_binary_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let none = AtomicUsize::new(0);
        let txt = dir.path().join("a.txt");
        std::fs::write(&txt, "fn x").unwrap();
        let (m, r) = decode_spans(&highlight_path(&txt, &none).unwrap()).unwrap();
        assert!(r.is_empty() && m.skipped.is_none());
        let bin = dir.path().join("b.rs");
        std::fs::write(&bin, [0xff, 0xfe, 0, 1]).unwrap();
        let (m, r) = decode_spans(&highlight_path(&bin, &none).unwrap()).unwrap();
        assert!(r.is_empty() && m.skipped.is_some());
        let err = highlight_path(&dir.path().join("gone.rs"), &none).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    #[test]
    fn a_newer_request_cancels_the_older() {
        let first = begin_request();
        let second = begin_request();
        assert_eq!(first.load(Ordering::Relaxed), 1);
        assert_eq!(second.load(Ordering::Relaxed), 0);
        let h = highlight_text_of(Lang::Rust, &"fn a() {}\n".repeat(2000), &first);
        assert_eq!(h.skipped.as_deref(), Some("cancelled by a newer request"));
    }
}
