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
    /// Carried for callers; no resolver reads it, and `atlas-index` keeps
    /// its resolver state across a change of flags on that ground (story
    /// #438). A resolver that starts to read a flag must have it added to
    /// `atlas-index`'s `link_flags`.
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
/// field types for calls on values, [`crate::core::receiver`]). The
/// unique-name step reads a target Rust method's `self` parameter binding
/// (whether a method call can reach it). A caller that builds the `Repo`
/// with less than each file's full [`FileRefs`] must keep those four. The order of the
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

/// How the files of one [`Repo`] map to those of the next after files were
/// added or removed (story #418). Both repositories are sorted by path, so
/// the map is monotone: a kept file's index only moves by the files added
/// and removed before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMap {
    /// Per old file, its new index; `None` for a removed file.
    old_to_new: Vec<Option<FileIdx>>,
    /// Per new file, its old index; `None` for an added file.
    new_to_old: Vec<Option<FileIdx>>,
}

impl FileMap {
    /// From the new index of each old file (`None`: removed) and the new
    /// file count. Refused unless the kept files keep their order and
    /// every new index is in range and used once.
    pub fn new(old_to_new: Vec<Option<FileIdx>>, new_len: usize) -> Result<Self> {
        let mut new_to_old = vec![None; new_len];
        let mut last: Option<FileIdx> = None;
        for (o, n) in old_to_new.iter().enumerate() {
            let Some(n) = *n else { continue };
            if (n as usize) >= new_len || last.is_some_and(|l| n <= l) {
                return Err(AtlasError::Invalid(
                    "file map is not monotone or out of range".into(),
                ));
            }
            last = Some(n);
            new_to_old[n as usize] = Some(o as FileIdx);
        }
        Ok(FileMap {
            old_to_new,
            new_to_old,
        })
    }

    /// The map of two repositories whose files of one path are the same
    /// file, except the old files `removed` (sorted or not), which are gone
    /// even when a file of the same path is in `new` (a file replaced).
    pub fn by_path(old: &Repo, new: &Repo, removed: &[FileIdx]) -> Result<Self> {
        let mut gone = vec![false; old.files().len()];
        for &r in removed {
            if let Some(g) = gone.get_mut(r as usize) {
                *g = true;
            }
        }
        let mut j = 0;
        let nf = new.files();
        let map = old
            .files()
            .iter()
            .enumerate()
            .map(|(i, f)| {
                if gone[i] {
                    return None;
                }
                while j < nf.len() && nf[j].path < f.path {
                    j += 1;
                }
                (j < nf.len() && nf[j].path == f.path).then_some(j as FileIdx)
            })
            .collect();
        FileMap::new(map, nf.len())
    }

    /// The identity on `n` files.
    pub fn identity(n: usize) -> Self {
        FileMap {
            old_to_new: (0..n as FileIdx).map(Some).collect(),
            new_to_old: (0..n as FileIdx).map(Some).collect(),
        }
    }

    /// The new index of old file `f`; `None` when it was removed.
    pub fn new_of(&self, f: FileIdx) -> Option<FileIdx> {
        self.old_to_new.get(f as usize).copied().flatten()
    }

    /// The old index of new file `f`; `None` when it was added.
    pub fn old_of(&self, f: FileIdx) -> Option<FileIdx> {
        self.new_to_old.get(f as usize).copied().flatten()
    }

    /// Old file count.
    pub fn old_len(&self) -> usize {
        self.old_to_new.len()
    }

    /// New file count.
    pub fn new_len(&self) -> usize {
        self.new_to_old.len()
    }

    /// Old indexes of the removed files, ascending.
    pub fn removed(&self) -> impl Iterator<Item = FileIdx> + '_ {
        self.old_to_new
            .iter()
            .enumerate()
            .filter(|(_, n)| n.is_none())
            .map(|(o, _)| o as FileIdx)
    }

    /// New indexes of the added files, ascending.
    pub fn added(&self) -> impl Iterator<Item = FileIdx> + '_ {
        self.new_to_old
            .iter()
            .enumerate()
            .filter(|(_, o)| o.is_none())
            .map(|(n, _)| n as FileIdx)
    }

    /// Whether no file was added or removed.
    pub fn is_identity(&self) -> bool {
        self.old_to_new.len() == self.new_to_old.len()
            && self.old_to_new.iter().all(Option::is_some)
    }

    /// `v`, one entry per old file, as one entry per new file: removed
    /// files' entries dropped, `fill()` for added files.
    pub fn remap_vec<T>(&self, v: Vec<T>, mut fill: impl FnMut() -> T) -> Vec<T> {
        debug_assert_eq!(v.len(), self.old_len());
        let mut out: Vec<T> = Vec::with_capacity(self.new_len());
        let mut old = v.into_iter().enumerate();
        for &o in &self.new_to_old {
            match o {
                Some(o) => {
                    let (_, x) = old
                        .by_ref()
                        .find(|(i, _)| *i == o as usize)
                        .expect("monotone map");
                    out.push(x);
                }
                None => out.push(fill()),
            }
        }
        out
    }
}
