//! The first-open commands (#367; SDD 11.1, 11.2; decision 0040).
//!
//! - `get_briefing`: the briefing and the tour stops (at most six), as a `bytes` frame
//!   whose media type is [`BRIEFING_MEDIA_TYPE`] and whose payload is the
//!   JSON of [`atlas_api::briefing::Briefing`] (it can pass 8 KB). Computed
//!   from the index store on the blocking pool at each call.
//! - `get_first_open` and `set_first_open`: what the user has seen of this
//!   repository's first open, kept in its cache folder.
//!
//! Every command fails with `noRepository` before the first open and
//! `notFound` while the index is not ready.

use atlas_api::ApiError;
use atlas_api::ErrorCode;
use atlas_api::briefing::{BRIEFING_MEDIA_TYPE, FirstOpen};
use atlas_api::frame::{BytesMeta, Frame};
use tauri::ipc::Response;
use tauri::{AppHandle, Runtime};

use super::{blocking, node_paths};

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::Internal, e.to_string())
}

/// The `bytes` frame of a briefing.
pub fn briefing_frame(b: &atlas_api::briefing::Briefing) -> Result<Vec<u8>, ApiError> {
    let json = serde_json::to_vec(b).map_err(internal)?;
    Frame::new(
        BytesMeta {
            media_type: BRIEFING_MEDIA_TYPE.to_owned(),
        },
        json,
    )
    .encode()
    .map_err(internal)
}

/// The briefing and first tour of the open repository.
#[tauri::command]
pub async fn get_briefing<R: Runtime>(app: AppHandle<R>) -> Result<Response, ApiError> {
    let paths = node_paths(&app)?;
    let bytes = blocking(move || briefing_frame(&paths.briefing()?)).await?;
    Ok(Response::new(bytes))
}

/// What the user has seen of the open repository's first open: whether the
/// first view was applied and how far the tour got.
#[tauri::command]
pub async fn get_first_open<R: Runtime>(app: AppHandle<R>) -> Result<FirstOpen, ApiError> {
    let paths = node_paths(&app)?;
    blocking(move || paths.first_open()).await
}

/// Records what the user has seen of the open repository's first open.
#[tauri::command]
pub async fn set_first_open<R: Runtime>(
    app: AppHandle<R>,
    seen: FirstOpen,
) -> Result<(), ApiError> {
    let paths = node_paths(&app)?;
    blocking(move || paths.set_first_open(&seen)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_api::briefing::Briefing;

    #[test]
    fn the_frame_carries_the_briefing_as_json() {
        let b = Briefing {
            short: Vec::new(),
            rows: Vec::new(),
            purposes: Vec::new(),
            big_picture: Vec::new(),
            tour: Vec::new(),
            missing: vec!["No git history is stored.".into()],
        };
        let f = Frame::<BytesMeta>::decode(&briefing_frame(&b).unwrap()).unwrap();
        assert_eq!(f.meta.media_type, BRIEFING_MEDIA_TYPE);
        assert_eq!(serde_json::from_slice::<Briefing>(&f.payload).unwrap(), b);
    }
}
