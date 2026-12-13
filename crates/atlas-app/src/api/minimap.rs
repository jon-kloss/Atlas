//! `get_minimap` (#134): the city's outline as a `rects` frame. Binary, so
//! it is listed in `BINARY_COMMANDS`, not in `collect_commands!`. The rows
//! are built on the blocking pool from the layout the session published.

use atlas_api::frame::encode_rects;
use atlas_api::{ApiError, ErrorCode};
use tauri::ipc::Response;
use tauri::{AppHandle, Manager, Runtime};

use crate::session::SessionHandle;
use crate::session::minimap;

/// The rows for the open repository's city; `noRepository` until its
/// layout has been published. Called again after each `layoutChanged`.
pub fn minimap_frame(slot: &minimap::MinimapSlot) -> Result<Vec<u8>, ApiError> {
    let source = slot
        .get()
        .ok_or_else(|| ApiError::new(ErrorCode::NoRepository, "no city is laid out yet"))?;
    let (meta, rows) = minimap::build(&source.city, source.generation);
    encode_rects(&meta, &rows).map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
}

/// The city's rectangles for the minimap: one per district, or per region
/// when the project has regions.
#[tauri::command]
pub async fn get_minimap<R: Runtime>(app: AppHandle<R>) -> Result<Response, ApiError> {
    let slot = app
        .try_state::<SessionHandle>()
        .map(|s| s.minimap.clone())
        .ok_or_else(|| ApiError::new(ErrorCode::Internal, "no session"))?;
    let bytes = tauri::async_runtime::spawn_blocking(move || minimap_frame(&slot))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))??;
    Ok(Response::new(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_api::frame::decode_rects;
    use atlas_layout::City;
    use atlas_layout::grid::Rect;
    use atlas_layout::model::{Container, NONE};
    use std::sync::Arc;

    #[test]
    fn answers_no_repository_then_a_frame_that_decodes() {
        let slot = minimap::MinimapSlot::default();
        assert_eq!(
            minimap_frame(&slot).unwrap_err().code,
            ErrorCode::NoRepository
        );
        let city = City {
            extent: (50, 40),
            districts: vec![Container {
                rect: Rect {
                    col: 1,
                    row: 2,
                    w: 10,
                    h: 20,
                },
                parent: NONE,
                first_child: 0,
                child_count: 0,
            }],
            ..City::default()
        };
        slot.set(Some(minimap::MinimapSource {
            city: Arc::new(city),
            generation: 9,
        }));
        let (meta, rows) = decode_rects(&minimap_frame(&slot).unwrap()).unwrap();
        assert_eq!((meta.count, meta.generation), (1, 9));
        assert_eq!(
            (rows[0].x, rows[0].y, rows[0].w, rows[0].h),
            (1.0, 18.0, 10.0, 20.0)
        );
    }
}
