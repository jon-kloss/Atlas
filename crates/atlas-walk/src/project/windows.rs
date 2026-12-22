//! Keep each directory open without sharing delete or write until its
//! descendants close. Inspect the opened handle itself for reparse points,
//! including junctions. Never resolve an unchecked child through a link.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FILE_SHARE_READ: u32 = 1;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

pub struct Directory(Arc<Pinned>);

struct Pinned {
    path: PathBuf,
    _handle: File,
    _parent: Option<Arc<Pinned>>,
}

fn open(path: &Path, directory: bool) -> io::Result<File> {
    let handle = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .security_qos_flags(0)
        .open(path)?;
    let meta = handle.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if directory && !meta.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    if !directory && meta.is_dir() {
        return Err(io::ErrorKind::IsADirectory.into());
    }
    Ok(handle)
}

impl Directory {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        Self::pin(std::path::absolute(path)?, None)
    }

    fn pin(path: PathBuf, parent: Option<Arc<Pinned>>) -> io::Result<Self> {
        Ok(Self(Arc::new(Pinned {
            _handle: open(&path, true)?,
            path,
            _parent: parent,
        })))
    }

    pub(crate) fn child(&self, name: &str) -> io::Result<Self> {
        Self::pin(self.0.path.join(name), Some(self.0.clone()))
    }

    pub(super) fn file(&self, name: &str) -> io::Result<File> {
        open(&self.0.path.join(name), false)
    }

    pub(super) fn names(&self) -> io::Result<Vec<OsString>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.0.path)? {
            let name = entry?.file_name();
            if super::is_manifest(&name) {
                names.push(name);
            }
        }
        Ok(names)
    }
}
