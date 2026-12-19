//! The resolver state kept between link updates (stories #410, #416).
//!
//! Building the symbol table and the language resolvers' prepared state
//! for every file is most of the cost of a link update on a large
//! repository (about 750 ms at 100,000 files). [`Kept`] holds them. They
//! own their data (story #416): a [`Repo`] built from the inputs of the
//! moment is bound to them for each batch of resolves. An update whose
//! files read the same to them ([`same_for_prepare`]) keeps them as they
//! are; one that changes what some files give them, with the file list as
//! it was, patches them ([`Kept::patch`]); anything else builds them again.

use std::sync::atomic::AtomicBool;

use atlas_core::{FileRefs, Result};
use atlas_resolve::core::{
    FileIdx, FileInput, FileMap, PreparedSet, Registry, Repo, StateSet, StateUpdate, SymbolIn,
    SymbolTable,
};

use crate::links::{FileRow, Held, Units};

/// The symbol table and the language resolvers' states.
pub(crate) struct Kept {
    table: SymbolTable,
    states: StateSet,
}

/// The repository view of `files` and `held` (parallel, sorted by path).
pub(crate) fn repo_of<'a, H: std::ops::Deref<Target = Held>>(
    files: &'a [FileRow],
    held: &'a [H],
    units: &'a Units,
) -> Result<Repo<'a>> {
    let inputs: Vec<FileInput<'a>> = files
        .iter()
        .zip(held)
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
    let repo = Repo::new(inputs, units.as_input())?;
    debug_assert!(repo.files().iter().zip(files).all(|(a, b)| a.file == b.id));
    Ok(repo)
}

/// [`repo_of`] from rows and inputs held by reference.
pub(crate) fn repo_of_refs<'a>(
    files: &[&'a FileRow],
    held: &[&'a Held],
    units: &'a Units,
) -> Result<Repo<'a>> {
    let inputs: Vec<FileInput<'a>> = files
        .iter()
        .zip(held)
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
    Repo::new(inputs, units.as_input())
}

impl Kept {
    /// Build the symbol table and the states of `registry` for `repo`.
    pub(crate) fn build(repo: &Repo, registry: &Registry, cancel: &AtomicBool) -> Result<Kept> {
        crate::cold::check(cancel)?;
        let table = SymbolTable::build(repo);
        crate::cold::check(cancel)?;
        Ok(Kept {
            table,
            states: registry.states(repo),
        })
    }

    /// The symbol table, and the resolvers of `registry` (the one the state
    /// was built with) bound to `repo`, which must hold the inputs the
    /// state was built from or last patched with.
    pub(crate) fn view<'a>(
        &'a self,
        registry: &'a Registry,
        repo: &'a Repo<'a>,
    ) -> (&'a SymbolTable, PreparedSet<'a>) {
        (&self.table, self.states.view(registry, repo))
    }

    /// Bring the table and the states up to date after the files `changed`
    /// changed from their inputs in `old` to those in `new` (same files,
    /// paths, languages and units).
    pub(crate) fn patch(
        &mut self,
        registry: &Registry,
        old: &Repo,
        new: &Repo,
        changed: &[FileIdx],
    ) -> StateUpdate {
        self.table.patch(old, new, changed);
        self.states.update(registry, old, new, changed)
    }

    /// [`Kept::patch`] across a change of the file list (story #418): the
    /// files `map` removes leave, those it adds come in, and the files
    /// `changed` (new indexes of files in both) changed.
    pub(crate) fn patch_files(
        &mut self,
        registry: &Registry,
        old: &Repo,
        new: &Repo,
        map: &FileMap,
        changed: &[FileIdx],
    ) -> StateUpdate {
        self.table.patch_files(old, new, map, changed);
        self.states.update_files(registry, old, new, map, changed)
    }

    /// Whether `other` holds the same table and states.
    pub(crate) fn same(&self, other: &Kept) -> bool {
        self.table.same(&other.table) && self.states.same(&other.states)
    }

    /// Heap bytes of the symbol table.
    pub(crate) fn table_bytes(&self) -> u64 {
        self.table.heap_bytes() as u64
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
/// import, a binding or a module span does not match, and the file is
/// patched in ([`Kept::patch`]) before the next resolve.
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
