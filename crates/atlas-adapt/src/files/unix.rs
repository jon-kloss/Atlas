//! Resolve exactly one component per openat, relative to a held directory.
//! A directory rename cannot redirect a later open through a new symlink.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;

use rustix::fs::{Dir, Mode, OFlags, open, openat};

pub(crate) struct Directory(File);

fn flags() -> OFlags {
    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW
}

impl Directory {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let fd = open(path, flags() | OFlags::DIRECTORY, Mode::empty())?;
        Ok(Self(fd.into()))
    }

    pub(crate) fn child(&self, name: &str) -> io::Result<Self> {
        let fd = openat(&self.0, name, flags() | OFlags::DIRECTORY, Mode::empty())?;
        Ok(Self(fd.into()))
    }

    pub(super) fn file(&self, name: &str) -> io::Result<File> {
        // A substituted FIFO must not block before the regular-file check.
        let flags = flags() | OFlags::NONBLOCK | OFlags::NOCTTY;
        Ok(openat(&self.0, name, flags, Mode::empty())?.into())
    }

    pub(super) fn names(&self) -> io::Result<Vec<OsString>> {
        let mut names = Vec::new();
        for entry in Dir::read_from(&self.0)? {
            let entry = entry?;
            let bytes = entry.file_name().to_bytes();
            if bytes.ends_with(b".toml") {
                names.push(OsString::from_vec(bytes.to_vec()));
            }
        }
        Ok(names)
    }
}
