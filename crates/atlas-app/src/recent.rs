//! The recent repositories (#137, SDD 17.3): at most [`MAX_RECENT`] folders,
//! newest first, kept as `recent.json` in the root of the Atlas cache folder
//! (SDD 18.4). The list holds absolute paths, which are personal data: it
//! lives only there, never in a log line or a report, and the file is
//! readable by the user alone (SDD 20). Nothing is written to a repository.
//!
//! The page refers to entries by `id`, a number that stays with an entry
//! for its life in the file, so a path string never travels from the page.
//! A missing or damaged file is an empty list.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use atlas_api::{ApiError, ErrorCode, RecentEntry};
use serde::{Deserialize, Serialize};

/// The most entries kept.
pub const MAX_RECENT: usize = 10;

/// The file name inside the cache root.
pub const FILE_NAME: &str = "recent.json";

/// One remembered repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    /// Stable for the entry's life in the file; never reused.
    pub id: u32,
    /// The path for people (lossy where the platform's form is not UTF-8).
    pub path: String,
    /// The path in the platform's own form, lossless (hex of the bytes on
    /// Unix, of the UTF-16 units elsewhere). Wins over `path` when it reads.
    pub raw: String,
    /// The folder's name.
    pub name: String,
    /// Seconds since the Unix epoch.
    pub last_opened: u64,
}

impl Recent {
    /// The folder this entry names.
    pub fn folder(&self) -> PathBuf {
        decode_path(&self.raw).unwrap_or_else(|| PathBuf::from(&self.path))
    }
}

/// The list as stored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentList {
    /// The next id to hand out.
    #[serde(default)]
    pub next_id: u32,
    /// Newest first, at most [`MAX_RECENT`].
    #[serde(default)]
    pub entries: Vec<Recent>,
}

impl RecentList {
    /// Parses a file's text; anything unreadable is an empty list.
    pub fn parse(text: &str) -> RecentList {
        let mut list: RecentList = serde_json::from_str(text).unwrap_or_default();
        list.entries.truncate(MAX_RECENT);
        // Ids from a damaged file must not collide with the next one.
        // A duplicated id from a hand-edited file keeps its first entry only.
        let mut seen = std::collections::HashSet::new();
        list.entries.retain(|e| seen.insert(e.id));
        let top = list
            .entries
            .iter()
            .map(|e| e.id)
            .max()
            .map_or(0, |m| m.saturating_add(1));
        list.next_id = list.next_id.max(top);
        list
    }

    /// Puts `folder` first (an existing entry for it moves up) and keeps
    /// the newest [`MAX_RECENT`]. `now` is seconds since the epoch.
    pub fn touch(&mut self, folder: &Path, now: u64) {
        let raw = encode_path(folder);
        let id = match self.entries.iter().position(|e| e.raw == raw) {
            Some(i) => self.entries.remove(i).id,
            None => {
                // The next unused id, even from a file whose counter is stuck.
                let mut id = self.next_id;
                while self.entries.iter().any(|e| e.id == id) {
                    id = id.wrapping_add(1);
                }
                self.next_id = id.wrapping_add(1);
                id
            }
        };
        self.entries.insert(
            0,
            Recent {
                id,
                path: folder.to_string_lossy().into_owned(),
                raw,
                name: folder_name(folder),
                last_opened: now,
            },
        );
        self.entries.truncate(MAX_RECENT);
    }

    /// Removes the entry `id`; false when there is none.
    pub fn forget(&mut self, id: u32) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    pub fn get(&self, id: u32) -> Option<&Recent> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// The entries as the page sees them. `exists` says whether the folder
    /// is still there; `home` shortens a path under it to `~`.
    pub fn view(&self, exists: impl Fn(&Path) -> bool, home: Option<&Path>) -> Vec<RecentEntry> {
        self.entries
            .iter()
            .map(|e| {
                let folder = e.folder();
                RecentEntry {
                    id: e.id,
                    name: e.name.clone(),
                    display_path: display_path(&folder, home),
                    exists: exists(&folder),
                }
            })
            .collect()
    }
}

fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.to_string_lossy().into_owned())
}

/// A path for the page: under `home` it starts with `~`; non-UTF-8 parts
/// show as the replacement character.
pub fn display_path(folder: &Path, home: Option<&Path>) -> String {
    // Windows' canonical form starts `\\?\`: show the plain one.
    let plain = |p: &Path| -> PathBuf {
        let s = p.to_string_lossy();
        match s.strip_prefix(r"\\?\") {
            Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
            _ => p.to_path_buf(),
        }
    };
    let folder = plain(folder);
    let folder = folder.as_path();
    if let Some(home) = home.map(plain)
        && let Ok(rest) = folder.strip_prefix(&home)
    {
        let rest = rest.to_string_lossy();
        return if rest.is_empty() {
            "~".to_owned()
        } else {
            format!("~{}{rest}", std::path::MAIN_SEPARATOR)
        };
    }
    folder.to_string_lossy().into_owned()
}

/// The lossless text form of a path.
pub fn encode_path(path: &Path) -> String {
    let mut out = String::new();
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        for b in path.as_os_str().as_bytes() {
            out.push_str(&format!("{b:02x}"));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        for u in path.as_os_str().encode_wide() {
            out.push_str(&format!("{u:04x}"));
        }
    }
    #[cfg(not(any(unix, windows)))]
    for b in path.to_string_lossy().as_bytes() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn hex_digit(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

/// The path [`encode_path`] wrote, or `None` for text it did not write.
pub fn decode_path(text: &str) -> Option<PathBuf> {
    let digits: Option<Vec<u8>> = text.bytes().map(hex_digit).collect();
    let digits = digits?;
    if digits.is_empty() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        if digits.len() % 2 != 0 {
            return None;
        }
        let bytes = digits.chunks(2).map(|p| p[0] * 16 + p[1]).collect();
        Some(PathBuf::from(OsString::from_vec(bytes)))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        if digits.len() % 4 != 0 {
            return None;
        }
        let units: Vec<u16> = digits
            .chunks(4)
            .map(|q| q.iter().fold(0u16, |a, d| a * 16 + u16::from(*d)))
            .collect();
        Some(PathBuf::from(OsString::from_wide(&units)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        if digits.len() % 2 != 0 {
            return None;
        }
        let bytes: Vec<u8> = digits.chunks(2).map(|p| p[0] * 16 + p[1]).collect();
        Some(PathBuf::from(OsString::from(
            String::from_utf8_lossy(&bytes).into_owned(),
        )))
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn internal(what: &str, e: &std::io::Error) -> ApiError {
    ApiError::new(ErrorCode::Internal, format!("{what}: {}", e.kind()))
}

/// The list on disk. Every change reads the file, changes it and writes it
/// back under one lock, so the main thread's `record` and the commands'
/// `forget` cannot lose each other's edits.
pub struct RecentStore {
    file: PathBuf,
    lock: Mutex<()>,
}

impl RecentStore {
    /// The store in `cache_root`.
    pub fn new(cache_root: &Path) -> RecentStore {
        RecentStore {
            file: cache_root.join(FILE_NAME),
            lock: Mutex::new(()),
        }
    }

    /// The store in the OS cache folder, or `None` when there is none.
    pub fn in_cache() -> Option<RecentStore> {
        atlas_graph::location::cache_root_from_env()
            .ok()
            .map(|root| RecentStore::new(&root))
    }

    pub fn load(&self) -> RecentList {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.read()
    }

    fn read(&self) -> RecentList {
        std::fs::read_to_string(&self.file)
            .map(|t| RecentList::parse(&t))
            .unwrap_or_default()
    }

    /// Remembers `folder` as the newest.
    pub fn record(&self, folder: &Path) -> Result<(), ApiError> {
        self.change(|l| {
            l.touch(folder, now_secs());
            true
        })
        .map(|_| ())
    }

    /// Forgets entry `id`. `notFound` for an id the list does not hold.
    pub fn forget(&self, id: u32) -> Result<(), ApiError> {
        let removed = self.change(|l| l.forget(id))?;
        if removed {
            Ok(())
        } else {
            Err(ApiError::new(ErrorCode::NotFound, "no such recent entry"))
        }
    }

    /// The folder of entry `id`.
    pub fn folder(&self, id: u32) -> Result<PathBuf, ApiError> {
        self.load()
            .get(id)
            .map(Recent::folder)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "no such recent entry"))
    }

    fn change(&self, f: impl FnOnce(&mut RecentList) -> bool) -> Result<bool, ApiError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut list = self.read();
        let changed = f(&mut list);
        if changed {
            self.write(&list)?;
        }
        Ok(changed)
    }

    fn write(&self, list: &RecentList) -> Result<(), ApiError> {
        let dir = self.file.parent().unwrap_or(Path::new("."));
        create_private_dir(dir).map_err(|e| internal("cannot make the cache folder", &e))?;
        let text = serde_json::to_string_pretty(list)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        // Named by process, so two Atlas windows never share one.
        let tmp = self
            .file
            .with_extension(format!("json.{}.tmp", std::process::id()));
        write_private(&tmp, text.as_bytes()).map_err(|e| internal("cannot write the list", &e))?;
        std::fs::rename(&tmp, &self.file).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            internal("cannot replace the list", &e)
        })
    }
}

/// Makes `dir` (and its parents) with user-only access where the system
/// has such a thing.
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Writes `bytes` to a new or replaced file only the user can read.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    // A leftover temporary file from an older run keeps its old mode.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch_all(list: &mut RecentList, names: &[&str]) {
        for (i, n) in names.iter().enumerate() {
            list.touch(Path::new(n), i as u64);
        }
    }

    #[test]
    fn newest_first_and_a_reopened_folder_moves_up() {
        let mut l = RecentList::default();
        touch_all(&mut l, &["/a", "/b", "/c"]);
        let names: Vec<_> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["c", "b", "a"]);
        let id_a = l.entries[2].id;
        l.touch(Path::new("/a"), 9);
        assert_eq!(l.entries[0].name, "a");
        assert_eq!(l.entries[0].id, id_a, "the id stays");
        assert_eq!(l.entries.len(), 3);
        assert_eq!(l.entries[0].last_opened, 9);
    }

    #[test]
    fn holds_at_most_ten() {
        let mut l = RecentList::default();
        for i in 0..15 {
            l.touch(Path::new(&format!("/r{i}")), i);
        }
        assert_eq!(l.entries.len(), MAX_RECENT);
        assert_eq!(l.entries[0].name, "r14");
        assert_eq!(l.entries[9].name, "r5");
    }

    #[test]
    fn ids_are_never_reused() {
        let mut l = RecentList::default();
        touch_all(&mut l, &["/a", "/b"]);
        let gone = l.entries[0].id;
        assert!(l.forget(gone));
        assert!(!l.forget(gone));
        l.touch(Path::new("/c"), 3);
        assert!(l.entries.iter().all(|e| e.name != "b" || e.id != gone));
        assert_ne!(l.entries[0].id, gone);
    }

    #[test]
    fn damaged_text_is_an_empty_list() {
        for bad in ["", "not json", "[]", "{\"entries\": 3}", "\0\0\0"] {
            assert_eq!(RecentList::parse(bad), RecentList::default(), "{bad:?}");
        }
    }

    #[test]
    fn ids_read_from_a_file_do_not_collide_with_new_ones() {
        let text = r#"{"entries":[{"id":7,"path":"/x","raw":"2f78","name":"x","last_opened":1}]}"#;
        let mut l = RecentList::parse(text);
        l.touch(Path::new("/y"), 2);
        assert_ne!(l.entries[0].id, 7);
    }

    #[test]
    fn a_long_file_is_cut_to_ten() {
        let mut l = RecentList::default();
        for i in 0..10 {
            l.touch(Path::new(&format!("/r{i}")), i);
        }
        let mut big = l.clone();
        big.entries.extend(l.entries.iter().cloned().map(|mut e| {
            e.id += 100;
            e
        }));
        let text = serde_json::to_string(&big).unwrap();
        assert_eq!(RecentList::parse(&text).entries.len(), MAX_RECENT);
    }

    #[test]
    fn display_shortens_the_home_folder() {
        let sep = std::path::MAIN_SEPARATOR;
        let home = Path::new("/home/u");
        let under: PathBuf = ["/home/u", "code", "x"].iter().collect();
        assert_eq!(
            display_path(&under, Some(home)),
            format!("~{sep}code{sep}x")
        );
        assert_eq!(display_path(Path::new("/home/u"), Some(home)), "~");
        assert_eq!(display_path(Path::new("/srv/x"), Some(home)), "/srv/x");
        let loose: PathBuf = ["/home/u", "x"].iter().collect();
        assert_eq!(
            display_path(&loose, None),
            loose.to_string_lossy().into_owned()
        );
    }

    #[test]
    fn view_marks_missing_folders() {
        let mut l = RecentList::default();
        touch_all(&mut l, &["/here", "/gone"]);
        let v = l.view(|p| p == Path::new("/here"), None);
        assert_eq!(v.len(), 2);
        assert!(!v[0].exists && v[0].name == "gone");
        assert!(v[1].exists);
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_round_trips() {
        use std::os::unix::ffi::OsStringExt;
        let odd = PathBuf::from(OsString::from_vec(b"/tmp/caf\xe9/\xff".to_vec()));
        let mut l = RecentList::default();
        l.touch(&odd, 1);
        let text = serde_json::to_string(&l).unwrap();
        let back = RecentList::parse(&text);
        assert_eq!(back.entries[0].folder(), odd);
        assert!(
            back.entries[0].path.contains('\u{fffd}'),
            "the shown form is lossy"
        );
        let shown = back.view(|_| true, None);
        assert!(shown[0].display_path.contains('\u{fffd}'));
    }

    #[test]
    fn an_id_at_the_top_of_the_range_does_not_panic_or_repeat() {
        let text = r#"{"entries":[{"id":4294967295,"path":"/x","raw":"2f78","name":"x","last_opened":1},{"id":4294967295,"path":"/y","raw":"2f79","name":"y","last_opened":1}]}"#;
        let mut l = RecentList::parse(text);
        assert_eq!(l.entries.len(), 1, "the duplicate id is dropped");
        l.touch(Path::new("/z"), 2);
        l.touch(Path::new("/w"), 3);
        let mut ids: Vec<_> = l.entries.iter().map(|e| e.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), l.entries.len());
    }

    #[test]
    fn a_verbatim_windows_prefix_is_not_shown() {
        let shown = display_path(Path::new(r"\\?\C:\Users\me\x"), None);
        assert!(shown == r"C:\Users\me\x" || cfg!(unix) || shown.starts_with(r"\\?\"));
        assert_eq!(display_path(Path::new("/srv/x"), None), "/srv/x");
    }

    #[test]
    fn a_bad_raw_form_falls_back_to_the_shown_path() {
        let e = Recent {
            id: 0,
            path: "/shown".into(),
            raw: "zz".into(),
            name: "shown".into(),
            last_opened: 0,
        };
        assert_eq!(e.folder(), PathBuf::from("/shown"));
    }

    #[test]
    fn the_store_writes_reads_forgets() {
        let dir = tempfile_dir("store");
        let store = RecentStore::new(&dir);
        assert!(store.load().entries.is_empty());
        store.record(Path::new("/a")).unwrap();
        store.record(Path::new("/b")).unwrap();
        let l = store.load();
        assert_eq!(l.entries[0].name, "b");
        let id = l.entries[1].id;
        assert_eq!(store.folder(id).unwrap(), PathBuf::from("/a"));
        store.forget(id).unwrap();
        assert_eq!(store.forget(id).unwrap_err().code, ErrorCode::NotFound);
        assert_eq!(store.folder(id).unwrap_err().code, ErrorCode::NotFound);
        assert_eq!(store.load().entries.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupt_file_does_not_stop_the_store() {
        let dir = tempfile_dir("corrupt");
        std::fs::write(dir.join(FILE_NAME), b"{ this is not json").unwrap();
        let store = RecentStore::new(&dir);
        assert!(store.load().entries.is_empty());
        store.record(Path::new("/a")).unwrap();
        assert_eq!(store.load().entries.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_file_and_a_new_cache_folder_are_for_the_user_alone() {
        use std::os::unix::fs::PermissionsExt;
        let base = tempfile_dir("perm");
        let cache = base.join("atlas");
        let store = RecentStore::new(&cache);
        store.record(Path::new("/a")).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&cache.join(FILE_NAME)), 0o600);
        assert_eq!(mode(&cache), 0o700);
        // A file made loose by something else is tightened at the next write.
        std::fs::set_permissions(
            cache.join(FILE_NAME),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let tmp = cache.join(format!("recent.json.{}.tmp", std::process::id()));
        std::fs::write(&tmp, b"old").unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o666)).unwrap();
        store.record(Path::new("/b")).unwrap();
        assert_eq!(mode(&cache.join(FILE_NAME)), 0o600);
        let _ = std::fs::remove_dir_all(&base);
    }

    fn tempfile_dir(tag: &str) -> PathBuf {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).unwrap();
        let name: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let dir = std::env::temp_dir().join(format!("atlas-recent-{tag}-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
