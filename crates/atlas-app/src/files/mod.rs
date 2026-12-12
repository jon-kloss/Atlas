//! The Rust side of the code panel (#142, SDD 13.1, 20, 21): reading a
//! file of the open repository, saving an edited one exactly as edited,
//! and noticing when a file open in the panel changes on disk.
//!
//! A save is one of only two ways Atlas writes to a repository (SDD 20), so
//! this is built to be boring:
//!
//! - The page names files by node id; the path comes from the graph and is
//!   refused unless it resolves inside the root ([`resolve`]).
//! - A save first hashes the bytes on disk and writes nothing if they are
//!   not the ones the editor last saw ([`SaveOutcome::Conflict`]).
//! - The file is written in place: opened, truncated, written, synced. No
//!   temporary file is created in the working tree, so permissions,
//!   ownership, hard links and a symbolic link inside the root survive. A
//!   crash in the middle of the write can leave the file short; the editor
//!   still holds the text while the app lives.
//! - File contents are never logged.
//!
//! Every function here blocks on the disk: call it from the blocking pool.

pub mod detect;
pub mod resolve;
pub mod text;

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};

use atlas_api::frame::{FileMeta, Frame};
use atlas_api::{ApiError, ApiEvent, DiskChange, ErrorCode, ReadOnlyReason, SaveOutcome};

use crate::api::{FileEntry, NodePaths};
use detect::{FileFacts, MAX_SEND_BYTES, detect, detect_stream, hash, hex};
use resolve::{Resolved, canonical, check_inside, resolve};
use text::{from_editor_text, to_editor_text};

fn internal(m: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::Internal, m.to_string())
}

fn io_error(e: &std::io::Error) -> ApiError {
    match e.kind() {
        ErrorKind::NotFound => ApiError::new(ErrorCode::NotFound, "the file is not on disk"),
        _ => internal(format!("cannot read the file: {e}")),
    }
}

/// A file read for the panel: its facts and, when it has text, the editor
/// text.
pub struct ReadFile {
    pub facts: FileFacts,
    pub text: Option<String>,
}

fn writable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| !m.permissions().readonly())
}

/// Reads the resolved file. A file over [`MAX_SEND_BYTES`] is scanned in
/// chunks and its text not kept.
pub fn read_resolved(r: &Resolved) -> Result<ReadFile, ApiError> {
    let w = writable(&r.path);
    let len = std::fs::metadata(&r.path).map_err(|e| io_error(&e))?.len();
    if len > MAX_SEND_BYTES {
        let f = std::fs::File::open(&r.path).map_err(|e| io_error(&e))?;
        let facts = detect_stream(f, r.entry.asset, w).map_err(|e| io_error(&e))?;
        return Ok(ReadFile { facts, text: None });
    }
    let bytes = std::fs::read(&r.path).map_err(|e| io_error(&e))?;
    let facts = detect(&bytes, r.entry.asset, w);
    let text = facts.has_text().then(|| to_editor_text(&bytes, &facts));
    Ok(ReadFile { facts, text })
}

/// The frame metadata for a file read.
#[must_use]
pub fn file_meta(node: atlas_core::NodeId, name: &str, read: &ReadFile) -> FileMeta {
    let f = &read.facts;
    FileMeta {
        node: node.into(),
        name: name.to_owned(),
        len: f.len as f64,
        lines: f.lines,
        encoding: f.encoding(),
        line_ending: f.line_ending,
        read_only: f.read_only,
        binary: f.binary,
        has_text: read.text.is_some(),
        text_limit: MAX_SEND_BYTES as f64,
        disk_hash: f.hash_hex(),
    }
}

/// The `file` frame for a file read.
pub fn file_frame(
    node: atlas_core::NodeId,
    name: &str,
    read: ReadFile,
) -> Result<Vec<u8>, ApiError> {
    let meta = file_meta(node, name, &read);
    let payload = read.text.map(String::into_bytes).unwrap_or_default();
    Frame::new(meta, payload).encode().map_err(internal)
}

/// BLAKE3 of a file's bytes, read in chunks.
pub fn hash_file(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut f = std::fs::File::open(path)?;
    let mut h = blake3::Hasher::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(*h.finalize().as_bytes())
}

/// A file open in the panel.
#[derive(Clone, Debug)]
struct OpenFile {
    /// Where it was last found, resolved; used to save it again after it
    /// was deleted.
    path: PathBuf,
    root: PathBuf,
    entry: FileEntry,
    /// Its bytes on disk as Atlas last knew them (read, or written by a
    /// save); `None` while it is deleted.
    hash: Option<[u8; 32]>,
    /// How its text was converted, to save a deleted file the same way.
    facts: FileFacts,
}

/// Where `FileChangedOnDisk` events go.
pub type Publish = Box<dyn Fn(ApiEvent) + Send + Sync>;

/// The files open in the code panel of one window, and the reading and
/// saving of files of its repository.
pub struct Files {
    paths: Arc<dyn NodePaths>,
    open: Mutex<HashMap<atlas_core::NodeId, OpenFile>>,
    generation: AtomicU32,
    publish: Publish,
}

impl Files {
    #[must_use]
    pub fn new(paths: Arc<dyn NodePaths>, publish: Publish) -> Self {
        Files {
            paths,
            open: Mutex::new(HashMap::new()),
            generation: AtomicU32::new(0),
            publish,
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<atlas_core::NodeId, OpenFile>> {
        self.open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Reads the file `node` names.
    pub fn read(&self, node: atlas_core::NodeId) -> Result<(Resolved, ReadFile), ApiError> {
        let r = resolve(self.paths.as_ref(), node)?;
        let read = read_resolved(&r)?;
        Ok((r, read))
    }

    /// Reads the file and adds it to the open set: from now on a change on
    /// disk by anything but Atlas publishes `fileChangedOnDisk`.
    pub fn open(&self, node: atlas_core::NodeId) -> Result<(Resolved, ReadFile), ApiError> {
        // Under the lock, so a change check cannot run between the read and
        // the entry.
        let mut open = self.lock();
        let (r, read) = self.read(node)?;
        open.insert(
            node,
            OpenFile {
                path: r.path.clone(),
                root: r.root.clone(),
                entry: r.entry.clone(),
                hash: Some(read.facts.hash),
                facts: read.facts.clone(),
            },
        );
        Ok((r, read))
    }

    /// Takes the file out of the open set. Closing a file that is not open
    /// does nothing.
    pub fn close(&self, node: atlas_core::NodeId) {
        self.lock().remove(&node);
    }

    /// The nodes open now, sorted.
    #[must_use]
    pub fn open_nodes(&self) -> Vec<atlas_core::NodeId> {
        let mut v: Vec<_> = self.lock().keys().copied().collect();
        v.sort_unstable();
        v
    }

    /// Saves `text` (the editor text) to the file `node` names, if its bytes
    /// on disk hash to `expected` (`None`: the editor expects no file, after
    /// it was deleted). Writes only that one file.
    pub fn save(
        &self,
        node: atlas_core::NodeId,
        expected: Option<[u8; 32]>,
        text: &str,
    ) -> Result<SaveOutcome, ApiError> {
        // Change checks wait while a save writes, so Atlas's own write is
        // never taken for someone else's.
        let mut open = self.lock();
        let r = match resolve(self.paths.as_ref(), node) {
            Ok(r) => r,
            Err(e) if e.code == ErrorCode::NotFound => {
                let Some(o) = open.get(&node).cloned() else {
                    return Err(e);
                };
                if o.path.exists() {
                    // The graph does not name it (yet), as after it was
                    // saved again: check it where it was, like any save.
                    resolve::resolve_entry(FileEntry {
                        path: o.path.clone(),
                        root: o.root.clone(),
                        ..o.entry.clone()
                    })?
                } else {
                    if expected.is_some() {
                        return Ok(SaveOutcome::Conflict { disk_hash: None });
                    }
                    // A file that could not be saved before is not
                    // recreated either: its text may be lossy.
                    if let Some(reason) = o
                        .facts
                        .read_only
                        .filter(|r| *r != ReadOnlyReason::NotWritable)
                    {
                        return Ok(SaveOutcome::Refused { reason });
                    }
                    let bytes = from_editor_text(text, &o.facts);
                    let written = recreate(&o.root, &o.path, &bytes)?;
                    if let Some(e) = open.get_mut(&node) {
                        e.hash = Some(written);
                    }
                    return Ok(SaveOutcome::Saved {
                        disk_hash: hex(&written),
                    });
                }
            }
            Err(e) => return Err(e),
        };
        let read = read_resolved(&r)?;
        let disk = read.facts.hash;
        if expected != Some(disk) {
            if let Some(o) = open.get_mut(&node) {
                o.hash = Some(disk);
            }
            return Ok(SaveOutcome::Conflict {
                disk_hash: Some(hex(&disk)),
            });
        }
        if let Some(reason) = read.facts.read_only {
            return Ok(SaveOutcome::Refused { reason });
        }
        let bytes = from_editor_text(text, &read.facts);
        let written = hash(&bytes);
        match write_in_place(&r.path, &bytes) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                return Ok(SaveOutcome::Refused {
                    reason: ReadOnlyReason::NotWritable,
                });
            }
            Err(e) => {
                // The file may be short now; say so without its contents.
                eprintln!(
                    "atlas-app: saving {} failed: {e}",
                    r.path
                        .strip_prefix(&r.root)
                        .unwrap_or(Path::new("?"))
                        .display()
                );
                return Err(internal(format!("could not write the file: {e}")));
            }
        }
        if let Some(o) = open.get_mut(&node) {
            o.hash = Some(written);
            o.path = r.path.clone();
            o.facts = read.facts;
        }
        Ok(SaveOutcome::Saved {
            disk_hash: hex(&written),
        })
    }

    /// Checks the open files a change on disk named (all of them when
    /// `more`), and publishes `fileChangedOnDisk` for each whose bytes are
    /// not the ones Atlas last knew. A file moved by the change is followed
    /// to its new path.
    pub fn changed(&self, nodes: &[atlas_core::NodeId], more: bool) {
        let mut open = self.lock();
        let mut events = Vec::new();
        for (node, o) in open.iter_mut() {
            if !more && !nodes.contains(node) {
                continue;
            }
            // The graph may not know the file (yet): a file saved again
            // after it was deleted is checked where it was.
            let found = resolve(self.paths.as_ref(), *node).or_else(|_| {
                resolve::resolve_entry(FileEntry {
                    path: o.path.clone(),
                    root: o.root.clone(),
                    ..o.entry.clone()
                })
            });
            let now = match found {
                Ok(r) => {
                    o.path = r.path;
                    o.root = r.root;
                    match hash_file(&o.path) {
                        Ok(h) => Some(h),
                        Err(e) if e.kind() == ErrorKind::NotFound => None,
                        // Not readable for a moment (a lock, a sharing
                        // violation): not a deletion. Check it next time.
                        Err(_) => continue,
                    }
                }
                // Gone, or resolving outside the root.
                Err(_) => None,
            };
            if now != o.hash {
                o.hash = now;
                let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
                events.push(DiskChange {
                    generation,
                    node: Some((*node).into()),
                    disk_hash: now.as_ref().map(hex),
                    deleted: now.is_none(),
                });
            }
        }
        drop(open);
        events.sort_by_key(|e| e.generation);
        for disk_change in events {
            (self.publish)(ApiEvent::FileChangedOnDisk { disk_change });
        }
    }

    /// A [`crate::api::Sink`] for the event hub that hands every
    /// `filesChanged` to [`Files::changed`] on a thread of its own: the
    /// hub's thread never waits for the disk.
    pub fn change_feed(self: &Arc<Self>) -> std::io::Result<ChangeFeed> {
        let (tx, rx) = mpsc::channel::<(Vec<atlas_core::NodeId>, bool)>();
        let weak = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("atlas-files".into())
            .spawn(move || {
                for (nodes, more) in rx {
                    let Some(files) = weak.upgrade() else {
                        return;
                    };
                    files.changed(&nodes, more);
                }
            })?;
        Ok(ChangeFeed(Mutex::new(tx)))
    }
}

/// The hub's handle on the change thread; see [`Files::change_feed`].
pub struct ChangeFeed(Mutex<mpsc::Sender<(Vec<atlas_core::NodeId>, bool)>>);

impl crate::api::Sink for ChangeFeed {
    fn send(&self, envelope: atlas_api::Envelope) -> bool {
        let ApiEvent::FilesChanged { changed_files } = envelope.event else {
            return true;
        };
        let nodes = changed_files
            .nodes
            .iter()
            .filter_map(|n| n.parse().ok())
            .collect();
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .send((nodes, changed_files.more))
            .is_ok()
    }
}

/// Writes `bytes` over the file at `path`: open, truncate, write, sync.
/// No other file is created.
fn write_in_place(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = OpenOptions::new().write(true).truncate(true).open(path)?;
    f.write_all(bytes)?;
    f.flush()?;
    f.sync_all()
}

/// Creates the deleted file at `path` again with `bytes`, if its folder
/// still resolves inside `root`. Never replaces a file that appeared.
fn recreate(root: &Path, path: &Path, bytes: &[u8]) -> Result<[u8; 32], ApiError> {
    let refused = || ApiError::new(ErrorCode::Refused, "the file's folder is gone");
    let parent = path.parent().ok_or_else(refused)?;
    let name = path.file_name().ok_or_else(refused)?;
    let parent = canonical(parent).map_err(|_| refused())?;
    let root = canonical(root)?;
    if parent != root {
        check_inside(&root, &parent)?;
    }
    let target = parent.join(name);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|e| match e.kind() {
            ErrorKind::AlreadyExists => ApiError::new(ErrorCode::Refused, "a file appeared there"),
            ErrorKind::PermissionDenied => ApiError::new(ErrorCode::Refused, "not writable"),
            _ => internal(format!("could not create the file: {e}")),
        })?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| internal(format!("could not write the file: {e}")))?;
    Ok(hash(bytes))
}

/// Parses a hash header: 64 hex digits, or empty for "no file".
pub fn parse_expected(v: &str) -> Result<Option<[u8; 32]>, ApiError> {
    if v.is_empty() {
        return Ok(None);
    }
    blake3::Hash::from_hex(v)
        .map(|h| Some(*h.as_bytes()))
        .map_err(|_| ApiError::new(ErrorCode::Refused, "the expected hash is 64 hex digits"))
}

#[cfg(test)]
mod tests;
