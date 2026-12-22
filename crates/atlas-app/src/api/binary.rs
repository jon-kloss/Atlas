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
use atlas_api::frame::{BytesMeta, Frame};
use atlas_api::frame::{NodeListMeta, NodeRow, encode_node_list};
use atlas_api::frame::{SpanRow, SpansMeta, encode_spans};
use atlas_api::{ApiError, ErrorCode, NodeId};
use atlas_core::Lang;
use atlas_parse::highlight::{self, CLASS_NAMES, Highlighted};

use crate::files::resolve::{Resolved, resolve};
use serde_json::Value;
use tauri::ipc::{Invoke, InvokeBody, Request, Response};
use tauri::{Manager, Runtime};

/// The raw-bytes commands, by the name Tauri routes them on. Debug builds
/// only: the echo pair exists for tests and the functional tester.
#[cfg(debug_assertions)]
pub const BINARY_COMMANDS: &[&str] = &[
    "debug_echo_frame",
    "debug_node_list_frame",
    "get_briefing",
    "get_highlight_marks",
    "get_minimap",
    "highlight_file",
    "highlight_text",
    "list_parse_problems",
    "list_ranked_files",
    "get_block_metrics",
    "list_symbols",
    "get_connections",
    "get_edge_sites",
    "get_blast_radius",
    "get_paths_between",
    "list_cycles",
    "list_unused",
    "list_hubs",
    "read_file",
    "open_file",
    "save_file",
    "set_highlight",
];
#[cfg(not(debug_assertions))]
pub const BINARY_COMMANDS: &[&str] = &[
    "get_briefing",
    "get_highlight_marks",
    "get_minimap",
    "highlight_file",
    "highlight_text",
    "list_parse_problems",
    "list_ranked_files",
    "get_block_metrics",
    "list_symbols",
    "get_connections",
    "get_edge_sites",
    "get_blast_radius",
    "get_paths_between",
    "list_cycles",
    "list_unused",
    "list_hubs",
    "read_file",
    "open_file",
    "save_file",
    "set_highlight",
];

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

/// A file of the open repository as the graph records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// The repository path joined to the root, not yet resolved: resolve
    /// it with `crate::files::resolve` before touching the disk.
    pub path: PathBuf,
    /// The repository root.
    pub root: PathBuf,
    /// The file name, for display.
    pub name: String,
    /// The index classed it as an asset (an image, a font).
    pub asset: bool,
}

/// Where the open repository keeps a file. Kept in Tauri's state as
/// `Arc<dyn NodePaths>` from the first open on; until then the file
/// commands answer `noRepository`.
pub trait NodePaths: Send + Sync {
    /// The file `node` names, or `None` if it is not a known file.
    fn file(&self, node: atlas_core::NodeId) -> Option<FileEntry>;
    /// The files whose parse had errors, by path (#136); empty until an
    /// index is ready.
    fn parse_problems(&self) -> Vec<(atlas_core::NodeId, String)> {
        Vec::new()
    }
    /// The overview of a file or symbol (#138); `notFound` until an index is
    /// ready.
    fn overview(
        &self,
        _node: atlas_core::NodeId,
    ) -> Result<atlas_api::overview::Overview, ApiError> {
        Err(ApiError::new(ErrorCode::NotFound, "the index is not ready"))
    }
    /// The overview of the whole repository, for nothing selected (#139).
    fn repo_overview(&self) -> Result<atlas_api::overview::Overview, ApiError> {
        Err(ApiError::new(ErrorCode::NotFound, "the index is not ready"))
    }
    /// The files below a module, district or region ranked for `lens`, and
    /// how many files it has (#139).
    fn ranked_files(
        &self,
        _container: Option<atlas_core::NodeId>,
        _lens: atlas_api::LensId,
        _block_map: bool,
    ) -> Result<(Vec<crate::repo::overview::containers::Ranked>, u32), ApiError> {
        Err(ApiError::new(ErrorCode::NotFound, "the index is not ready"))
    }
    /// Display values or raw filter facts for file ids in request order.
    fn block_metrics(
        &self,
        _ids: &[atlas_core::NodeId],
        _lens: atlas_api::LensId,
        _theme: atlas_api::Theme,
        _facts: bool,
    ) -> Result<Vec<NodeRow>, ApiError> {
        Err(ApiError::new(ErrorCode::NotFound, "the map is not ready"))
    }
    /// All symbols of a file in source order (#138).
    fn list_symbols(
        &self,
        _file: atlas_core::NodeId,
    ) -> Result<Vec<atlas_api::overview::SymbolRow>, ApiError> {
        Err(ApiError::new(ErrorCode::NotFound, "the index is not ready"))
    }
    /// A connection or tool query (#423); `notFound` until an index is
    /// ready.
    fn link_query(
        &self,
        _query: &crate::repo::queries::Query,
    ) -> Result<crate::repo::queries::Answer, ApiError> {
        Err(ApiError::new(ErrorCode::NotFound, "the index is not ready"))
    }
    /// The History tab's data for a file, symbol, module, unit or region
    /// (#503); `notFound` until an index is ready.
    fn history(
        &self,
        _node: atlas_core::NodeId,
    ) -> Result<atlas_api::history::HistoryInfo, ApiError> {
        Err(ApiError::new(ErrorCode::NotFound, "the index is not ready"))
    }
    /// The briefing and first tour (#367); `notFound` until an index is
    /// ready.
    fn briefing(&self) -> Result<atlas_api::briefing::Briefing, ApiError> {
        Err(ApiError::new(ErrorCode::NotFound, "the index is not ready"))
    }
    /// What the user has seen of the first open of the repository (#367).
    fn first_open(&self) -> Result<atlas_api::briefing::FirstOpen, ApiError> {
        Err(ApiError::new(ErrorCode::NotFound, "the index is not ready"))
    }
    /// Records what the user has seen of the first open (#367).
    fn set_first_open(&self, _seen: &atlas_api::briefing::FirstOpen) -> Result<(), ApiError> {
        Err(ApiError::new(ErrorCode::NotFound, "the index is not ready"))
    }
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

/// The paths of the open repository; `noRepository` before the first open.
pub fn node_paths<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<Arc<dyn NodePaths>, ApiError> {
    app.try_state::<Arc<dyn NodePaths>>()
        .map(|p| p.inner().clone())
        .ok_or_else(|| ApiError::new(ErrorCode::NoRepository, "no repository is open"))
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

/// Highlights the resolved file and returns the frame. The text is exactly
/// what `read_file` sends the editor (#142), so offsets agree; a file that
/// is not UTF-8 or is binary is answered as `skipped`.
pub fn highlight_path(r: &Resolved, cancel: &AtomicUsize) -> Result<Vec<u8>, ApiError> {
    // Over the limit: say so without reading a possibly huge file.
    if std::fs::metadata(&r.path).is_ok_and(|m| m.len() > highlight::MAX_BYTES as u64) {
        return spans_frame(&Highlighted {
            spans: Vec::new(),
            skipped: Some(format!("file is over {} bytes", highlight::MAX_BYTES)),
        });
    }
    let read = crate::files::read_resolved(r)?;
    let h = match read.text {
        Some(text) if !matches!(read.facts.encoding(), atlas_api::Encoding::Other) => {
            // The language from the name in the repository, as `highlight_text`
            // does, not from a link's target.
            highlight_text_of(Lang::from_path(&r.entry.path), &text, cancel)
        }
        _ => Highlighted {
            spans: Vec::new(),
            skipped: Some("file is not valid UTF-8 text".into()),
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
    let id = node.parse()?;
    let paths = node_paths(&app)?;
    let cancel = begin_request();
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        highlight_path(&resolve(paths.as_ref(), id)?, &cancel)
    })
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
    let entry = node_paths(&app)?
        .file(node.parse()?)
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "not a file of this repository"))?;
    // Only the language comes from the path: nothing is read from disk.
    let path = entry.path;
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

/// The most rows the parse-problem list sends: the list scrolls in the
/// page, and the count in the status area stays the true total.
pub const PARSE_PROBLEM_LIMIT: usize = 1_000_000;

/// The files that parsed with errors as a `nodeList` frame (#136): the row's
/// name is the repository path, `flags` bit 0 says syntax errors, and
/// `total` is the full count.
fn parse_problems_frame(problems: &[(atlas_core::NodeId, String)]) -> Result<Vec<u8>, ApiError> {
    let rows: Vec<NodeRow> = problems
        .iter()
        .take(PARSE_PROBLEM_LIMIT)
        .map(|(id, path)| NodeRow {
            id: id.0,
            kind: atlas_api::NodeKind::File,
            flags: 1,
            value: 0.0,
            name: path.clone(),
        })
        .collect();
    let meta = NodeListMeta {
        total: u32::try_from(problems.len()).unwrap_or(u32::MAX),
        value_unit: String::new(),
    };
    encode_node_list(&meta, &rows).map_err(internal)
}

/// Answers with a `nodeList` frame of the files whose parse had errors.
#[tauri::command]
pub async fn list_parse_problems<R: Runtime>(
    app: tauri::AppHandle<R>,
) -> Result<Response, ApiError> {
    let paths = node_paths(&app)?;
    let bytes =
        tauri::async_runtime::spawn_blocking(move || parse_problems_frame(&paths.parse_problems()))
            .await
            .map_err(internal)??;
    Ok(Response::new(bytes))
}

/// The symbols of a file as a `nodeList` frame (#138): `flags` holds the
/// depth in its low four bits and the kind of symbol in its high four
/// (`atlas_api::overview::pack_symbol_flags`), `value` the start line.
fn symbols_frame(rows: &[atlas_api::overview::SymbolRow]) -> Result<Vec<u8>, ApiError> {
    let out: Vec<NodeRow> = rows
        .iter()
        .map(|r| {
            Ok(NodeRow {
                id: r.id.parse()?.0,
                kind: atlas_api::NodeKind::Symbol,
                flags: atlas_api::overview::pack_symbol_flags(r.depth, &r.subkind),
                value: r.start_line as f32,
                name: r.name.clone(),
            })
        })
        .collect::<Result<_, ApiError>>()?;
    let meta = NodeListMeta {
        total: u32::try_from(rows.len()).unwrap_or(u32::MAX),
        value_unit: "line".into(),
    };
    encode_node_list(&meta, &out).map_err(internal)
}

/// The files of a container as a `nodeList` frame (#139): `name` is the
/// path, `value` the lens value, sorted by value descending then path;
/// `total` is the number of files the container has, which can exceed the
/// rows sent.
fn ranked_frame(
    rows: &[crate::repo::overview::containers::Ranked],
    total: u32,
    lens: atlas_api::LensId,
) -> Result<Vec<u8>, ApiError> {
    let out: Vec<NodeRow> = rows
        .iter()
        .map(|r| NodeRow {
            id: r.id.0,
            kind: atlas_api::NodeKind::File,
            flags: 0,
            value: r.value,
            name: r.path.clone(),
        })
        .collect();
    let meta = NodeListMeta {
        total,
        value_unit: crate::repo::scene_lens(lens).def().height_unit.into(),
    };
    encode_node_list(&meta, &out).map_err(internal)
}

/// Answers with a `nodeList` frame of the files below `container`, ranked
/// by `lens`.
#[tauri::command]
pub async fn list_ranked_files<R: Runtime>(
    app: tauri::AppHandle<R>,
    container: Option<NodeId>,
    lens: atlas_api::LensId,
    block_map: Option<bool>,
) -> Result<Response, ApiError> {
    let id = container.map(|c| c.parse()).transpose()?;
    let paths = node_paths(&app)?;
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let (rows, total) = paths.ranked_files(id, lens, block_map.unwrap_or_default())?;
        ranked_frame(&rows, total, lens)
    })
    .await
    .map_err(internal)??;
    Ok(Response::new(bytes))
}

/// A raw body of little-endian file ids, as for set_highlight. The
/// x-atlas-view header is a JSON pair [lens, theme]. Each nodeList row
/// carries the sRGB colour label (#RRGGBB) and normalised block height.
/// Flags match BuildingFlags: bit 4 is a hub and bit 5 is a landmark.
/// With x-atlas-facts: 1, return the raw lens height in its original units
/// (bit 0 set when known) and the class name, empty for no known class.
#[tauri::command]
pub async fn get_block_metrics<R: Runtime>(
    app: tauri::AppHandle<R>,
    request: Request<'_>,
) -> Result<Response, ApiError> {
    let (lens, theme) = request
        .headers()
        .get("x-atlas-view")
        .and_then(|header| {
            serde_json::from_slice::<(atlas_api::LensId, atlas_api::Theme)>(header.as_bytes()).ok()
        })
        .ok_or_else(|| ApiError::new(ErrorCode::Refused, "expected a lens and theme"))?;
    let facts = request
        .headers()
        .get("x-atlas-facts")
        .is_some_and(|v| v.as_bytes() == b"1");
    let body = request_bytes(request.body())?;
    let (chunks, rest) = body.as_chunks::<8>();
    if !rest.is_empty() || chunks.len() > atlas_api::overview::BLOCK_MAP_MAX {
        return Err(ApiError::new(
            ErrorCode::Refused,
            "invalid block map id list",
        ));
    }
    let ids: Vec<_> = chunks
        .iter()
        .map(|b| atlas_core::NodeId(u64::from_le_bytes(*b)))
        .collect();
    let paths = node_paths(&app)?;
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let rows = paths.block_metrics(&ids, lens, theme, facts)?;
        let meta = NodeListMeta {
            total: u32::try_from(rows.len()).unwrap_or(u32::MAX),
            value_unit: if facts {
                crate::repo::scene_lens(lens).def().height_unit.into()
            } else {
                "normalised height".into()
            },
        };
        encode_node_list(&meta, &rows).map_err(internal)
    })
    .await
    .map_err(internal)??;
    Ok(Response::new(bytes))
}

/// Answers with a `nodeList` frame of every symbol of the file `file`, in
/// source order.
#[tauri::command]
pub async fn list_symbols<R: Runtime>(
    app: tauri::AppHandle<R>,
    file: NodeId,
) -> Result<Response, ApiError> {
    let id = file.parse()?;
    let paths = node_paths(&app)?;
    let bytes =
        tauri::async_runtime::spawn_blocking(move || symbols_frame(&paths.list_symbols(id)?))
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
        super::briefing::get_briefing,
        super::highlight::get_highlight_marks,
        super::minimap::get_minimap,
        highlight_file,
        highlight_text,
        list_parse_problems,
        list_ranked_files,
        get_block_metrics,
        list_symbols,
        super::links::get_connections,
        super::links::get_edge_sites,
        super::links::get_blast_radius,
        super::links::get_paths_between,
        super::links::list_cycles,
        super::links::list_unused,
        super::links::list_hubs,
        super::files::read_file,
        super::files::open_file,
        super::files::save_file,
        super::highlight::set_highlight
    ]
}

#[cfg(not(debug_assertions))]
pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        super::briefing::get_briefing,
        super::highlight::get_highlight_marks,
        super::minimap::get_minimap,
        highlight_file,
        highlight_text,
        list_parse_problems,
        list_ranked_files,
        get_block_metrics,
        list_symbols,
        super::links::get_connections,
        super::links::get_edge_sites,
        super::links::get_blast_radius,
        super::links::get_paths_between,
        super::links::list_cycles,
        super::links::list_unused,
        super::links::list_hubs,
        super::files::read_file,
        super::files::open_file,
        super::files::save_file,
        super::highlight::set_highlight
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_api::frame::{decode_node_list, decode_spans};

    #[test]
    fn parse_problems_frame_lists_each_file_with_the_true_total() {
        let problems = vec![
            (atlas_core::NodeId(1 << 60), "a/b.rs".to_owned()),
            (atlas_core::NodeId(7), "c.py".to_owned()),
        ];
        let (meta, rows) = decode_node_list(&parse_problems_frame(&problems).unwrap()).unwrap();
        assert_eq!(meta.total, 2);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].id, rows[0].name.as_str()), (1 << 60, "a/b.rs"));
        assert_eq!(rows[1].flags, 1);
        let (meta, rows) = decode_node_list(&parse_problems_frame(&[]).unwrap()).unwrap();
        assert_eq!((meta.total, rows.len()), (0, 0));
    }

    #[test]
    fn ranked_frame_carries_path_value_and_the_true_total() {
        use crate::repo::overview::containers::Ranked;
        let rows = vec![
            Ranked {
                id: atlas_core::NodeId(1 << 60),
                path: "a/b.rs".into(),
                value: 120.0,
            },
            Ranked {
                id: atlas_core::NodeId(7),
                path: "c.py".into(),
                value: 0.0,
            },
        ];
        let f = ranked_frame(&rows, 5000, atlas_api::LensId::Size).unwrap();
        let (meta, out) = decode_node_list(&f).unwrap();
        assert_eq!((meta.total, meta.value_unit.as_str()), (5000, "lines"));
        assert_eq!(
            (out[0].id, out[0].name.as_str(), out[0].value),
            (1 << 60, "a/b.rs", 120.0)
        );
        assert_eq!(out[1].kind, atlas_api::NodeKind::File);
        let f = ranked_frame(&[], 0, atlas_api::LensId::Structure).unwrap();
        assert_eq!(
            decode_node_list(&f).unwrap().0.value_unit,
            "files that depend on it"
        );
    }

    #[test]
    fn symbols_frame_packs_depth_kind_and_line() {
        use atlas_api::overview::SymbolRow;
        let rows = vec![
            SymbolRow {
                id: NodeId::from(atlas_core::NodeId(1 << 60)),
                name: "Counter".into(),
                subkind: "struct".into(),
                start_line: 1,
                end_line: 3,
                depth: 0,
            },
            SymbolRow {
                id: NodeId::from(atlas_core::NodeId(7)),
                name: "bump".into(),
                subkind: "method".into(),
                start_line: 6,
                end_line: 12,
                depth: 1,
            },
        ];
        let (meta, out) = decode_node_list(&symbols_frame(&rows).unwrap()).unwrap();
        assert_eq!(meta.total, 2);
        assert_eq!(
            (out[0].id, out[0].flags, out[0].value),
            (1 << 60, 3 << 4, 1.0)
        );
        assert_eq!(
            (out[1].name.as_str(), out[1].flags, out[1].value),
            ("bump", 1 | (1 << 4), 6.0)
        );
    }

    fn hl(p: &std::path::Path, cancel: &AtomicUsize) -> Result<Vec<u8>, ApiError> {
        let r = crate::files::resolve::resolve_entry(FileEntry {
            path: p.to_path_buf(),
            root: p.parent().unwrap().to_path_buf(),
            name: String::new(),
            asset: false,
        })?;
        highlight_path(&r, cancel)
    }

    #[test]
    fn highlights_a_file_into_a_spans_frame() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.rs");
        std::fs::write(&p, "fn main() { let s = \"😀\"; }\n").unwrap();
        let bytes = hl(&p, &AtomicUsize::new(0)).unwrap();
        let (meta, rows) = decode_spans(&bytes).unwrap();
        assert_eq!(meta.count as usize, rows.len());
        assert!(meta.skipped.is_none() && !rows.is_empty());
        assert_eq!(meta.class_names.len(), CLASS_NAMES.len());
        assert_eq!(meta.class_names[rows[0].class as usize], "keyword");
        assert_eq!((rows[0].start, rows[0].end), (0, 2));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_root_is_never_highlighted() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.rs"), "fn secret() {}\n").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("a.rs");
        std::os::unix::fs::symlink(outside.path().join("secret.rs"), &link).unwrap();
        let r = crate::files::resolve::resolve_entry(FileEntry {
            path: link,
            root: dir.path().to_path_buf(),
            name: String::new(),
            asset: false,
        });
        assert_eq!(r.unwrap_err().code, ErrorCode::Refused);
    }

    #[test]
    fn crlf_files_are_highlighted_in_editor_offsets() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.rs");
        std::fs::write(&p, "\u{FEFF}fn a() {}\r\nfn b() {}\r\n").unwrap();
        let (_, rows) = decode_spans(&hl(&p, &AtomicUsize::new(0)).unwrap()).unwrap();
        // The editor holds "fn a() {}\nfn b() {}\n": the second `fn` is at 10.
        assert_eq!((rows[0].start, rows[0].end), (0, 2));
        assert!(
            rows.iter().any(|r| (r.start, r.end) == (10, 12)),
            "{rows:?}"
        );
    }

    #[test]
    fn unknown_language_binary_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let none = AtomicUsize::new(0);
        let txt = dir.path().join("a.txt");
        std::fs::write(&txt, "fn x").unwrap();
        let (m, r) = decode_spans(&hl(&txt, &none).unwrap()).unwrap();
        assert!(r.is_empty() && m.skipped.is_none());
        let bin = dir.path().join("b.rs");
        std::fs::write(&bin, [0xff, 0xfe, 0, 1]).unwrap();
        let (m, r) = decode_spans(&hl(&bin, &none).unwrap()).unwrap();
        assert!(r.is_empty() && m.skipped.is_some());
        let err = hl(&dir.path().join("gone.rs"), &none).unwrap_err();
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
