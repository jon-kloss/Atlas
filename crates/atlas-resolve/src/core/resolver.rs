//! The trait each language resolver implements (SDD 18.3 step 2), what it
//! fills and returns, and the registry that picks one per language.

use std::collections::{HashMap, HashSet};

use atlas_core::{Confidence, Lang, Reference};

use super::input::{FileIdx, FileInput, Repo, SymRef};

/// What a reference or binding points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Target {
    /// A symbol of some file.
    Symbol(SymRef),
    /// A file as a whole (a module used as a namespace).
    File(FileIdx),
}

/// A language resolver's answer for one reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// Followed imports and scopes to one definition: Resolved.
    One(Target),
    /// Not decided: the core tries the next step (same-file scope, unique
    /// name, candidates).
    None,
    /// Several possible definitions: each is recorded at Possible, within
    /// the candidate cap.
    Many(Vec<Target>),
    /// A call through a trait or interface: the first is the interface
    /// method, Resolved; each of the rest an implementation, Possible.
    /// Over the candidate cap the implementations are dropped and the
    /// interface method is kept.
    Dispatch(Target, Vec<Target>),
    /// The name leads out of the repository (a package, the standard
    /// library, a builtin): no edge, the fallbacks are skipped, and the
    /// reference is counted as outside.
    Outside,
}

/// What one name in a file is bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Binding {
    Symbol(SymRef),
    /// A file used as a namespace (`import * as ns`, `import os.path`).
    File(FileIdx),
    /// Bound by an import the resolver could not follow, or to something
    /// outside the repository.
    Unknown,
}

/// The names visible in one file and what they point at, and the files it
/// imports. Filled by [`Prepared::resolve_imports`], read by
/// [`Prepared::resolve_ref`] and by the unique-name step, which only looks
/// at definitions in this file, its unit and the files imported here.
#[derive(Clone, Debug, Default)]
pub struct Bindings {
    names: HashMap<String, Vec<Binding>>,
    visible: HashSet<FileIdx>,
    /// (target file, line, confidence) per import edge.
    pub(crate) imports: Vec<(FileIdx, u32, Confidence)>,
    pub(crate) outside: u64,
    pub(crate) unresolved: u64,
    pub(crate) assets: u64,
}

impl Bindings {
    /// Bind `name` to `b`. A name bound twice keeps both, in call order.
    pub fn bind(&mut self, name: &str, b: Binding) {
        match self.names.get_mut(name) {
            Some(v) => {
                if !v.contains(&b) {
                    v.push(b);
                }
            }
            None => {
                self.names.insert(name.to_owned(), vec![b]);
            }
        }
    }

    /// What `name` is bound to, in bind order; empty when unbound.
    pub fn get(&self, name: &str) -> &[Binding] {
        self.names.get(name).map_or(&[], Vec::as_slice)
    }

    /// Record that the import on `line` reaches `file`: one `Imports` edge
    /// from this file to it (Resolved), and its definitions become visible
    /// to the unique-name step.
    pub fn import_file(&mut self, file: FileIdx, line: u32) {
        self.import_file_as(file, line, Confidence::Resolved);
    }

    /// [`Bindings::import_file`] at confidence `c` (a module inferred from a
    /// path rather than declared where it can be read is Likely).
    pub fn import_file_as(&mut self, file: FileIdx, line: u32, c: Confidence) {
        self.imports.push((file, line, c));
        self.visible.insert(file);
    }

    /// Make `file`'s definitions visible to the unique-name step without an
    /// edge (a file reached through a re-export).
    pub fn see_file(&mut self, file: FileIdx) {
        self.visible.insert(file);
    }

    /// Whether `file` was imported or seen.
    pub fn is_visible(&self, file: FileIdx) -> bool {
        self.visible.contains(&file)
    }

    /// Count one import that leaves the repository (no node, no edge;
    /// open question Q9).
    pub fn import_outside(&mut self) {
        self.outside += 1;
    }

    /// Count one import the resolver could not follow.
    pub fn import_unresolved(&mut self) {
        self.unresolved += 1;
    }

    /// Count one import of an asset (a stylesheet, an image): no edge.
    pub fn import_asset(&mut self) {
        self.assets += 1;
    }
}

/// A language resolver. Registered once; [`LangResolver::prepare`] runs
/// once per run, before any file is resolved, and may build whatever
/// lookups it needs from the whole repository (module trees, path maps).
pub trait LangResolver: Sync {
    /// The languages this resolver handles.
    fn lang(&self) -> &[Lang];

    /// Build the per-run state.
    fn prepare<'a>(&self, repo: &'a Repo<'a>) -> Box<dyn Prepared + 'a>;
}

/// A language resolver's per-run state. Called from several threads at
/// once, one file per call; answers must depend only on the inputs. It is
/// `Send` so a caller can keep it between updates (story #410).
pub trait Prepared: Sync + Send {
    /// Fill `out` from `file`'s imports and own definitions. Each import
    /// that reaches a repository file calls [`Bindings::import_file`]; one
    /// that leaves the repository calls [`Bindings::import_outside`].
    fn resolve_imports(&self, file: &FileInput, out: &mut Bindings);

    /// Resolve one reference of `file`, given the file's bindings.
    fn resolve_ref(&self, file: &FileInput, r: &Reference, bindings: &Bindings) -> Resolution;

    /// Whether `r` is a call on a value (not a path, not `self`) that
    /// [`Prepared::resolve_ref`] could not type. Such a call matching
    /// only a method of the type it sits in is Possible, not Likely. By
    /// default false.
    fn value_receiver(&self, file: &FileInput, r: &Reference) -> bool {
        let _ = (file, r);
        false
    }
}

/// The language resolvers of a run. With none registered (the baseline),
/// only the language-neutral steps run.
#[derive(Default)]
pub struct Registry {
    resolvers: Vec<Box<dyn LangResolver>>,
}

impl Registry {
    /// No language resolver: the baseline.
    pub fn baseline() -> Self {
        Registry::default()
    }

    /// Add a resolver. For a language already claimed by an earlier
    /// resolver, the earlier one stays in use.
    pub fn register(&mut self, r: Box<dyn LangResolver>) -> &mut Self {
        self.resolvers.push(r);
        self
    }

    /// Run every resolver's [`LangResolver::prepare`] for `repo`.
    pub fn prepare<'a>(&self, repo: &'a Repo<'a>) -> PreparedSet<'a> {
        let mut by_lang = Vec::new();
        let mut prepared = Vec::new();
        for r in &self.resolvers {
            let langs: Vec<Lang> = r
                .lang()
                .iter()
                .copied()
                .filter(|l| !by_lang.iter().any(|(x, _)| x == l))
                .collect();
            if langs.is_empty() {
                continue;
            }
            let idx = prepared.len();
            prepared.push(r.prepare(repo));
            by_lang.extend(langs.into_iter().map(|l| (l, idx)));
        }
        PreparedSet { by_lang, prepared }
    }
}

/// The prepared resolvers of one run, by language.
pub struct PreparedSet<'a> {
    by_lang: Vec<(Lang, usize)>,
    prepared: Vec<Box<dyn Prepared + 'a>>,
}

impl<'a> PreparedSet<'a> {
    /// No resolver for any language.
    pub fn empty() -> Self {
        PreparedSet {
            by_lang: Vec::new(),
            prepared: Vec::new(),
        }
    }

    /// The resolver for `lang`, if one is registered.
    pub fn for_lang(&self, lang: Lang) -> Option<&(dyn Prepared + 'a)> {
        self.by_lang
            .iter()
            .find(|(l, _)| *l == lang)
            .map(|&(_, i)| self.prepared[i].as_ref())
    }
}
