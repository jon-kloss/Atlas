//! What the resolver reads: per file, its symbols and references, and the
//! repository as a whole. Built by the caller (story #301 converts from the
//! parse output); tests build them by hand.

use atlas_core::{AtlasError, FileRefs, Lang, NodeFlags, NodeId, RepoPath, Result, SymbolKind};

/// Index of a file in [`Repo::files`].
pub type FileIdx = u32;

/// One symbol (definition) of a file, as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolIn {
    /// The symbol's node id.
    pub id: NodeId,
    /// The short name (`bar` for `Foo::bar`), as [`Lang::short_name`].
    pub name: String,
    /// The qualified name (`Foo::bar`, `K.m`).
    pub qualified: String,
    pub kind: SymbolKind,
    /// Index of the enclosing symbol in the same file's list, if any. An
    /// index out of range is treated as `None`.
    pub parent: Option<u32>,
    pub exported: bool,
    /// 1-based, inclusive.
    pub start_line: u32,
    pub end_line: u32,
}

/// One file to resolve. [`atlas_core::Reference::scope`] and
/// [`atlas_core::Import::scope`] index into `symbols`.
#[derive(Clone, Copy, Debug)]
pub struct FileInput<'a> {
    /// The file's node id.
    pub file: NodeId,
    pub path: &'a RepoPath,
    pub lang: Lang,
    /// The unit (crate, package, app) the file belongs to, if any.
    pub unit: Option<NodeId>,
    pub flags: NodeFlags,
    pub symbols: &'a [SymbolIn],
    pub refs: &'a FileRefs,
}

/// A unit (crate, package, app), for the language resolvers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitIn<'a> {
    pub id: NodeId,
    /// The folder holding the manifest.
    pub root: &'a RepoPath,
    /// The manifest's file name (`Cargo.toml`, `package.json`, `pyproject.toml`).
    pub manifest: &'a str,
    /// The unit's name as its manifest gives it.
    pub name: &'a str,
}

/// Every file of the run, sorted by path, and the units.
///
/// A language resolver's `prepare` reads, from every file: the imports,
/// the `Inherit` references and the `Field` type bindings (supertypes and
/// field types for calls on values, [`crate::core::receiver`]). A caller
/// that builds the `Repo` with less than each file's full
/// [`FileRefs`] must keep those three. The order of the
/// input does not matter: [`Repo::new`] sorts.
#[derive(Debug)]
pub struct Repo<'a> {
    files: Vec<FileInput<'a>>,
    units: Vec<UnitIn<'a>>,
}

impl<'a> Repo<'a> {
    /// Sorts files by path and units by (root, id). Two files with one path,
    /// or more than `u32::MAX` files, are refused.
    pub fn new(mut files: Vec<FileInput<'a>>, mut units: Vec<UnitIn<'a>>) -> Result<Self> {
        if u32::try_from(files.len()).is_err() {
            return Err(AtlasError::Invalid("too many files to resolve".into()));
        }
        // Callers that keep their files sorted (the index) pay one pass:
        // strictly increasing paths are sorted and have no repeats.
        if !files.windows(2).all(|w| w[0].path < w[1].path) {
            files.sort_by(|a, b| a.path.cmp(b.path));
            if let Some(w) = files.windows(2).find(|w| w[0].path == w[1].path) {
                return Err(AtlasError::Invalid(format!(
                    "file given twice to the resolver: {}",
                    w[0].path.display()
                )));
            }
        }
        units.sort_by(|a, b| (a.root, a.id).cmp(&(b.root, b.id)));
        Ok(Repo { files, units })
    }

    /// All files, sorted by path.
    pub fn files(&self) -> &[FileInput<'a>] {
        &self.files
    }

    /// The file at `idx`.
    pub fn file(&self, idx: FileIdx) -> &FileInput<'a> {
        &self.files[idx as usize]
    }

    /// All units, sorted by root.
    pub fn units(&self) -> &[UnitIn<'a>] {
        &self.units
    }

    /// The index of the file at `path`.
    pub fn file_index(&self, path: &RepoPath) -> Option<FileIdx> {
        self.files
            .binary_search_by(|f| f.path.cmp(path))
            .ok()
            .map(|i| i as FileIdx)
    }

    /// The symbol `sym` of file `file`.
    pub fn symbol(&self, s: SymRef) -> &'a SymbolIn {
        &self.files[s.file as usize].symbols[s.sym as usize]
    }
}

/// A symbol by position: file index and index in that file's symbols.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SymRef {
    pub file: FileIdx,
    pub sym: u32,
}
