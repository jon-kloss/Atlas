//! The connection and tool commands (#423). Each answers with a `links`
//! frame (`atlas_api::links`), built on the blocking pool by
//! [`crate::repo::queries`]: the main thread never touches the graph's
//! edges or the store for them.
//!
//! Every command fails with `noRepository` before the first open and
//! `notFound` while the index is not ready or for a node the repository does
//! not have.

use atlas_api::links::{DEFAULT_BLAST_DEPTH, EdgeKind, encode_links};
use atlas_api::{ApiError, ErrorCode, NodeId};
use tauri::ipc::Response;
use tauri::{AppHandle, Runtime};

use super::node_paths;
use crate::repo::queries::Query;

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::Internal, e.to_string())
}

/// Runs `query` on the blocking pool and encodes the answer.
async fn answer<R: Runtime>(app: &AppHandle<R>, query: Query) -> Result<Response, ApiError> {
    let paths = node_paths(app)?;
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let (meta, rows) = paths.link_query(&query)?;
        encode_links(&meta, &rows).map_err(internal)
    })
    .await
    .map_err(internal)??;
    Ok(Response::new(bytes))
}

/// Everything in and out of `node`, every kind and confidence, grouped in
/// the summary by direction, kind and confidence. A file's connections at
/// file grain; a module's or district's are those leaving it; a symbol's at
/// symbol grain from the store.
#[tauri::command]
pub async fn get_connections<R: Runtime>(
    app: AppHandle<R>,
    node: NodeId,
) -> Result<Response, ApiError> {
    let node = node.parse()?;
    answer(&app, Query::Connections { node }).await
}

/// The code sites of the edge `src` to `dst` of `kind`, by path then line.
/// For an edge between files, the sites of every symbol edge it stands for.
#[tauri::command]
pub async fn get_edge_sites<R: Runtime>(
    app: AppHandle<R>,
    src: NodeId,
    dst: NodeId,
    kind: EdgeKind,
) -> Result<Response, ApiError> {
    let (src, dst) = (src.parse()?, dst.parse()?);
    answer(
        &app,
        Query::Sites {
            src,
            dst,
            kind: kind.into(),
        },
    )
    .await
}

/// What depends on `node`, to `depth` layers (default 2, at most 16), by
/// layer. A symbol's first layer comes from its own edges (`grain`
/// `symbol`). Possible edges only with `includePossible`.
#[tauri::command]
pub async fn get_blast_radius<R: Runtime>(
    app: AppHandle<R>,
    node: NodeId,
    depth: Option<u32>,
    include_possible: bool,
) -> Result<Response, ApiError> {
    let node = node.parse()?;
    let depth = depth.unwrap_or(DEFAULT_BLAST_DEPTH);
    answer(
        &app,
        Query::BlastRadius {
            node,
            depth,
            include_possible,
        },
    )
    .await
}

/// The shortest dependency paths from `from` to `to` (at most `maxPaths`,
/// default 20), or from `to` to `from` when there is none that way; the
/// summary's `direction` says which. Symbols stand for their files. Each
/// step row carries the confidence of the edge from the step before, and a
/// path's first row the confidence of its weakest link. Possible edges only
/// with `includePossible`.
#[tauri::command]
pub async fn get_paths_between<R: Runtime>(
    app: AppHandle<R>,
    from: NodeId,
    to: NodeId,
    max_paths: Option<u32>,
    include_possible: Option<bool>,
) -> Result<Response, ApiError> {
    let (from, to) = (from.parse()?, to.parse()?);
    answer(
        &app,
        Query::Paths {
            from,
            to,
            max: max_paths.unwrap_or(0),
            include_possible: include_possible.unwrap_or(false),
        },
    )
    .await
}

/// Every dependency cycle between files (or between modules), largest
/// first.
#[tauri::command]
pub async fn list_cycles<R: Runtime>(
    app: AppHandle<R>,
    modules: bool,
    include_possible: bool,
) -> Result<Response, ApiError> {
    answer(
        &app,
        Query::Cycles {
            modules,
            include_possible,
        },
    )
    .await
}

/// Unused files, then unused symbols (provisional); possibly unused ones
/// too with `includePossible`. The summary counts both.
#[tauri::command]
pub async fn list_unused<R: Runtime>(
    app: AppHandle<R>,
    include_possible: bool,
) -> Result<Response, ApiError> {
    answer(&app, Query::Unused { include_possible }).await
}

/// The hub files, most depended on first.
#[tauri::command]
pub async fn list_hubs<R: Runtime>(
    app: AppHandle<R>,
    include_possible: bool,
) -> Result<Response, ApiError> {
    answer(&app, Query::Hubs { include_possible }).await
}
