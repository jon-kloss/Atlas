//! The resolver state kept between link updates (story #410).
//!
//! Building the symbol table and the language resolvers' prepared state
//! for every file is most of the cost of a link update on a large
//! repository (about 750 ms at 100,000 files). [`Kept`] holds them, with a
//! snapshot of the inputs they were built from, until an update changes
//! what they read: see [`same_for_prepare`].
//!
//! The snapshot shares each file's held inputs with the link state through
//! an [`Arc`], so keeping it costs the file rows, the units and the
//! pointers, plus the old inputs of the files edited since the build.

use std::sync::Arc;

use atlas_core::{FileRefs, Result};
use atlas_resolve::core::{FileInput, PreparedSet, Registry, Repo, SymbolIn, SymbolTable};
use self_cell::self_cell;

use crate::links::{FileRow, Held, Units};

/// The inputs a [`Kept`] state was built from.
pub(crate) struct Snapshot {
    pub(crate) files: Vec<FileRow>,
    pub(crate) held: Vec<Arc<Held>>,
    pub(crate) units: Units,
}

self_cell!(
    struct RepoCell {
        owner: Snapshot,
        #[covariant]
        dependent: Repo,
    }
);

/// The symbol table and prepared resolvers of one build.
pub(crate) struct Built<'a> {
    table: SymbolTable<'a>,
    prepared: PreparedSet<'a>,
}

self_cell!(
    struct KeptCell {
        owner: RepoCell,
        #[not_covariant]
        dependent: Built,
    }
);

/// A built resolver state and the inputs it borrows.
pub(crate) struct Kept {
    cell: KeptCell,
    /// Heap bytes of the symbol table.
    table_bytes: u64,
}

impl Kept {
    /// Build the repository view, the symbol table and the prepared
    /// resolvers of `registry` for `snap`.
    pub(crate) fn build(snap: Snapshot, registry: &Registry) -> Result<Kept> {
        let repo = RepoCell::try_new(snap, |s| {
            let inputs: Vec<FileInput<'_>> = s
                .files
                .iter()
                .zip(&s.held)
                .map(|(f, h)| FileInput {
                    file: f.id,
                    path: &f.path,
                    lang: f.lang,
                    unit: f.unit,
                    flags: f.flags,
                    symbols: &h.symbols,
                    refs: &h.refs,
                })
                .collect();
            Repo::new(inputs, s.units.as_input())
        })?;
        debug_assert!(
            repo.borrow_dependent()
                .files()
                .iter()
                .zip(&repo.borrow_owner().files)
                .all(|(a, b)| a.file == b.id)
        );
        let cell = KeptCell::new(repo, |rc| {
            let repo = rc.borrow_dependent();
            Built {
                table: SymbolTable::build(repo),
                prepared: registry.prepare(repo),
            }
        });
        let table_bytes = cell.with_dependent(|_, b| b.table.heap_bytes() as u64);
        Ok(Kept { cell, table_bytes })
    }

    /// Call `f` with the repository view, the symbol table and the prepared
    /// resolvers.
    pub(crate) fn with<R>(
        &self,
        f: impl for<'a> FnOnce(&'a Repo<'a>, &'a SymbolTable<'a>, &'a PreparedSet<'a>) -> R,
    ) -> R {
        self.cell
            .with_dependent(|rc, b| f(rc.borrow_dependent(), &b.table, &b.prepared))
    }

    /// The inputs the state was built from.
    pub(crate) fn snapshot(&self) -> &Snapshot {
        self.cell.borrow_owner().borrow_owner()
    }

    /// Heap bytes of the symbol table.
    pub(crate) fn table_bytes(&self) -> u64 {
        self.table_bytes
    }
}

/// Whether a state built with `b` in place of `a` would be the same, for
/// every file other than this one, and for this one when it is resolved
/// with its own new inputs ([`atlas_resolve::core::resolve_file_as`]).
///
/// The resolvers' prepared state reads, of each file, its symbols and what
/// [`crate::links::kept_for_prepare`] keeps of its references (imports,
/// `Inherit` references, type bindings, inline module spans). It reads line
/// numbers only to compare lines of the same file with each other (which
/// inline module or function holds an import, a binding or a module, and
/// which binding comes before a reference) and never across files; and it
/// gives a line out only in the edges of the file the line belongs to,
/// which are resolved from the file's new inputs. So two inputs that are
/// equal once each line is replaced by its rank among all the lines of
/// that file's inputs give the same state. A save that adds or removes
/// lines inside a body keeps the order; one that changes a symbol, an
/// import, a binding or a module span does not match and the state is
/// built again.
pub(crate) fn same_for_prepare(a: &Held, b: &Held) -> bool {
    let read = |h: &Held| h.symbols.iter().all(|s| prepare_reads_symbol(s.kind));
    debug_assert!(read(a) && read(b));
    a.resolve == b.resolve
        && a.stale == b.stale
        && a.unmatched == b.unmatched
        && a.symbols.len() == b.symbols.len()
        && a.refs.imports.len() == b.refs.imports.len()
        && a.refs.refs.len() == b.refs.refs.len()
        && a.refs.bindings.len() == b.refs.bindings.len()
        && a.refs.modules.len() == b.refs.modules.len()
        && ranked(&a.symbols, &a.refs) == ranked(&b.symbols, &b.refs)
}

/// Whether some resolver's `prepare` reads symbols of this kind of every
/// file. All are: the symbol table holds every symbol, and the module trees
/// and export lists are built from them. [`same_for_prepare`] compares
/// every symbol in full either way; the match has no wildcard arm so that a
/// new kind is looked at here (story #410).
fn prepare_reads_symbol(k: atlas_core::SymbolKind) -> bool {
    use atlas_core::SymbolKind as K;
    match k {
        K::Function
        | K::Method
        | K::Class
        | K::Struct
        | K::Trait
        | K::Interface
        | K::Enum
        | K::Constant
        | K::Type => true,
    }
}

/// The inputs with every line number replaced by its rank among the
/// file's line numbers.
fn ranked(symbols: &[SymbolIn], refs: &FileRefs) -> (Vec<SymbolIn>, FileRefs) {
    let mut lines: Vec<u32> = Vec::new();
    lines.extend(symbols.iter().flat_map(|s| [s.start_line, s.end_line]));
    lines.extend(refs.imports.iter().map(|i| i.line));
    lines.extend(refs.refs.iter().map(|r| r.line));
    lines.extend(refs.bindings.iter().map(|b| b.line));
    lines.extend(refs.modules.iter().flat_map(|m| [m.line, m.end_line]));
    lines.sort_unstable();
    lines.dedup();
    let rank = |l: u32| lines.partition_point(|&x| x < l) as u32;
    let mut symbols = symbols.to_vec();
    for s in &mut symbols {
        s.start_line = rank(s.start_line);
        s.end_line = rank(s.end_line);
    }
    let mut refs = refs.clone();
    for i in &mut refs.imports {
        i.line = rank(i.line);
    }
    for r in &mut refs.refs {
        r.line = rank(r.line);
    }
    for b in &mut refs.bindings {
        b.line = rank(b.line);
    }
    for m in &mut refs.modules {
        m.line = rank(m.line);
        m.end_line = rank(m.end_line);
    }
    (symbols, refs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::{Import, ImportForm, ImportedName, NodeId, SymbolKind};

    fn held(lines: [u32; 4]) -> Held {
        let [fs, fe, imp, other] = lines;
        Held {
            symbols: vec![
                SymbolIn {
                    id: NodeId(1),
                    name: "f".into(),
                    qualified: "f".into(),
                    kind: SymbolKind::Function,
                    parent: None,
                    exported: true,
                    start_line: fs,
                    end_line: fe,
                },
                SymbolIn {
                    id: NodeId(2),
                    name: "g".into(),
                    qualified: "g".into(),
                    kind: SymbolKind::Function,
                    parent: None,
                    exported: true,
                    start_line: other,
                    end_line: other + 2,
                },
            ],
            refs: FileRefs {
                imports: vec![Import {
                    module: "crate::a".into(),
                    form: ImportForm::Named,
                    level: 0,
                    names: vec![ImportedName {
                        name: "x".into(),
                        alias: None,
                    }],
                    scope: None,
                    line: imp,
                }],
                ..FileRefs::default()
            },
            resolve: true,
            ..Held::default()
        }
    }

    #[test]
    fn lines_that_keep_their_order_match() {
        let a = held([3, 10, 1, 12]);
        // Lines added inside `f`'s body: everything below moves down.
        assert!(same_for_prepare(&a, &held([3, 25, 1, 27])));
        // Lines added above everything.
        assert!(same_for_prepare(&a, &held([8, 15, 6, 17])));
        // The import moves inside `f`: the order changes.
        assert!(!same_for_prepare(&a, &held([3, 10, 5, 12])));
        // `g` now starts where `f` ends: a tie that was not there.
        assert!(!same_for_prepare(&a, &held([3, 10, 1, 10])));
        // A name change.
        let mut b = held([3, 10, 1, 12]);
        b.symbols[1].name = "h".into();
        assert!(!same_for_prepare(&a, &b));
        // An import name change.
        let mut b = held([3, 10, 1, 12]);
        b.refs.imports[0].names[0].name = "y".into();
        assert!(!same_for_prepare(&a, &b));
        // A flag.
        let mut b = held([3, 10, 1, 12]);
        b.resolve = false;
        assert!(!same_for_prepare(&a, &b));
    }
}
