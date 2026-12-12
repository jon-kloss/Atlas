//! Parallel node columns with string arenas.

use std::ops::Range;

use atlas_core::{Lang, NodeFlags, NodeId, NodeKind, Subkind};

use crate::write::NodeRow;

/// A dense node index. Structure nodes count up from 0 and stay valid for
/// the life of a `Graph`. A symbol index has [`SYMBOL_BIT`] set and is valid
/// only until the next symbol load, unload or replacement.
pub type Ix = u32;

/// "No node": the parent of a root, the file of a node without one.
pub const NONE: Ix = u32::MAX;

/// Set on the index of a symbol node.
pub const SYMBOL_BIT: Ix = 1 << 31;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Span {
    start: u32,
    len: u32,
}

/// One set of node columns: the structure nodes, or all loaded symbols.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cols {
    pub ids: Vec<NodeId>,
    pub parent: Vec<Ix>,
    pub kind: Vec<NodeKind>,
    pub subkind: Vec<Subkind>,
    pub lang: Vec<Lang>,
    pub flags: Vec<NodeFlags>,
    /// The owning file (structure index), or [`NONE`].
    pub file: Vec<Ix>,
    pub start_line: Vec<u32>,
    pub end_line: Vec<u32>,
    name_at: Vec<Span>,
    path_at: Vec<Span>,
    names: String,
    paths: Vec<u8>,
    garbage: usize,
}

impl Cols {
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn name(&self, i: usize) -> &str {
        let s = self.name_at[i];
        &self.names[s.start as usize..(s.start + s.len) as usize]
    }

    pub fn path(&self, i: usize) -> &[u8] {
        let s = self.path_at[i];
        &self.paths[s.start as usize..(s.start + s.len) as usize]
    }

    fn put_name(&mut self, name: &str) -> Span {
        let start = self.names.len() as u32;
        self.names.push_str(name);
        Span {
            start,
            len: name.len() as u32,
        }
    }

    fn put_path(&mut self, path: &[u8]) -> Span {
        let start = self.paths.len() as u32;
        self.paths.extend_from_slice(path);
        Span {
            start,
            len: path.len() as u32,
        }
    }

    /// Append a row; `parent` and `file` are already indexes.
    pub fn push(&mut self, row: &NodeRow, parent: Ix, file: Ix) -> usize {
        let name = self.put_name(&row.name);
        let path = self.put_path(row.path.as_bytes());
        self.ids.push(row.id);
        self.parent.push(parent);
        self.kind.push(row.kind);
        self.subkind.push(row.subkind);
        self.lang.push(row.lang);
        self.flags.push(row.flags);
        self.file.push(file);
        self.start_line.push(row.start_line);
        self.end_line.push(row.end_line);
        self.name_at.push(name);
        self.path_at.push(path);
        self.ids.len() - 1
    }

    /// Overwrite row `i` in place.
    pub fn set(&mut self, i: usize, row: &NodeRow, parent: Ix, file: Ix) {
        self.garbage += (self.name_at[i].len + self.path_at[i].len) as usize;
        self.name_at[i] = self.put_name(&row.name);
        self.path_at[i] = self.put_path(row.path.as_bytes());
        self.ids[i] = row.id;
        self.parent[i] = parent;
        self.kind[i] = row.kind;
        self.subkind[i] = row.subkind;
        self.lang[i] = row.lang;
        self.flags[i] = row.flags;
        self.file[i] = file;
        self.start_line[i] = row.start_line;
        self.end_line[i] = row.end_line;
        if self.garbage > 4096 && self.garbage > (self.names.len() + self.paths.len()) / 2 {
            let len = self.len();
            *self = self.kept(std::slice::from_ref(&(0..len)), |p| p);
        }
    }

    /// A new, tightly sized copy holding only `keep` (ascending, disjoint
    /// ranges); `remap` rewrites every parent index.
    pub fn kept(&self, keep: &[Range<usize>], remap: impl Fn(Ix) -> Ix) -> Cols {
        let n: usize = keep.iter().map(|r| r.len()).sum();
        let mut out = Cols::default();
        out.ids.reserve_exact(n);
        out.parent.reserve_exact(n);
        out.kind.reserve_exact(n);
        out.subkind.reserve_exact(n);
        out.lang.reserve_exact(n);
        out.flags.reserve_exact(n);
        out.file.reserve_exact(n);
        out.start_line.reserve_exact(n);
        out.end_line.reserve_exact(n);
        out.name_at.reserve_exact(n);
        out.path_at.reserve_exact(n);
        let (mut nb, mut pb) = (0usize, 0usize);
        for r in keep {
            for i in r.clone() {
                nb += self.name_at[i].len as usize;
                pb += self.path_at[i].len as usize;
            }
        }
        out.names.reserve_exact(nb);
        out.paths.reserve_exact(pb);
        for r in keep {
            for i in r.clone() {
                let name = self.name_at[i];
                let path = self.path_at[i];
                out.name_at.push(Span {
                    start: out.names.len() as u32,
                    len: name.len,
                });
                out.names
                    .push_str(&self.names[name.start as usize..(name.start + name.len) as usize]);
                out.path_at.push(Span {
                    start: out.paths.len() as u32,
                    len: path.len,
                });
                out.paths.extend_from_slice(
                    &self.paths[path.start as usize..(path.start + path.len) as usize],
                );
                out.ids.push(self.ids[i]);
                let p = self.parent[i];
                out.parent.push(if p == NONE { p } else { remap(p) });
                out.kind.push(self.kind[i]);
                out.subkind.push(self.subkind[i]);
                out.lang.push(self.lang[i]);
                out.flags.push(self.flags[i]);
                out.file.push(self.file[i]);
                out.start_line.push(self.start_line[i]);
                out.end_line.push(self.end_line[i]);
            }
        }
        out
    }

    pub fn shrink_to_fit(&mut self) {
        self.ids.shrink_to_fit();
        self.parent.shrink_to_fit();
        self.kind.shrink_to_fit();
        self.subkind.shrink_to_fit();
        self.lang.shrink_to_fit();
        self.flags.shrink_to_fit();
        self.file.shrink_to_fit();
        self.start_line.shrink_to_fit();
        self.end_line.shrink_to_fit();
        self.name_at.shrink_to_fit();
        self.path_at.shrink_to_fit();
        self.names.shrink_to_fit();
        self.paths.shrink_to_fit();
    }

    /// Bytes in use (lengths, not capacities).
    pub fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        let n = self.len();
        n * (size_of::<NodeId>()
            + 2 * size_of::<u32>()
            + size_of::<NodeKind>()
            + size_of::<Subkind>()
            + size_of::<Lang>()
            + size_of::<NodeFlags>()
            + 2 * size_of::<u32>()
            + 2 * size_of::<Span>())
            + self.names.len()
            + self.paths.len()
    }
}
