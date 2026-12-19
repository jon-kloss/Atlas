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

// With focus on the native map the inspector may be collapsed. Report the
// failed shortcut in a native dialog, on the editor worker thread.
pub(crate) fn editor_failure<R: Runtime>(app: &AppHandle<R>, error: ApiError) {
    if export::ensure_dialog(app).is_ok() {
        app.dialog()
            .message(format!(
                "{} Choose another default in the inspector.",
                error.message
            ))
            .title("Open in editor")
            .show(|_| {});
    } else {
        eprintln!("atlas-app: could not open in the editor: {}", error.message);
    }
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
            let path = file.into_path().map_err(|_| {
                ApiError::new(ErrorCode::Refused, "Choose a local editor executable.")
            })?;
            let program = backend.editors.resolve_program(&path)?;
            atlas_bridge::custom_editor(&program, &args)
                .map_err(|e| ApiError::new(ErrorCode::Refused, e.to_string()))?;
            let trust = app.dialog()
                .message(format!(
                    "Atlas will send project files to {}. Only continue if you trust this program to open files as text. Never choose a script interpreter.",
                    program.display()
                ))
                .title("Trust this editor?")
                .buttons(tauri_plugin_dialog::MessageDialogButtons::OkCancel)
                .blocking_show();
            if !trust {
                return Ok(false);
            }
            Some(program)
        } else {
            None
        };
        backend.set_editor(id, args, picked)?;
        Ok(true)
    })
    .await
}
