use atlas_api::{ApiError, Backend, EditorOptions, ErrorCode};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_dialog::DialogExt;

use super::{backend, blocking, export, on_backend};
use crate::editor::Settings;

pub(super) fn settings<R: Runtime>(app: &AppHandle<R>) -> Settings {
    app.try_state::<Settings>()
        .map(|s| s.inner().clone())
        .unwrap_or_default()
}

/// Editor choices in suggestion order and the current target.
#[tauri::command]
pub async fn editor_options<R: Runtime>(app: AppHandle<R>) -> Result<EditorOptions, ApiError> {
    on_backend(&app, |b| b.editor_options()).await
}

/// Saves a personal default. A new executable comes only from the native picker.
#[tauri::command]
pub async fn set_editor<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    args: Vec<String>,
    browse: bool,
) -> Result<bool, ApiError> {
    let backend = backend(&app)?;
    blocking(move || {
        let picked = if browse {
            if id != "custom" {
                return Err(ApiError::new(ErrorCode::Refused, "Choose a custom editor."));
            }
            atlas_bridge::check_arguments(&args)
                .map_err(|e| ApiError::new(ErrorCode::Refused, e.to_string()))?;
            export::ensure_dialog(&app)?;
            let file = app
                .dialog()
                .file()
                .set_title("Choose a trusted editor executable")
                .blocking_pick_file();
            let Some(file) = file else {
                return Ok(false);
            };
            Some(file.into_path().map_err(|_| {
                ApiError::new(ErrorCode::Refused, "Choose a local editor executable.")
            })?)
        } else {
            None
        };
        backend.set_editor(id, args, picked)?;
        Ok(true)
    })
    .await
}
