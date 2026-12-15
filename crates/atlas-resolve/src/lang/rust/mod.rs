//! The Rust resolver (SDD 18.3 step 2: "Rust module trees and `use`
//! paths").
//!
//! - Crates come from `Cargo.toml` texts ([`crate::lang::Manifests`]):
//!   package name, `[lib]`, `[[bin]]`, `[[test]]`, `[[example]]`,
//!   `[[bench]]`, `build`, the automatic targets, and dependencies on other
//!   workspace packages by `path` or `workspace = true` (renames through the
//!   table key). A package whose manifest was not given sees every
//!   workspace library under its unit name.
//! - Each crate root starts a module tree: `mod a;` is `a.rs` or
//!   `a/mod.rs` beside the root or `mod.rs`, else in the folder named after
//!   the file. Inline `mod a { ... }` blocks are found from the qualified
//!   names of their items. A Rust file under the library's `src` that no
//!   visible `mod` reaches (one declared inside a macro such as tokio's
//!   `cfg_rt!`) gets a module inferred from its path, and a Likely
//!   `Imports` edge at line 1 from the nearest enclosing module's file.
//! - Each `mod a;` gives an `Imports` edge to the module's file (open
//!   question Q9). A `use` leaf is followed through `use` and `pub use`
//!   chains and globs to its definitions: one `Imports` edge per distinct
//!   file. A path into a crate outside the workspace is counted outside.
//! - A call or type use with a path qualifier resolves the qualifier, then
//!   the name in it: a module's item, or a type's associated item (a member
//!   in its file, else a method of an `impl` elsewhere in its unit; an enum
//!   variant resolves to the enum). With no qualifier: a name the file
//!   defines is left to the core's same-file step; else `use` leaves
//!   (function-level first), the module's items, then globs.
//! - Calls on values (`x.f()`, `self.cache.get()`) go through the receiver
//!   step ([`crate::core::receiver`]) with the types the parser recorded:
//!   a type path resolves like a type use at the binding; a type's methods
//!   are its associated functions (as for a path); its supertypes are the
//!   traits it implements and a trait's supertraits, from `Inherit`
//!   references. A one-segment qualifier (`x`) is taken for a receiver
//!   when the call's function binds that name, since `x.f()` and `x::f()`
//!   arrive alike. When the receiver step gives up, the reference goes on
//!   as before: paths, then the fallbacks.
//! - Chained calls (`b.max_depth(..).follow_links(..)`, `x.get()?.run()`,
//!   `Foo::new().run()`) go through the chain step
//!   ([`crate::core::receiver::resolve_chain`]): the link before resolves
//!   as a call of its own, and its declared return type, as the parser
//!   recorded it (`Self` and `&mut Self` are the `impl` type; after `?`,
//!   `T` of `Result<T, _>` or `Option<T>`), resolves like a type use in
//!   the function's file. A link that is a free function this file defines
//!   (left to the core's same-file step) or `Self::f()` is not followed.
//! - A call on a value (`x.f()` with `x` bound in the function, a field
//!   path, a chain) is a value receiver for the core's unique-name step
//!   ([`Prepared::value_receiver`]); `self.f()` is not.
//! - Not handled: `#[path]`, `include!`, items declared inside macros,
//!   `extern crate self`, `use` of enum variants by glob, and traits outside
//!   the workspace. Calls and types in macro arguments arrive as references
//!   like any other (the parser reads them as written). Two `cfg` variants
//!   of one item are one definition (the first by ordinal).
//! - Inline modules are not symbols and have no span: code outside any
//!   symbol (a `use`, an `impl` header) is placed in the inline module of
//!   the next top-level item after it.

mod crates;
mod tree;

use std::collections::HashMap;
use std::sync::Arc;

use atlas_core::{
    BindingKind, Confidence, ImportForm, Lang, RefKind, Reference, SymbolKind, TypeBinding,
};

use super::Manifests;
use crate::core::receiver::{Bound, binding_at, receiver_path};
use crate::core::{
    Binding, Bindings, FileIdx, FileInput, FileMap, LangResolver, LangState, Owned, Prepared,
    ReceiverHooks, Repo, Resolution, SymRef, Target, TypeGraph, resolve_chain, resolve_receiver,
};
use tree::{Def, ModId, Tree};

/// The Rust resolver. Holds the manifest texts of the run.
pub struct RustResolver {
    manifests: Arc<Manifests>,
}

impl RustResolver {
    pub fn new(manifests: Arc<Manifests>) -> Self {
        RustResolver { manifests }
    }
}

impl LangResolver for RustResolver {
    fn lang(&self) -> &[Lang] {
        &[Lang::Rust]
    }

    fn prepare<'a>(&self, repo: &'a Repo<'a>) -> Box<dyn Prepared + 'a> {
        Box::new(Owned::new(
            Box::new(RustState::new(repo, &self.manifests)),
            repo,
        ))
    }

    fn state(&self, repo: &Repo) -> Option<Box<dyn LangState>> {
        Some(Box::new(RustState::new(repo, &self.manifests)))
    }
}

/// What the Rust resolver found in a repository, for reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RustSurvey {
    pub packages: usize,
    pub crates: usize,
    pub modules: usize,
    /// Rust files with a module in some crate.
    pub files_in_tree: usize,
    /// Files whose module was inferred from the path (no visible `mod`).
    pub inferred_files: usize,
    /// Rust files in no crate's tree, given a module with no parent in
    /// their package (a `#[path]` module, a file no target reaches).
    pub detached_files: usize,
    /// Rust files outside every package.
    pub files_outside_tree: usize,
}

/// Survey the crates and module trees of `repo`.
pub fn survey(repo: &Repo, manifests: &Manifests) -> RustSurvey {
    let p = RustState::new(repo, manifests);
    let t = &p.tree;
    let rust = repo.files().iter().filter(|f| f.lang == Lang::Rust).count();
    let in_tree = t.file_mods.iter().filter(|m| !m.is_empty()).count();
    RustSurvey {
        packages: t.crates.packages.len(),
        crates: t.crates.crates.len(),
        modules: t.modules.len(),
        files_in_tree: in_tree - t.detached_files,
        inferred_files: t.inferred_files,
        detached_files: t.detached_files,
        files_outside_tree: rust - in_tree,
    }
}

/// The Rust resolver's state for one run: owned, so it is kept between
/// edits (story #416).
#[derive(Debug, PartialEq)]
pub(crate) struct RustState {
    tree: Tree,
    /// Traits each type implements, supertraits, and field types.
    graph: TypeGraph,
    /// Each function's declared return type binding, by index in its
    /// file's bindings: `[Return, ReturnTry]`.
    returns: HashMap<SymRef, [Option<u32>; 2]>,
}

/// [`RustState`] bound to the repository it answers for.
struct RustPrepared<'a> {
    repo: &'a Repo<'a>,
    st: &'a RustState,
}

impl std::ops::Deref for RustPrepared<'_> {
    type Target = RustState;

    fn deref(&self) -> &RustState {
        self.st
    }
}

/// Names of the standard prelude and primitive types: outside when nothing
/// in scope defines them.
pub(crate) fn is_prelude(name: &str) -> bool {
    matches!(
        name,
        "Option"
            | "Some"
            | "None"
            | "Result"
            | "Ok"
            | "Err"
            | "Vec"
            | "String"
            | "Box"
            | "ToString"
            | "ToOwned"
            | "Clone"
            | "Copy"
            | "Send"
            | "Sync"
            | "Sized"
            | "Unpin"
            | "Drop"
            | "Fn"
            | "FnMut"
            | "FnOnce"
            | "Iterator"
            | "IntoIterator"
            | "Extend"
            | "FromIterator"
            | "DoubleEndedIterator"
            | "ExactSizeIterator"
            | "Default"
            | "Eq"
            | "PartialEq"
            | "Ord"
            | "PartialOrd"
            | "AsRef"
            | "AsMut"
            | "Into"
            | "From"
            | "TryFrom"
            | "TryInto"
            | "drop"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "f32"
            | "f64"
            | "bool"
            | "char"
            | "str"
    )
}

/// Methods of the standard library that a call on a value of unknown type
/// most likely means (bug #537): a workspace method of the same name found
/// by name alone is then Possible, not Likely. Chosen as the methods of the
/// traits of the Rust prelude (`Clone`, `ToOwned`, `ToString`, `Into`,
/// `From`, `TryInto`, `AsRef`, `AsMut`, `Iterator`, `IntoIterator`,
/// `DoubleEndedIterator`, `Extend`, `Default`, `PartialEq`, `PartialOrd`,
/// `Ord`) with `Deref`, `Borrow`, `Hash`, `Display` and `Debug`, `Future`
/// and `Read`, `Write` and `Seek`, and the common inherent methods of
/// `Option`, `Result`, `Vec`, slices, `str`, `String`, the maps and sets,
/// `Cell` and `RefCell`, `Rc` and `Arc`, `Pin`, `Mutex` and `Waker`.
/// Standard library names only, never a project's.
pub(crate) fn is_std_method(name: &str) -> bool {
    matches!(
        name,
        // Prelude and common std traits.
        "clone" | "clone_from" | "to_owned" | "to_string" | "into" | "from" | "try_into"
            | "try_from" | "as_ref" | "as_mut" | "borrow" | "borrow_mut" | "deref"
            | "deref_mut" | "default" | "eq" | "ne" | "cmp" | "partial_cmp" | "max" | "min"
            | "clamp" | "hash" | "fmt" | "poll" | "read" | "read_exact" | "read_to_end"
            | "read_to_string" | "write" | "write_all" | "flush" | "seek"
            // Iterator, IntoIterator, DoubleEndedIterator, Extend.
            | "next" | "next_back" | "into_iter" | "extend" | "count" | "last" | "nth"
            | "map" | "filter" | "filter_map" | "flat_map" | "flatten" | "collect" | "fold"
            | "for_each" | "any" | "all" | "find" | "find_map" | "position" | "enumerate"
            | "zip" | "chain" | "rev" | "skip" | "skip_while" | "take" | "take_while"
            | "step_by" | "peekable" | "sum" | "product" | "cloned" | "copied" | "inspect"
            | "by_ref" | "max_by_key" | "min_by_key" | "unzip" | "partition"
            // Option and Result.
            | "is_some" | "is_none" | "is_ok" | "is_err" | "ok" | "err" | "unwrap"
            | "expect" | "unwrap_or" | "unwrap_or_else" | "unwrap_or_default" | "map_err"
            | "and_then" | "or_else" | "ok_or" | "ok_or_else" | "as_deref" | "as_deref_mut"
            | "replace" | "get_or_insert_with"
            // Vec, slices, str, String.
            | "len" | "is_empty" | "iter" | "iter_mut" | "get" | "get_mut" | "first"
            | "last_mut" | "first_mut" | "push" | "pop" | "insert" | "remove" | "clear"
            | "truncate" | "resize" | "reserve" | "capacity" | "with_capacity" | "drain"
            | "retain" | "append" | "contains" | "sort" | "sort_by" | "sort_by_key"
            | "sort_unstable" | "dedup" | "split" | "split_at" | "join" | "concat"
            | "starts_with" | "ends_with" | "trim" | "lines" | "chars" | "bytes" | "as_str"
            | "as_bytes" | "as_slice" | "as_mut_slice" | "to_vec" | "copy_from_slice"
            | "fill" | "swap" | "parse" | "push_str" | "split_off" | "windows" | "chunks"
            // Maps and sets.
            | "entry" | "keys" | "values" | "values_mut" | "contains_key" | "or_insert"
            | "or_insert_with" | "or_default"
            // Cell, RefCell, Rc, Arc, Pin, Mutex, Waker.
            | "set" | "lock" | "try_lock" | "as_ptr" | "into_inner" | "get_ref"
            | "get_pin_mut" | "wake" | "wake_by_ref"
    )
}

/// Whether symbol kind `k` can be the target of reference kind `r`. Calls
/// also reach structs and enums (tuple struct and variant constructors).
fn fits(r: RefKind, k: SymbolKind) -> bool {
    use SymbolKind as S;
    match r {
        RefKind::Call => matches!(k, S::Function | S::Method | S::Class | S::Struct | S::Enum),
        RefKind::TypeUse => matches!(
            k,
            S::Class | S::Struct | S::Trait | S::Interface | S::Enum | S::Type
        ),
        RefKind::Inherit => matches!(k, S::Class | S::Trait | S::Interface),
    }
}

/// `q` without turbofish generic arguments (`Vec::<u8>` is `Vec`).
fn strip_generics(q: &str) -> String {
    let mut out = String::with_capacity(q.len());
    let mut depth = 0u32;
    let mut prev = ' ';
    for c in q.chars() {
        let arrow = prev == '-';
        prev = c;
        match c {
            '<' => depth += 1,
            '>' if depth > 0 && !arrow => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    while let Some(s) = out.strip_suffix("::") {
        out.truncate(s.len());
    }
    out.replace("::::", "::")
}

/// A qualifier that is a path (`a::b`, `Foo`), not an expression.
fn is_path(q: &str) -> bool {
    q.split("::").all(|s| tree::is_ident(s) || s.is_empty())
}

impl RustState {
    fn new(repo: &Repo, manifests: &Manifests) -> Self {
        let crates = crates::discover(repo, manifests);
        let mut st = RustState {
            tree: Tree::build(repo, crates),
            graph: TypeGraph::default(),
            returns: HashMap::new(),
        };
        // Built with no type graph and no return types, as before.
        st.graph = RustPrepared { repo, st: &st }.type_graph();
        st.returns = Self::returns(repo);
        st
    }

    /// The `Return` and `ReturnTry` bindings of every Rust function, by
    /// function. Two for one function (a parse oddity) keep the first.
    fn returns(repo: &Repo) -> HashMap<SymRef, [Option<u32>; 2]> {
        let mut out = HashMap::new();
        for (fi, f) in repo.files().iter().enumerate() {
            Self::file_returns(fi as FileIdx, f, &mut out);
        }
        out
    }

    /// [`RustState::returns`] of one file.
    fn file_returns(fi: FileIdx, f: &FileInput, out: &mut HashMap<SymRef, [Option<u32>; 2]>) {
        if f.lang != Lang::Rust {
            return;
        }
        for (bi, b) in f.refs.bindings.iter().enumerate() {
            let slot = match b.kind {
                BindingKind::Return => 0,
                BindingKind::ReturnTry => 1,
                _ => continue,
            };
            let Some(sym) = b.scope.filter(|&s| (s as usize) < f.symbols.len()) else {
                continue;
            };
            let e = out.entry(SymRef { file: fi, sym }).or_default();
            e[slot].get_or_insert(bi as u32);
        }
    }
}

impl LangState for RustState {
    fn resolve_imports(&self, repo: &Repo, file: &FileInput, out: &mut Bindings) {
        RustPrepared { repo, st: self }.resolve_imports(file, out);
    }

    fn resolve_ref(
        &self,
        repo: &Repo,
        file: &FileInput,
        r: &Reference,
        bindings: &Bindings,
    ) -> Resolution {
        RustPrepared { repo, st: self }.resolve_ref(file, r, bindings)
    }

    fn value_receiver(&self, repo: &Repo, file: &FileInput, r: &Reference) -> bool {
        RustPrepared { repo, st: self }.value_receiver(file, r)
    }

    fn sees(&self, _repo: &Repo, file: FileIdx, def: FileIdx) -> bool {
        self.tree.sees(file, def)
    }

    fn weak_name_match(&self, repo: &Repo, file: &FileInput, r: &Reference) -> bool {
        RustPrepared { repo, st: self }.weak_name_match(file, r)
    }

    fn call_form_target(
        &self,
        repo: &Repo,
        file: &FileInput,
        r: &Reference,
        target: SymRef,
    ) -> bool {
        RustPrepared { repo, st: self }.call_form_target(file, r, target)
    }

    /// Only Rust files: the crates come from manifests and paths, the
    /// trees, impls, type graph and returns from Rust files.
    fn reads(&self, lang: Lang) -> bool {
        lang == Lang::Rust
    }

    /// The crates are kept (manifests and paths do not change here); each
    /// changed file's part of the module tree is replayed when its place in
    /// the tree is the same ([`Tree::patch_file`]), else nothing is updated;
    /// the impls index and the return types are patched per file; the type
    /// graph, which resolves supertypes and field types through the trees,
    /// is built again.
    fn update(&mut self, old: &Repo, new: &Repo, changed: &[FileIdx]) -> bool {
        let rust: Vec<FileIdx> = changed
            .iter()
            .copied()
            .filter(|&f| old.file(f).lang == Lang::Rust || new.file(f).lang == Lang::Rust)
            .collect();
        for &f in &rust {
            if old.file(f).lang != new.file(f).lang || !self.tree.patch_file(old, new, f) {
                return false;
            }
        }
        self.tree.patch_impls(old, new, &rust);
        for &f in &rust {
            for b in &old.file(f).refs.bindings {
                if let Some(sym) = b.scope {
                    self.returns.remove(&SymRef { file: f, sym });
                }
            }
            Self::file_returns(f, new.file(f), &mut self.returns);
        }
        // As in `new`: the graph is built with no graph and no returns.
        let returns = std::mem::take(&mut self.returns);
        self.graph = TypeGraph::default();
        self.graph = RustPrepared {
            repo: new,
            st: self,
        }
        .type_graph();
        self.returns = returns;
        true
    }

    /// Files taken out of the tree, every index moved, changed files
    /// replayed, added files put in (see [`Tree::remove_file`],
    /// [`Tree::patch_moved`], [`Tree::add_file`]), when no file that comes
    /// or goes can change the crates ([`crates::Crates::may_root`]); the
    /// impls index and return types patched, the type graph built again.
    fn update_files(&mut self, old: &Repo, new: &Repo, map: &FileMap, changed: &[FileIdx]) -> bool {
        let rust = |r: &Repo, f: FileIdx| r.file(f).lang == Lang::Rust;
        let removed: Vec<FileIdx> = map.removed().filter(|&o| rust(old, o)).collect();
        let added: Vec<FileIdx> = map.added().filter(|&a| rust(new, a)).collect();
        let may_root = |r: &Repo, f: FileIdx| {
            crates::text(r.file(f).path).is_none_or(|p| self.tree.crates.may_root(p))
        };
        // Every file that comes or goes, whatever its language: a target
        // path may name any file (`build = "build.rs.in"`).
        if map.removed().any(|o| may_root(old, o))
            || map.added().any(|a| may_root(new, a))
            || self.tree.too_many_dead()
        {
            return false;
        }
        for &o in &removed {
            if !self.tree.remove_file(old, new, o) {
                return false;
            }
        }
        if !self.tree.moved(new, map) {
            return false;
        }
        let mut changed_rust = Vec::new();
        for &f in changed {
            let Some(o) = map.old_of(f) else { continue };
            match (rust(old, o), rust(new, f)) {
                (false, false) => {}
                (true, true) => changed_rust.push(f),
                _ => return false,
            }
        }
        for &f in &changed_rust {
            let o = map.old_of(f).expect("in both");
            if !self.tree.patch_moved(old.file(o), new, f, &added) {
                return false;
            }
        }
        for &a in &added {
            // Declared by a file added before it in this change.
            if !self.tree.file_mods[a as usize].is_empty() {
                return false;
            }
            if !self.tree.add_file(new, a) {
                return false;
            }
        }
        // `moved` dropped the removed files' entries; only Rust files have
        // any.
        self.tree.patch_impls_moved(old, new, map, &changed_rust);
        let returns = std::mem::take(&mut self.returns);
        self.returns = returns
            .into_iter()
            .filter_map(|(k, v)| {
                let file = map.new_of(k.file)?;
                (changed_rust.binary_search(&file).is_err()).then_some((SymRef { file, ..k }, v))
            })
            .collect();
        for f in changed_rust.iter().copied().chain(added.iter().copied()) {
            Self::file_returns(f, new.file(f), &mut self.returns);
        }
        let returns = std::mem::take(&mut self.returns);
        self.graph = TypeGraph::default();
        self.graph = RustPrepared {
            repo: new,
            st: self,
        }
        .type_graph();
        self.returns = returns;
        true
    }

    fn same(&self, other: &dyn LangState) -> bool {
        other.as_any().downcast_ref::<RustState>().is_some_and(|o| {
            self.tree.same(&o.tree) && self.graph == o.graph && self.returns == o.returns
        })
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl<'a> RustPrepared<'a> {
    /// Supertypes from every `impl Trait for Type` and supertrait bound,
    /// and the types of struct fields.
    fn type_graph(&self) -> TypeGraph {
        let mut g = TypeGraph::default();
        let none = Bindings::default();
        for (fi, f) in self.repo.files().iter().enumerate() {
            if f.lang != Lang::Rust {
                continue;
            }
            for r in f.refs.refs.iter().filter(|r| r.kind == RefKind::Inherit) {
                let Resolution::One(Target::Symbol(sup)) = self.resolve_ref(f, r, &none) else {
                    continue;
                };
                if self.repo.symbol(sup).kind != SymbolKind::Trait {
                    continue;
                }
                let in_trait = r
                    .scope
                    .filter(|&s| (s as usize) < f.symbols.len())
                    .filter(|&s| f.symbols[s as usize].kind == SymbolKind::Trait);
                let sub = match in_trait {
                    // `trait A: B`.
                    Some(s) => Some(SymRef {
                        file: fi as FileIdx,
                        sym: s,
                    }),
                    // `impl B for A`: the qualifier is the type.
                    None => {
                        let segs = tree::segments(&r.qualifier);
                        let (last, path) = segs.split_last().unwrap_or((&"", &[]));
                        let b = TypeBinding {
                            scope: r.scope,
                            name: String::new(),
                            type_name: (*last).to_owned(),
                            type_qualifier: path.join("::"),
                            line: r.line,
                            kind: atlas_core::BindingKind::Local,
                        };
                        self.type_of(f, &b)
                    }
                };
                if let Some(sub) = sub {
                    g.add_super(sub, sup);
                }
            }
        }
        g.add_fields(self.repo, self, |f| f.lang == Lang::Rust);
        g.finish(self.repo);
        g
    }

    /// Of several symbols, the first `cfg` variant of each (same file,
    /// qualified name and kind).
    fn first_variants(&self, mut v: Vec<SymRef>) -> Vec<SymRef> {
        v.sort_unstable();
        v.dedup();
        let mut out: Vec<SymRef> = Vec::with_capacity(v.len());
        for s in v {
            let sym = self.repo.symbol(s);
            if !out.iter().any(|o| {
                let x = self.repo.symbol(*o);
                o.file == s.file && x.qualified == sym.qualified && x.kind == sym.kind
            }) {
                out.push(s);
            }
        }
        out
    }

    fn idx(&self, f: &FileInput) -> Option<FileIdx> {
        self.repo.file_index(f.path)
    }

    /// The defs of `defs` a reference of kind `k` can point at.
    fn choose(&self, k: RefKind, defs: &[Def]) -> Resolution {
        let mut out: Vec<Target> = defs
            .iter()
            .filter_map(|d| match *d {
                Def::Sym(s) if fits(k, self.repo.symbol(s).kind) => Some(Target::Symbol(s)),
                _ => None,
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        match out.len() {
            0 if defs.contains(&Def::Outside) => Resolution::Outside,
            0 => Resolution::None,
            1 => Resolution::One(out[0]),
            _ => Resolution::Many(out),
        }
    }

    /// The file a def lives in, for an `Imports` edge.
    fn file_of(&self, d: Def) -> Option<FileIdx> {
        match d {
            Def::Sym(s) => Some(s.file),
            Def::Mod(m) => self.tree.modules[m as usize].file,
            Def::Impls(k) => self.tree.impl_types.get(k as usize).map(|t| t.0),
            Def::Outside => None,
        }
    }

    /// Whether the reference sits inside an `impl` or a type (so `self.x`
    /// is a value, not the module path `self::x`).
    fn in_impl(f: &FileInput, scope: Option<u32>) -> bool {
        scope
            .filter(|&s| (s as usize) < f.symbols.len())
            .is_some_and(|s| {
                let sym = &f.symbols[s as usize];
                sym.kind == SymbolKind::Method || sym.parent.is_some()
            })
    }
}

impl Prepared for RustPrepared<'_> {
    fn resolve_imports(&self, file: &FileInput, out: &mut Bindings) {
        let Some(idx) = self.idx(file) else { return };
        // Modules inferred from their path under this file (their `mod` is
        // inside a macro): a Likely edge at line 1.
        for &c in self.tree.path_mods.get(&idx).into_iter().flatten() {
            out.import_file_as(c, 1, Confidence::Likely);
        }
        let mut stack = Vec::new();
        for imp in &file.refs.imports {
            let Some(m) = self.tree.module_of(file, idx, imp.scope, imp.line) else {
                out.import_unresolved();
                continue;
            };
            let scope = imp.scope.map(|s| (file, s));
            let path: Vec<String> = if imp.module.is_empty() {
                Vec::new()
            } else {
                imp.module.split("::").map(str::to_owned).collect()
            };
            match imp.form {
                ImportForm::ModDecl => {
                    match self.tree.modules[m as usize]
                        .children
                        .get(&imp.module)
                        .and_then(|&c| self.tree.modules[c as usize].file)
                        .filter(|&c| c != idx)
                    {
                        Some(c) => out.import_file(c, imp.line),
                        None => out.import_unresolved(),
                    }
                }
                ImportForm::Glob | ImportForm::ReExport if imp.names.is_empty() => {
                    let defs = self.tree.path_from(self.repo, m, &path, scope, &mut stack);
                    self.edges(&defs, imp.line, true, out);
                }
                ImportForm::Named | ImportForm::ReExport => {
                    for n in &imp.names {
                        if path.is_empty() && n.name == "self" {
                            // `extern crate self as x`: not followed.
                            out.import_unresolved();
                            continue;
                        }
                        let mut p = path.clone();
                        p.push(n.name.clone());
                        let defs = self.tree.path_from(self.repo, m, &p, scope, &mut stack);
                        let local = n.alias.as_deref().unwrap_or(&n.name);
                        match defs.first() {
                            Some(&Def::Sym(s)) => out.bind(local, Binding::Symbol(s)),
                            Some(&Def::Mod(x)) => match self.tree.modules[x as usize].file {
                                Some(f) => out.bind(local, Binding::File(f)),
                                None => out.bind(local, Binding::Unknown),
                            },
                            _ => out.bind(local, Binding::Unknown),
                        }
                        self.edges(&defs, imp.line, false, out);
                    }
                }
                _ => out.import_unresolved(),
            }
        }
    }

    fn value_receiver(&self, file: &FileInput, r: &Reference) -> bool {
        Self::on_value(file, r)
    }

    fn sees(&self, file: FileIdx, def: FileIdx) -> bool {
        self.tree.sees(file, def)
    }

    /// A method call (`x.f()`, `self.f()` in an `impl`, a chain) is
    /// answered only by a Rust method that may take `self` (bug #537): not
    /// a free function, and not an associated function whose definition
    /// has no `self` parameter. Plain and path calls are not restricted.
    fn call_form_target(&self, file: &FileInput, r: &Reference, target: SymRef) -> bool {
        let method_call = Self::on_value(file, r)
            || (r.kind == RefKind::Call && r.qualifier == "self" && Self::in_impl(file, r.scope));
        if !method_call {
            return true;
        }
        let tf = self.repo.file(target.file);
        if tf.lang != Lang::Rust {
            return true;
        }
        tf.symbols
            .get(target.sym as usize)
            .is_none_or(|s| s.kind == SymbolKind::Method && may_take_self(tf, target.sym))
    }

    /// A call on a value whose type was not found, named like a std
    /// method ([`is_std_method`]): most likely that std method, so a
    /// workspace method found by name alone is Possible (bug #537).
    fn weak_name_match(&self, file: &FileInput, r: &Reference) -> bool {
        Self::on_value(file, r) && is_std_method(&r.name) && !self.receiver_typed(file, r)
    }

    fn resolve_ref(&self, file: &FileInput, r: &Reference, _bindings: &Bindings) -> Resolution {
        let Some(idx) = self.idx(file) else {
            return Resolution::None;
        };
        let Some(m) = self.tree.module_of(file, idx, r.scope, r.line) else {
            return Resolution::None;
        };
        let scope = r.scope.map(|s| (file, s));
        let mut stack: Vec<(ModId, String)> = Vec::new();
        let stripped;
        let mut q = r.qualifier.as_str();
        if q.contains('<') && !q.starts_with('<') {
            stripped = strip_generics(q);
            q = stripped.as_str();
        }
        if q.is_empty() {
            // A name this file defines: the core's same-file step, which
            // knows nested scopes. A tuple struct constructor it would not
            // take is answered here.
            let local: Vec<u32> = file
                .symbols
                .iter()
                .enumerate()
                .filter(|(_, s)| s.name == r.name)
                .map(|(i, _)| i as u32)
                .collect();
            if local
                .iter()
                .any(|&i| crate::core::compatible(r.kind, file.symbols[i as usize].kind))
            {
                return Resolution::None;
            }
            let defs = self.tree.path_from(
                self.repo,
                m,
                std::slice::from_ref(&r.name),
                scope,
                &mut stack,
            );
            return match self.choose(r.kind, &defs) {
                Resolution::None if defs.is_empty() && is_prelude(&r.name) => Resolution::Outside,
                x => x,
            };
        }
        if r.kind == RefKind::Call
            && let Some(segs) = receiver_path(&r.qualifier)
        {
            let receiver = match segs.as_slice() {
                ["self"] => Self::in_impl(file, r.scope),
                [one] => binding_at(file, r, one) != Bound::Unbound,
                _ => true,
            };
            if receiver {
                let res = resolve_receiver(self.repo, self, &self.graph, file, r);
                if res != Resolution::None {
                    return res;
                }
            }
        }
        if r.kind == RefKind::Call && r.qualifier.ends_with([')', '?']) {
            let link = |l: &Reference| self.resolve_ref(file, l, _bindings);
            let res = resolve_chain(self.repo, self, &self.graph, r, &link);
            if res != Resolution::None {
                return res;
            }
        }
        // `Self::m` inside `impl T` where `T` has no symbol (made inside a
        // macro invocation): the core's same-file step cannot see the type.
        if q == "Self"
            && let Some(k) = self.tree.impl_only_of(file, idx, r.scope)
        {
            let defs = self.tree.impls_assoc(self.repo, k, &r.name);
            if !defs.is_empty() {
                return self.choose(r.kind, &defs);
            }
        }
        if !is_path(q) || q == "Self" || (q == "self" && Self::in_impl(file, r.scope)) {
            return Resolution::None;
        }
        // `Trait::m(x)` with a trait declared in a function body, which the
        // module tree does not hold; it shadows any outer item of that name.
        if r.kind == RefKind::Call
            && !q.contains("::")
            && let Some(t) = self.local_trait(file, idx, r.scope, q)
        {
            let own = self.own_methods(t, &r.name);
            if let [method] = own.as_slice() {
                return self.through_trait(t, *method);
            }
        }
        let segs: Vec<String> = q.split("::").map(str::to_owned).collect();
        let qdefs = self.tree.path_from(self.repo, m, &segs, scope, &mut stack);
        if r.kind == RefKind::Inherit
            && (qdefs.is_empty() || !qdefs.iter().all(|d| matches!(d, Def::Mod(_))))
        {
            // `impl Trait for Type`: the qualifier is the implementing type
            // (or a supertrait path that did not lead to a module).
            let defs = self.tree.path_from(
                self.repo,
                m,
                std::slice::from_ref(&r.name),
                scope,
                &mut stack,
            );
            return match self.choose(r.kind, &defs) {
                Resolution::None if defs.is_empty() && is_prelude(&r.name) => Resolution::Outside,
                x => x,
            };
        }
        // A symbol-less type with no method of that name: as if not found.
        let qdefs = if qdefs.iter().all(|d| matches!(d, Def::Impls(_)))
            && qdefs.iter().all(|&d| match d {
                Def::Impls(k) => self.tree.impls_assoc(self.repo, k, &r.name).is_empty(),
                _ => true,
            }) {
            Vec::new()
        } else {
            qdefs
        };
        if qdefs.is_empty() {
            return if is_prelude(&segs[0]) {
                Resolution::Outside
            } else {
                Resolution::None
            };
        }
        let mut defs = Vec::new();
        for d in &qdefs {
            match *d {
                Def::Mod(x) => defs.extend(self.tree.lookup(self.repo, x, &r.name, &mut stack)),
                Def::Sym(t) => defs.extend(self.tree.assoc(self.repo, t, &r.name)),
                Def::Impls(k) => defs.extend(self.tree.impls_assoc(self.repo, k, &r.name)),
                Def::Outside => defs.push(Def::Outside),
            }
        }
        let res = self.choose(r.kind, &defs);
        // `Trait::m(x)`: a call through the trait.
        if r.kind == RefKind::Call
            && let [Def::Sym(t)] = qdefs.as_slice()
            && self.repo.symbol(*t).kind == SymbolKind::Trait
            && let Resolution::One(Target::Symbol(method)) = res
            && self.repo.symbol(method).kind == SymbolKind::Method
        {
            return self.through_trait(*t, method);
        }
        res
    }
}

impl RustPrepared<'_> {
    /// A trait named `name` declared in a function or method that holds
    /// `scope` of file `f` (bug #414), innermost first.
    fn local_trait(
        &self,
        f: &FileInput,
        idx: FileIdx,
        scope: Option<u32>,
        name: &str,
    ) -> Option<SymRef> {
        let mut s = scope.filter(|&s| (s as usize) < f.symbols.len());
        for _ in 0..=f.symbols.len() {
            let at = s?;
            let found = f.symbols.iter().position(|x| {
                x.parent == Some(at) && x.name == name && x.kind == SymbolKind::Trait
            });
            if let Some(i) = found {
                return Some(SymRef {
                    file: idx,
                    sym: i as u32,
                });
            }
            s = f.symbols[at as usize]
                .parent
                .filter(|&p| (p as usize) < f.symbols.len());
        }
        None
    }

    /// `Trait::m(x)` (bug #414): trait method `method`, Resolved, and at
    /// Possible the same-named method of each implementation, as for a
    /// call on a value of the trait's type (SDD 18.3): the types the type
    /// graph says implement it or a subtrait, and the `impl Trait for X`
    /// blocks beside the trait (same file and enclosing items, the trait
    /// written by its bare name), whatever `X` is (a type from outside the
    /// workspace has no symbol).
    fn through_trait(&self, t: SymRef, method: SymRef) -> Resolution {
        let name = self.repo.symbol(method).name.as_str();
        let mut impls = Vec::new();
        let mut seen = std::collections::HashSet::from([t]);
        let mut level = vec![t];
        for _ in 0..crate::core::receiver::MAX_DEPTH {
            let mut next = Vec::new();
            for &x in &level {
                for &y in self.graph.subs(x) {
                    if seen.insert(y) {
                        impls.extend(self.implementations(y, t, name));
                        next.push(y);
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            level = next;
        }
        let tr = self.repo.symbol(t);
        let tsegs = tree::segments(&tr.qualified);
        let prefix = &tsegs[..tsegs.len().saturating_sub(1)];
        for (i, s) in self.repo.file(t.file).symbols.iter().enumerate() {
            if s.kind != SymbolKind::Method || s.name != name {
                continue;
            }
            let segs = tree::segments(&s.qualified);
            let n = segs.len();
            if n >= 2
                && &segs[..n - 2] == prefix
                && impl_trait_path(segs[n - 2]) == Some(tr.name.as_str())
            {
                impls.push(SymRef {
                    file: t.file,
                    sym: i as u32,
                });
            }
        }
        impls.retain(|&m| m != method);
        let impls = self.first_variants(impls);
        if impls.is_empty() {
            Resolution::One(Target::Symbol(method))
        } else {
            Resolution::Dispatch(
                Target::Symbol(method),
                impls.into_iter().map(Target::Symbol).collect(),
            )
        }
    }

    /// Whether the receiver of call `r` (a name the function binds, with a
    /// field path) has a type found in the workspace. A chain's or an
    /// index's receiver counts as not found.
    fn receiver_typed(&self, file: &FileInput, r: &Reference) -> bool {
        let Some(segs) = receiver_path(&r.qualifier) else {
            return false;
        };
        let Bound::Typed(b) = binding_at(file, r, segs[0]) else {
            return false;
        };
        let Some(mut ty) = self.type_of(file, b) else {
            return false;
        };
        for seg in &segs[1..] {
            match self.graph.field(ty, seg) {
                Some(t) => ty = t,
                None => return false,
            }
        }
        true
    }

    /// Whether call `r` is on a value: a chain, an index, a field path, or
    /// a name the function binds; not `self` and not a path.
    fn on_value(file: &FileInput, r: &Reference) -> bool {
        let q = r.qualifier.as_str();
        if r.kind != RefKind::Call || q.is_empty() || q == "self" || q == "Self" {
            return false;
        }
        if q.ends_with([')', '?', ']']) {
            return true;
        }
        match receiver_path(q) {
            Some(segs) if segs.len() > 1 => true,
            Some(segs) => binding_at(file, r, segs[0]) != Bound::Unbound,
            None => false,
        }
    }
}

/// Whether method `sym` of `f` may take `self`: its `self` parameter was
/// recorded (a `self` binding scoped to it), or it is declared in a trait,
/// where a signature with no body records no parameters. A method of an
/// `impl` with no `self` binding is an associated function. A file with no
/// bindings at all (cut by the parse deadline, or held without references)
/// says nothing: its methods may take `self`.
fn may_take_self(f: &FileInput, sym: u32) -> bool {
    if f.refs.bindings.is_empty() {
        return true;
    }
    let in_trait = f.symbols[sym as usize]
        .parent
        .and_then(|p| f.symbols.get(p as usize))
        .is_some_and(|p| p.kind == SymbolKind::Trait);
    in_trait
        || f.refs
            .bindings
            .iter()
            .any(|b| b.kind == BindingKind::Param && b.scope == Some(sym) && b.name == "self")
}

impl ReceiverHooks for RustPrepared<'_> {
    /// The type path resolved like a type use at the binding: a struct,
    /// enum or trait (not an alias), one definition.
    fn type_of(&self, file: &FileInput, b: &TypeBinding) -> Option<SymRef> {
        if b.type_name.is_empty() {
            return None;
        }
        let idx = self.idx(file)?;
        let m = self.tree.module_of(file, idx, b.scope, b.line)?;
        let mut segs: Vec<String> = if b.type_qualifier.is_empty() {
            Vec::new()
        } else {
            b.type_qualifier.split("::").map(str::to_owned).collect()
        };
        segs.push(b.type_name.clone());
        let scope = b.scope.map(|s| (file, s));
        let defs = self
            .tree
            .path_from(self.repo, m, &segs, scope, &mut Vec::new());
        let syms: Vec<SymRef> = defs
            .iter()
            .filter_map(|d| match *d {
                Def::Sym(s)
                    if matches!(
                        self.repo.symbol(s).kind,
                        SymbolKind::Struct | SymbolKind::Enum | SymbolKind::Trait
                    ) =>
                {
                    Some(s)
                }
                _ => None,
            })
            .collect();
        match self.first_variants(syms).as_slice() {
            [one] => Some(*one),
            _ => None,
        }
    }

    /// The type's associated functions named `name`, as for a path.
    fn own_methods(&self, t: SymRef, name: &str) -> Vec<SymRef> {
        let v = self
            .tree
            .assoc(self.repo, t, name)
            .into_iter()
            .filter_map(|d| match d {
                Def::Sym(s)
                    if matches!(
                        self.repo.symbol(s).kind,
                        SymbolKind::Method | SymbolKind::Function
                    ) =>
                {
                    Some(s)
                }
                _ => None,
            })
            .collect();
        self.first_variants(v)
    }

    /// The function's `Return` (or `ReturnTry`) type, resolved like a type
    /// use in its file.
    fn return_type(&self, f: SymRef, after_try: bool) -> Option<SymRef> {
        let b = self.returns.get(&f)?[usize::from(after_try)]?;
        let file = self.repo.file(f.file);
        self.type_of(file, file.refs.bindings.get(b as usize)?)
    }

    /// For a type: only methods of its `impl Trait for Type` blocks of that
    /// trait (`<Type as Trait>::m`), not inherent methods or other traits'.
    /// For a subtrait: its own methods.
    fn implementations(&self, t: SymRef, iface: SymRef, name: &str) -> Vec<SymRef> {
        let own = self.own_methods(t, name);
        if self.repo.symbol(t).kind == SymbolKind::Trait {
            return own;
        }
        let trait_name = self.repo.symbol(iface).name.as_str();
        own.into_iter()
            .filter(|&m| {
                let q = &self.repo.symbol(m).qualified;
                let segs = tree::segments(q);
                segs.len() >= 2 && impl_trait_name(segs[segs.len() - 2]) == Some(trait_name)
            })
            .collect()
    }
}

/// The trait's last path segment in an `impl` scope name: `Area` for
/// `<Circle as shapes::Area<T>>`.
fn impl_trait_name(seg: &str) -> Option<&str> {
    let inner = seg.strip_prefix('<')?.strip_suffix('>')?;
    let (_, tr) = inner.split_once(" as ")?;
    let tr = tr.split('<').next()?.trim();
    Some(tr.rsplit("::").next().unwrap_or(tr))
}

/// The trait path as written in an `impl` scope name, without generics:
/// `a::Area` for `<Circle as a::Area<T>>`.
fn impl_trait_path(seg: &str) -> Option<&str> {
    let inner = seg.strip_prefix('<')?.strip_suffix('>')?;
    let (_, tr) = inner.split_once(" as ")?;
    Some(tr.split('<').next()?.trim())
}

impl RustPrepared<'_> {
    /// `Imports` edges for the defs of one `use` leaf or glob.
    fn edges(&self, defs: &[Def], line: u32, glob: bool, out: &mut Bindings) {
        let mut files: Vec<FileIdx> = defs.iter().filter_map(|&d| self.file_of(d)).collect();
        files.sort_unstable();
        files.dedup();
        if files.is_empty() {
            if defs.contains(&Def::Outside) {
                out.import_outside();
            } else {
                out.import_unresolved();
            }
            return;
        }
        for f in files {
            out.import_file(f, line);
            if glob {
                out.see_file(f);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn std_method_names() {
        for n in [
            "clone", "len", "next", "collect", "as_mut", "take", "push", "wake",
        ] {
            assert!(is_std_method(n), "{n}");
        }
        for n in [
            "create",
            "arg",
            "max_depth",
            "borrow_and_update",
            "reset_at",
            "",
        ] {
            assert!(!is_std_method(n), "{n}");
        }
    }

    #[test]
    fn paths_and_expressions() {
        assert!(is_path("a::b"));
        assert!(is_path("Foo"));
        assert!(is_path("::a"));
        assert!(!is_path("self.x"));
        assert!(!is_path("q.rfind(\"::\")"));
        assert!(!is_path("Vec::<u8>"));
        assert_eq!(strip_generics("Vec::<u8>"), "Vec");
        assert_eq!(strip_generics("a::B::<C<D>>::e"), "a::B::e");
        assert_eq!(strip_generics("Foo::<fn() -> u8>"), "Foo");
    }

    #[test]
    fn trait_names_of_impl_scopes() {
        assert_eq!(impl_trait_name("<Circle as Area>"), Some("Area"));
        assert_eq!(impl_trait_name("<Circle as a::Area<T>>"), Some("Area"));
        assert_eq!(impl_trait_name("Circle"), None);
        assert_eq!(impl_trait_path("<Circle as a::Area<T>>"), Some("a::Area"));
        assert_eq!(impl_trait_path("<Circle as Area>"), Some("Area"));
    }

    #[test]
    fn calls_reach_constructors() {
        assert!(fits(RefKind::Call, SymbolKind::Struct));
        assert!(fits(RefKind::Call, SymbolKind::Enum));
        assert!(!fits(RefKind::Call, SymbolKind::Trait));
        assert!(!fits(RefKind::TypeUse, SymbolKind::Function));
        assert!(fits(RefKind::Inherit, SymbolKind::Trait));
    }
}
