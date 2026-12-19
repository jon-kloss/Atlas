//! The export command (#475, SDD 15.3): a list the page shows, written as
//! CSV or JSON to the path the user chose. The formats are in
//! [`atlas_api::export`]; the path is never chosen here, so nothing is
//! written inside the repository unless the user picked it.

use std::path::Path;

use atlas_api::export::{ExportFormat, ExportOutcome, ExportTable, RaggedRow, render};
use atlas_api::{ApiError, ErrorCode};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_dialog::DialogExt;

fn ragged(e: RaggedRow) -> ApiError {
    ApiError::new(
        ErrorCode::Refused,
        format!("row {} does not match the columns", e.0 + 1),
    )
}

/// Writes `table` to `path` (absolute) in `format`. The file appears whole
/// or not at all: it is written beside the target and renamed over it.
pub fn write_export(
    table: &ExportTable,
    format: ExportFormat,
    path: &Path,
) -> Result<ExportOutcome, ApiError> {
    if !path.is_absolute() {
        return Err(ApiError::new(
            ErrorCode::Refused,
            "an export goes to a full path",
        ));
    }
    if path.is_dir() {
        return Err(ApiError::new(ErrorCode::Refused, "that path is a folder"));
    }
    let text = render(table, format).map_err(|e| {
        ApiError::new(
            ErrorCode::Refused,
            format!("row {} does not match the columns", e.0 + 1),
        )
    })?;
    if path.file_name().is_none() {
        return Err(ApiError::new(
            ErrorCode::Refused,
            "that path has no file name",
        ));
    }
    let fail = |e: std::io::Error| {
        ApiError::new(
            ErrorCode::Internal,
            format!("could not write the export: {e}"),
        )
    };
    // A short name of bounded length, so a long target name cannot make it too
    // long; unique per call and created new, so overlapping exports and files
    // already there are left alone.
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let (tmp, mut file) = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = path.with_file_name(format!(".atlas-export-{}-{n}.tmp", std::process::id()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(fail(e)),
        }
    };
    if let Err(e) = std::io::Write::write_all(&mut file, text.as_bytes()) {
        drop(file);
        let _ = std::fs::remove_file(&tmp);
        return Err(fail(e));
    }
    drop(file);
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(fail(e));
    }
    Ok(ExportOutcome {
        path: path.display().to_string(),
        bytes: u32::try_from(text.len()).unwrap_or(u32::MAX),
        rows: u32::try_from(table.rows.len()).unwrap_or(u32::MAX),
    })
}

/// A file name to offer in the save dialog: the list's name, kept to
/// letters, digits, `-` and `_`, and the format's extension.
fn suggested_name(table: &ExportTable, format: ExportFormat) -> String {
    let stem: String = table
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let stem = if stem.is_empty() {
        "list".to_string()
    } else {
        stem
    };
    format!("{stem}.{}", format.extension())
}

/// The dialog plugin is registered when the first export needs it, so the
/// shell's builder is not touched. Its own commands stay closed to the page:
/// no capability grants them (the page never opens a dialog itself).
pub(super) fn ensure_dialog<R: Runtime>(app: &AppHandle<R>) -> Result<(), ApiError> {
    static REGISTERING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = REGISTERING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if app.try_state::<tauri_plugin_dialog::Dialog<R>>().is_none() {
        app.plugin(tauri_plugin_dialog::init())
            .map_err(|e| ApiError::new(ErrorCode::Internal, format!("no save dialog: {e}")))?;
    }
    Ok(())
}

/// Asks where to save `table` in a save dialog, then writes it there
/// ([`write_export`]). `null` when the user cancels. `refused` for a table
/// whose rows do not match its columns or a place that is not a file.
#[tauri::command]
pub async fn export_list<R: Runtime>(
    app: AppHandle<R>,
    table: ExportTable,
    format: ExportFormat,
) -> Result<Option<ExportOutcome>, ApiError> {
    // Refuse a bad table before bothering the user with a dialog.
    atlas_api::export::check(&table).map_err(ragged)?;
    super::blocking(move || {
        ensure_dialog(&app)?;
        let picked = app
            .dialog()
            .file()
            .set_title("Export list")
            .set_file_name(suggested_name(&table, format))
            .add_filter(format.extension().to_uppercase(), &[format.extension()])
            .blocking_save_file();
        let Some(picked) = picked else {
            return Ok(None);
        };
        let path = picked.into_path().map_err(|_| {
            ApiError::new(
                ErrorCode::Refused,
                "that place is not a file on this computer",
            )
        })?;
        write_export(&table, format, &path).map(Some)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_api::export::ExportCell;

    fn table() -> ExportTable {
        ExportTable {
            name: "blast-radius".into(),
            columns: vec!["depth".into(), "path".into()],
            rows: vec![
                vec![
                    ExportCell::Count(1),
                    ExportCell::Text("src/日本語, \"x\".rs".into()),
                ],
                vec![ExportCell::Count(2), ExportCell::Text("a/b.rs".into())],
            ],
        }
    }

    fn dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("atlas-export-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn writes_both_formats_and_leaves_no_temp_file() {
        let d = dir("both");
        let csv = d.join("out ü.csv");
        let o = write_export(&table(), ExportFormat::Csv, &csv).unwrap();
        assert_eq!(
            (o.rows, o.bytes as usize),
            (2, std::fs::read(&csv).unwrap().len())
        );
        let text = std::fs::read_to_string(&csv).unwrap();
        assert!(text.starts_with("\u{feff}depth,path\r\n1,\"src/日本語, \"\"x\"\".rs\"\r\n"));
        let json = d.join("out.json");
        write_export(&table(), ExportFormat::Json, &json).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&json).unwrap()).unwrap();
        assert_eq!(v["rows"][1]["path"], "a/b.rs");
        let mut names: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2);
        assert!(
            names
                .iter()
                .all(|n| !n.to_string_lossy().starts_with(".atlas-export-"))
        );
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_long_file_name_still_saves() {
        let d = dir("long");
        let p = d.join(format!("{}.csv", "n".repeat(250)));
        write_export(&table(), ExportFormat::Csv, &p).unwrap();
        assert!(p.is_file());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn overwrites_an_existing_file() {
        let d = dir("over");
        let p = d.join("x.csv");
        std::fs::write(&p, "old old old old old old old old old").unwrap();
        write_export(&table(), ExportFormat::Csv, &p).unwrap();
        assert!(
            std::fs::read_to_string(&p)
                .unwrap()
                .starts_with("\u{feff}depth")
        );
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn refuses_relative_folder_and_ragged() {
        let d = dir("bad");
        let e = write_export(&table(), ExportFormat::Csv, Path::new("x.csv")).unwrap_err();
        assert_eq!(e.code, ErrorCode::Refused);
        let e = write_export(&table(), ExportFormat::Csv, &d).unwrap_err();
        assert_eq!(e.code, ErrorCode::Refused);
        let mut bad = table();
        bad.rows[0].pop();
        let e = write_export(&bad, ExportFormat::Csv, &d.join("y.csv")).unwrap_err();
        assert_eq!(e.code, ErrorCode::Refused);
        assert!(!d.join("y.csv").exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn suggested_names_are_plain() {
        let mut t = table();
        assert_eq!(suggested_name(&t, ExportFormat::Csv), "blast-radius.csv");
        t.name = "a/b: ü".into();
        assert_eq!(suggested_name(&t, ExportFormat::Json), "a-b---.json");
        t.name.clear();
        assert_eq!(suggested_name(&t, ExportFormat::Json), "list.json");
    }

    #[test]
    fn a_missing_folder_is_an_error_not_a_panic() {
        let p = std::env::temp_dir()
            .join("atlas-export-nope-dir")
            .join("x.csv");
        assert_eq!(
            write_export(&table(), ExportFormat::Csv, &p)
                .unwrap_err()
                .code,
            ErrorCode::Internal
        );
    }
}
