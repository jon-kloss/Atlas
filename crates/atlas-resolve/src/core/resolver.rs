//! The trait each language resolver implements (SDD 18.3 step 2), what it
//! fills and returns, and the registry that picks one per language.

use std::any::Any;
use std::collections::{HashMap, HashSet};

use atlas_core::{Confidence, Lang, Reference};

use super::input::{FileIdx, FileInput, FileMap, Repo, SymRef};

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

    /// Build the per-run state as a [`LangState`], which borrows nothing
    /// from `repo` and so can be kept, and updated, between edits (story
    /// #416). `None` (the default) for a resolver that has only
    /// [`LangResolver::prepare`]: a [`StateSet`] then prepares it again for
    /// every view.
    fn state(&self, repo: &Repo) -> Option<Box<dyn LangState>> {
        let _ = repo;
        None
    }
}

/// A language resolver's per-run state that owns its data: symbols and
/// files are held by index ([`SymRef`], [`FileIdx`]), never borrowed, so it
/// answers for any [`Repo`] built from the inputs it was prepared from (or
/// last updated with). The methods are [`Prepared`]'s with that repository
/// passed in; [`StateSet::view`] pairs the two.
pub trait LangState: Send + Sync + Any {
    /// [`Prepared::resolve_imports`].
    fn resolve_imports(&self, repo: &Repo, file: &FileInput, out: &mut Bindings);

    /// [`Prepared::resolve_ref`].
    fn resolve_ref(
        &self,
        repo: &Repo,
        file: &FileInput,
        r: &Reference,
        bindings: &Bindings,
    ) -> Resolution;

    /// [`Prepared::value_receiver`].
    fn value_receiver(&self, repo: &Repo, file: &FileInput, r: &Reference) -> bool {
        let _ = (repo, file, r);
        false
    }

    /// [`Prepared::weak_name_match`].
    fn weak_name_match(&self, repo: &Repo, file: &FileInput, r: &Reference) -> bool {
        let _ = (repo, file, r);
        false
    }

    /// [`Prepared::weak_unit_match`].
    fn weak_unit_match(&self, repo: &Repo, r: &Reference, target: SymRef) -> bool {
        let _ = (repo, r, target);
        false
    }

    /// [`Prepared::sees`].
    fn sees(&self, repo: &Repo, file: FileIdx, def: FileIdx) -> bool {
        let _ = (repo, file, def);
        true
    }

    /// [`Prepared::fallback_target`].
    fn fallback_target(
        &self,
        repo: &Repo,
        file: &FileInput,
        r: &Reference,
        target: SymRef,
    ) -> bool {
        let _ = (repo, file, r, target);
        true
    }

    /// [`Prepared::call_form_target`].
    fn call_form_target(
        &self,
        repo: &Repo,
        file: &FileInput,
        r: &Reference,
        target: SymRef,
    ) -> bool {
        let _ = (repo, file, r, target);
        true
    }

    /// Whether the state reads anything of the files of language `lang`
    /// beyond their paths. A state that does not is kept as it is when only
    /// such files change ([`StateSet::update`]). By default true.
    fn reads(&self, lang: Lang) -> bool {
        let _ = lang;
        true
    }

    /// Bring the state up to date after the files `changed` (sorted, no
    /// repeats) changed from their inputs in `old` to those in `new`. The
    /// two repositories hold the same files, in the same order, with the
    /// same path, language and unit; only symbols, references and flags
    /// differ, and only at `changed`. Returns false when the state cannot
    /// be updated in place, and is then left in any state: the caller
    /// prepares it again. When true, the state must equal one prepared from
    /// `new` ([`LangState::same`]). By default false.
    fn update(&mut self, old: &Repo, new: &Repo, changed: &[FileIdx]) -> bool {
        let _ = (old, new, changed);
        false
    }

    /// [`LangState::update`] across a change of the file list (story
    /// #418): `map` says which files of `old` were removed, which of `new`
    /// were added, and where every other file moved (its index changes by
    /// the files added and removed before it; its path, language, unit and
    /// flags do not). Of the files in both, those at `changed` (new
    /// indexes, sorted, no repeats) changed their inputs, the rest did not.
    /// Every state holds something per file, so this is called whatever
    /// the languages involved. Returns false when the state cannot be
    /// updated exactly, and is then left in any state: the caller prepares
    /// it again. When true, the state must answer as one prepared from
    /// `new` ([`LangState::same`]). By default false.
    fn update_files(&mut self, old: &Repo, new: &Repo, map: &FileMap, changed: &[FileIdx]) -> bool {
        let _ = (old, new, map, changed);
        false
    }

    /// Whether `other`, a state of the same resolver, holds the same
    /// lookups: the check that an updated state equals a fresh one.
    fn same(&self, other: &dyn LangState) -> bool;

    /// `self`, for [`LangState::same`].
    fn as_any(&self) -> &dyn Any;
}

/// A [`LangState`] paired with the repository it answers for.
struct Bound<'a> {
    state: &'a dyn LangState,
    repo: &'a Repo<'a>,
}

impl Prepared for Bound<'_> {
    fn resolve_imports(&self, file: &FileInput, out: &mut Bindings) {
        self.state.resolve_imports(self.repo, file, out);
    }

    fn resolve_ref(&self, file: &FileInput, r: &Reference, bindings: &Bindings) -> Resolution {
        self.state.resolve_ref(self.repo, file, r, bindings)
    }

    fn value_receiver(&self, file: &FileInput, r: &Reference) -> bool {
        self.state.value_receiver(self.repo, file, r)
    }

    fn sees(&self, file: FileIdx, def: FileIdx) -> bool {
        self.state.sees(self.repo, file, def)
    }

    fn weak_name_match(&self, file: &FileInput, r: &Reference) -> bool {
        self.state.weak_name_match(self.repo, file, r)
    }

    fn weak_unit_match(&self, r: &Reference, target: SymRef) -> bool {
        self.state.weak_unit_match(self.repo, r, target)
    }

    fn fallback_target(&self, file: &FileInput, r: &Reference, target: SymRef) -> bool {
        self.state.fallback_target(self.repo, file, r, target)
    }

    fn call_form_target(&self, file: &FileInput, r: &Reference, target: SymRef) -> bool {
        self.state.call_form_target(self.repo, file, r, target)
    }
}

/// A [`LangState`] owned with the repository it answers for: what
/// [`LangResolver::prepare`] returns for a resolver built on states.
pub struct Owned<'a> {
    state: Box<dyn LangState>,
    repo: &'a Repo<'a>,
}

impl<'a> Owned<'a> {
    pub fn new(state: Box<dyn LangState>, repo: &'a Repo<'a>) -> Self {
        Owned { state, repo }
    }
}

impl Prepared for Owned<'_> {
    fn resolve_imports(&self, file: &FileInput, out: &mut Bindings) {
        self.state.resolve_imports(self.repo, file, out);
    }

    fn resolve_ref(&self, file: &FileInput, r: &Reference, bindings: &Bindings) -> Resolution {
        self.state.resolve_ref(self.repo, file, r, bindings)
    }

    fn value_receiver(&self, file: &FileInput, r: &Reference) -> bool {
        self.state.value_receiver(self.repo, file, r)
    }

    fn sees(&self, file: FileIdx, def: FileIdx) -> bool {
        self.state.sees(self.repo, file, def)
    }

    fn weak_name_match(&self, file: &FileInput, r: &Reference) -> bool {
        self.state.weak_name_match(self.repo, file, r)
    }

    fn weak_unit_match(&self, r: &Reference, target: SymRef) -> bool {
        self.state.weak_unit_match(self.repo, r, target)
    }

    fn fallback_target(&self, file: &FileInput, r: &Reference, target: SymRef) -> bool {
        self.state.fallback_target(self.repo, file, r, target)
    }

    fn call_form_target(&self, file: &FileInput, r: &Reference, target: SymRef) -> bool {
        self.state.call_form_target(self.repo, file, r, target)
    }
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

    /// Whether a unique match by name alone for `r` is only Possible: the
    /// name most likely means a definition outside the repository (Rust: a
    /// call on a value of unknown type named like a std method, `x.len()`,
    /// bug #537). By default false.
    fn weak_name_match(&self, file: &FileInput, r: &Reference) -> bool {
        let _ = (file, r);
        false
    }

    /// Whether a unique name visible only through membership in the same
    /// unit is Possible. Same-file and import matches skip this check.
    fn weak_unit_match(&self, r: &Reference, target: SymRef) -> bool {
        let _ = (r, target);
        false
    }

    /// Whether code in `file` can see the definitions of `def`, a file of
    /// the same unit, without importing it: the unique-name and candidates
    /// steps match a definition of the unit only when this is true (Rust:
    /// an integration test cannot see a binary crate of its package, bug
    /// #496). By default true.
    fn sees(&self, file: FileIdx, def: FileIdx) -> bool {
        let _ = (file, def);
        true
    }

    /// Whether `target`, a definition named like `r`, may answer `r` in the
    /// unique-name and candidates steps. Asked of the target's language,
    /// which rules out definitions its scoping never lets any reference
    /// reach by name; `file` is the referencing file, of any language. By
    /// default true.
    fn fallback_target(&self, file: &FileInput, r: &Reference, target: SymRef) -> bool {
        let _ = (file, r, target);
        true
    }

    /// Whether the form of `r` as written lets it reach `target`, a
    /// definition named like it, at all (bug #537: in Rust `x.f()` is a
    /// method call, which a free function never answers). Asked of the
    /// referencing file's language in the unique-name and candidates steps;
    /// unlike [`Prepared::fallback_target`], a definition this rejects is
    /// not counted. By default true.
    fn call_form_target(&self, file: &FileInput, r: &Reference, target: SymRef) -> bool {
        let _ = (file, r, target);
        true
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

    /// The resolvers in use, each with the languages it claims (a language
    /// claimed by an earlier resolver is left out).
    fn claims(&self) -> Vec<(usize, Vec<Lang>)> {
        let mut seen: Vec<Lang> = Vec::new();
        let mut out = Vec::new();
        for (i, r) in self.resolvers.iter().enumerate() {
            let langs: Vec<Lang> = r
                .lang()
                .iter()
                .copied()
                .filter(|l| !seen.contains(l))
                .collect();
            if langs.is_empty() {
                continue;
            }
            seen.extend(&langs);
            out.push((i, langs));
        }
        out
    }

    /// Run every resolver's [`LangResolver::prepare`] for `repo`.
    pub fn prepare<'a>(&self, repo: &'a Repo<'a>) -> PreparedSet<'a> {
        let mut by_lang = Vec::new();
        let mut prepared = Vec::new();
        for (i, langs) in self.claims() {
            let idx = prepared.len();
            prepared.push(self.resolvers[i].prepare(repo));
            by_lang.extend(langs.into_iter().map(|l| (l, idx)));
        }
        PreparedSet { by_lang, prepared }
    }

    /// Every resolver's [`LangResolver::state`] for `repo`, to keep between
    /// edits ([`StateSet`]).
    pub fn states(&self, repo: &Repo) -> StateSet {
        let mut by_lang = Vec::new();
        let mut slots = Vec::new();
        for (i, langs) in self.claims() {
            let idx = slots.len();
            slots.push(Slot {
                resolver: i,
                state: self.resolvers[i].state(repo),
            });
            by_lang.extend(langs.into_iter().map(|l| (l, idx)));
        }
        StateSet { by_lang, slots }
    }
}

/// One resolver's kept state, or `None` for a resolver without
/// [`LangResolver::state`].
struct Slot {
    resolver: usize,
    state: Option<Box<dyn LangState>>,
}

/// The [`LangState`]s of a [`Registry`], kept between edits (story #416).
pub struct StateSet {
    by_lang: Vec<(Lang, usize)>,
    slots: Vec<Slot>,
}

/// What [`StateSet::update`] did, per resolver state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateUpdate {
    /// States none of the changed files' languages feed.
    pub kept: u32,
    /// States updated in place.
    pub updated: u32,
    /// States prepared again.
    pub rebuilt: u32,
    /// The first language of each state updated in place, and of each
    /// prepared again (story #418: the split per language).
    pub updated_langs: Vec<Lang>,
    pub rebuilt_langs: Vec<Lang>,
}

impl StateSet {
    /// The resolvers of `registry` (the one the set was made with) bound to
    /// `repo`, which must hold the inputs the states were prepared from or
    /// last updated with. A resolver without a state is prepared here.
    pub fn view<'a>(&'a self, registry: &'a Registry, repo: &'a Repo<'a>) -> PreparedSet<'a> {
        let prepared = self
            .slots
            .iter()
            .map(|s| -> Box<dyn Prepared + 'a> {
                match &s.state {
                    Some(state) => Box::new(Bound {
                        state: state.as_ref(),
                        repo,
                    }),
                    None => registry.resolvers[s.resolver].prepare(repo),
                }
            })
            .collect();
        PreparedSet {
            by_lang: self.by_lang.clone(),
            prepared,
        }
    }

    /// Bring every state up to date after the files `changed` changed from
    /// their inputs in `old` to those in `new` (see [`LangState::update`]
    /// for what may differ). A state that reads none of the changed files'
    /// languages is kept; one that cannot update in place is prepared
    /// again from `new` with `registry`.
    pub fn update(
        &mut self,
        registry: &Registry,
        old: &Repo,
        new: &Repo,
        changed: &[FileIdx],
    ) -> StateUpdate {
        let mut out = StateUpdate::default();
        let langs: Vec<Lang> = changed
            .iter()
            .flat_map(|&i| [old.file(i).lang, new.file(i).lang])
            .collect();
        let first: Vec<Option<Lang>> = (0..self.slots.len()).map(|i| self.first_lang(i)).collect();
        for (i, s) in self.slots.iter_mut().enumerate() {
            let Some(state) = &mut s.state else {
                continue;
            };
            if !langs.iter().any(|&l| state.reads(l)) {
                out.kept += 1;
            } else if state.update(old, new, changed) {
                out.updated += 1;
                out.updated_langs.extend(first[i]);
            } else {
                s.state = registry.resolvers[s.resolver].state(new);
                out.rebuilt += 1;
                out.rebuilt_langs.extend(first[i]);
            }
        }
        out
    }

    /// [`StateSet::update`] across a change of the file list (see
    /// [`LangState::update_files`]). With no file added or removed, the
    /// same as [`StateSet::update`]. Otherwise every state is updated or
    /// prepared again: none is kept as it is, since each holds something
    /// per file.
    pub fn update_files(
        &mut self,
        registry: &Registry,
        old: &Repo,
        new: &Repo,
        map: &FileMap,
        changed: &[FileIdx],
    ) -> StateUpdate {
        if map.is_identity() {
            return self.update(registry, old, new, changed);
        }
        let mut out = StateUpdate::default();
        let first: Vec<Option<Lang>> = (0..self.slots.len()).map(|i| self.first_lang(i)).collect();
        for (i, s) in self.slots.iter_mut().enumerate() {
            let Some(state) = &mut s.state else {
                continue;
            };
            if state.update_files(old, new, map, changed) {
                out.updated += 1;
                out.updated_langs.extend(first[i]);
            } else {
                s.state = registry.resolvers[s.resolver].state(new);
                out.rebuilt += 1;
                out.rebuilt_langs.extend(first[i]);
            }
        }
        out
    }

    /// The first language state `i` was registered for.
    fn first_lang(&self, i: usize) -> Option<Lang> {
        self.by_lang.iter().find(|(_, s)| *s == i).map(|(l, _)| *l)
    }

    /// Whether every state equals `other`'s ([`LangState::same`]), `other`
    /// made with the same registry.
    pub fn same(&self, other: &StateSet) -> bool {
        self.by_lang == other.by_lang
            && self.slots.len() == other.slots.len()
            && self
                .slots
                .iter()
                .zip(&other.slots)
                .all(|(a, b)| match (&a.state, &b.state) {
                    (Some(x), Some(y)) => x.same(y.as_ref()),
                    (None, None) => true,
                    _ => false,
                })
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
