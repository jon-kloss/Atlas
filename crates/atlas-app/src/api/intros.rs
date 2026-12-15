//! Which feature introductions the user has seen (#368, decision 0039).
//!
//! - `get_intros_seen`: the ids of the introductions already shown.
//! - `mark_intros_seen`: adds ids to that list.
//!
//! The list is per user, not per repository: `intros.json` in the root of
//! the cache folder (SDD 18.4). Nothing is written to a repository. A
//! missing or damaged file is an empty list (every introduction shows
//! once more), never an error. Two app instances can lose each other's
//! ids (the lock is in-process); the cost is one introduction shown again. The ids are the interface's own names for
//! its introductions (`lens.cycles`), never repository text.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use atlas_api::{ApiError, ErrorCode};
use tauri::{AppHandle, Runtime};

use super::blocking;

/// The file name inside the cache root.
pub const FILE_NAME: &str = "intros.json";
/// The most ids kept; more than any build has introductions.
pub const MAX_IDS: usize = 256;
/// The longest id.
pub const MAX_ID_LEN: usize = 64;

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::Internal, e.to_string())
}

fn valid(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_')
        })
}

/// The file's shape; every field optional so an older or newer file reads.
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct OnDisk {
    seen: Vec<String>,
}

/// The ids in the file at `path`; empty when it is missing or unreadable.
#[must_use]
pub fn read_seen(path: &Path) -> Vec<String> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<OnDisk>(&b).ok())
        .map(|d| d.seen)
        .unwrap_or_default()
        .into_iter()
        .filter(|id| valid(id))
        .take(MAX_IDS)
        .collect()
}

/// Adds `ids` to the file at `path`. Invalid ids are refused as a whole, so
/// nothing from a bad request is kept. Written to a temporary file and
/// renamed, one write at a time, so a crash never leaves half a file and
/// two quick calls do not lose each other's ids.
pub fn add_seen(path: &Path, ids: &[String]) -> Result<Vec<String>, ApiError> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(bad) = ids.iter().find(|i| !valid(i)) {
        return Err(ApiError::new(
            ErrorCode::Refused,
            format!("not an introduction id: {bad:?}"),
        ));
    }
    let _turn = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut seen = read_seen(path);
    for id in ids {
        if !seen.contains(id) {
            seen.push(id.clone());
        }
    }
    // Keep the newest: drop from the front.
    if seen.len() > MAX_IDS {
        seen.drain(..seen.len() - MAX_IDS);
    }
    let dir = path
        .parent()
        .ok_or_else(|| internal("the introductions file has no folder"))?;
    std::fs::create_dir_all(dir).map_err(internal)?;
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}.{n}.tmp", std::process::id()));
    let body = serde_json::to_vec(&OnDisk { seen: seen.clone() }).map_err(internal)?;
    let written = std::fs::write(&tmp, body).and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(internal(e));
    }
    Ok(seen)
}

fn file() -> Result<PathBuf, ApiError> {
    atlas_graph::location::cache_root_from_env()
        .map(|root| root.join(FILE_NAME))
        .map_err(internal)
}

/// The ids of the introductions the user has already seen.
#[tauri::command]
pub async fn get_intros_seen<R: Runtime>(_app: AppHandle<R>) -> Result<Vec<String>, ApiError> {
    blocking(|| Ok(read_seen(&file()?))).await
}

/// Records introductions as seen.
#[tauri::command]
pub async fn mark_intros_seen<R: Runtime>(
    _app: AppHandle<R>,
    ids: Vec<String>,
) -> Result<(), ApiError> {
    blocking(move || add_seen(&file()?, &ids).map(|_| ())).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_without_repeats_and_default_when_missing_or_bad() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache").join(FILE_NAME);
        assert!(read_seen(&path).is_empty());
        add_seen(&path, &["lens.cycles".into(), "minimap".into()]).unwrap();
        let got = add_seen(&path, &["minimap".into(), "search".into()]).unwrap();
        assert_eq!(got, ["lens.cycles", "minimap", "search"]);
        assert_eq!(read_seen(&path), got);
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(left.len(), 1, "no temporary file is left");
        std::fs::write(&path, b"{not json").unwrap();
        assert!(read_seen(&path).is_empty());
        std::fs::write(&path, br#"{"other":1}"#).unwrap();
        assert!(read_seen(&path).is_empty());
    }

    #[test]
    fn a_bad_id_keeps_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        for bad in ["", "Upper", "a b", "../x", &"a".repeat(MAX_ID_LEN + 1)] {
            let e = add_seen(&path, &["ok".into(), bad.into()]).unwrap_err();
            assert_eq!(e.code, ErrorCode::Refused, "{bad:?}");
        }
        assert!(!path.exists());
    }

    #[test]
    fn quick_calls_from_many_threads_keep_every_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::thread::scope(|s| {
            for i in 0..16 {
                let path = &path;
                s.spawn(move || add_seen(path, &[format!("id{i}")]).unwrap());
            }
        });
        assert_eq!(read_seen(&path).len(), 16);
    }

    #[test]
    fn the_list_is_capped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let ids: Vec<String> = (0..MAX_IDS + 10).map(|i| format!("id{i}")).collect();
        let got = add_seen(&path, &ids).unwrap();
        assert_eq!(got.len(), MAX_IDS);
        assert_eq!(
            got.last().unwrap(),
            &format!("id{}", MAX_IDS + 9),
            "the newest is kept"
        );
    }
}
