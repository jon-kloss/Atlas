//! The code panel's file commands (#142). The work is in [`crate::files`];
//! these wrappers run it on the blocking pool, so the main thread never
//! touches the disk (SDD 18.6).
//!
//! - `read_file`, `open_file` (binary): a `file` frame, [`FileMeta`] and
//!   the editor text. `open_file` also watches the file for changes on
//!   disk (`fileChangedOnDisk`) until `close_file`.
//! - `save_file` (binary request): the editor text as a raw body, the node
//!   in `x-atlas-node`, the hash the editor last saw in
//!   `x-atlas-expected-hash`; answers a [`SaveOutcome`].
//! - `stat_file`, `close_file`: JSON.

use std::sync::Arc;

use atlas_api::file::{EXPECTED_HASH_HEADER, NODE_HEADER};
use atlas_api::frame::FileMeta;
use atlas_api::{ApiError, ErrorCode, NodeId, SaveOutcome};
use tauri::ipc::{Request, Response};
use tauri::{AppHandle, Manager, Runtime};

use super::{EventHub, node_paths, request_bytes};
use crate::files::{Files, file_frame, file_meta, parse_expected};

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::Internal, e.to_string())
}

/// The window's [`Files`], made at the first file command after a
/// repository opened. Blocks (it subscribes to the event hub): call it on
/// the blocking pool.
fn files<R: Runtime>(app: &AppHandle<R>) -> Result<Arc<Files>, ApiError> {
    // One maker at a time, so exactly one `Files` subscribes; it is kept
    // only once it has, so a failed subscription is tried again next time.
    static MAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if let Some(f) = app.try_state::<Arc<Files>>() {
        return Ok(f.inner().clone());
    }
    let _making = MAKING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(f) = app.try_state::<Arc<Files>>() {
        return Ok(f.inner().clone());
    }
    let paths = node_paths(app)?;
    let hub = app.try_state::<EventHub>().map(|h| h.inner().clone());
    let publisher = hub.clone();
    let files = Arc::new(Files::new(
        paths,
        Box::new(move |e| {
            if let Some(h) = &publisher {
                h.publish(e);
            }
        }),
    ));
    if let Some(hub) = hub {
        hub.subscribe("atlas-files", files.change_feed().map_err(internal)?)?;
    }
    app.manage(files.clone());
    Ok(files)
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(internal)?
}

/// The file `node` names, as a `file` frame: its metadata and the editor
/// text (none for a binary file or one over 64 MB).
#[tauri::command]
pub async fn read_file<R: Runtime>(app: AppHandle<R>, node: NodeId) -> Result<Response, ApiError> {
    let id = node.parse()?;
    let bytes = blocking(move || {
        let (r, read) = files(&app)?.read(id)?;
        file_frame(id, &r.entry.name, read)
    })
    .await?;
    Ok(Response::new(bytes))
}

/// As `read_file`, and watches the file: a change on disk by anything but
/// Atlas's own save publishes `fileChangedOnDisk` until `close_file`.
#[tauri::command]
pub async fn open_file<R: Runtime>(app: AppHandle<R>, node: NodeId) -> Result<Response, ApiError> {
    let id = node.parse()?;
    let bytes = blocking(move || {
        let (r, read) = files(&app)?.open(id)?;
        file_frame(id, &r.entry.name, read)
    })
    .await?;
    Ok(Response::new(bytes))
}

/// Saves the editor text in the raw body to the file named by the
/// `x-atlas-node` header, if the bytes on disk still hash to the
/// `x-atlas-expected-hash` header (empty: the editor expects no file, as
/// after it was deleted on disk). Writes nothing otherwise.
#[tauri::command]
pub async fn save_file<R: Runtime>(
    app: AppHandle<R>,
    request: Request<'_>,
) -> Result<SaveOutcome, ApiError> {
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .ok_or_else(|| ApiError::new(ErrorCode::Refused, format!("missing {name} header")))
    };
    let id = NodeId(header(NODE_HEADER)?).parse()?;
    let expected = parse_expected(&header(EXPECTED_HASH_HEADER)?)?;
    let body = request_bytes(request.body())?.into_owned();
    let text = String::from_utf8(body)
        .map_err(|_| ApiError::new(ErrorCode::Refused, "the text is not valid UTF-8"))?;
    blocking(move || files(&app)?.save(id, expected, &text)).await
}

/// The metadata of the file `node` names, without its text.
#[tauri::command]
pub async fn stat_file<R: Runtime>(app: AppHandle<R>, node: NodeId) -> Result<FileMeta, ApiError> {
    let id = node.parse()?;
    blocking(move || {
        let (r, read) = files(&app)?.read(id)?;
        Ok(file_meta(id, &r.entry.name, &read))
    })
    .await
}

/// Stops watching the file `node` names for changes on disk. Closing a
/// file that is not open does nothing.
#[tauri::command]
pub async fn close_file<R: Runtime>(app: AppHandle<R>, node: NodeId) -> Result<(), ApiError> {
    let id = node.parse()?;
    if let Some(f) = app.try_state::<Arc<Files>>() {
        let f = f.inner().clone();
        blocking(move || {
            f.close(id);
            Ok(())
        })
        .await?;
    }
    Ok(())
}
