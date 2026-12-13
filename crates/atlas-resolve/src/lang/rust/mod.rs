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
//!   (function-level first), the module's items, then globs. Calls on
//!   values (`x.f()`) are left to the fallbacks.
//! - Not handled: `#[path]`, `include!`, macro bodies, `extern crate self`,
//!   `use` of enum variants by glob, and trait dispatch. Two `cfg` variants
//!   of one item are one definition (the first by ordinal).
//! - Inline modules are not symbols and have no span: code outside any
//!   symbol (a `use`, an `impl` header) is placed in the inline module of
//!   the next top-level item after it.

mod crates;
mod tree;

use std::sync::Arc;

use atlas_core::{Confidence, ImportForm, Lang, RefKind, Reference, SymbolKind};

use super::Manifests;
use crate::core::{
    Binding, Bindings, FileIdx, FileInput, LangResolver, Prepared, Repo, Resolution, Target,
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
        Box::new(RustPrepared::new(repo, &self.manifests))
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
    let p = RustPrepared::new(repo, manifests);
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

struct RustPrepared<'a> {
    repo: &'a Repo<'a>,
    tree: Tree,
}

/// Names of the standard prelude and primitive types: outside when nothing
/// in scope defines them.
fn is_prelude(name: &str) -> bool {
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

impl<'a> RustPrepared<'a> {
    fn new(repo: &'a Repo<'a>, manifests: &Manifests) -> Self {
        let crates = crates::discover(repo, manifests);
        RustPrepared {
            repo,
            tree: Tree::build(repo, crates),
        }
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
        if !is_path(q) || q == "Self" || (q == "self" && Self::in_impl(file, r.scope)) {
            return Resolution::None;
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
                Def::Outside => defs.push(Def::Outside),
            }
        }
        self.choose(r.kind, &defs)
    }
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
    fn calls_reach_constructors() {
        assert!(fits(RefKind::Call, SymbolKind::Struct));
        assert!(fits(RefKind::Call, SymbolKind::Enum));
        assert!(!fits(RefKind::Call, SymbolKind::Trait));
        assert!(!fits(RefKind::TypeUse, SymbolKind::Function));
        assert!(fits(RefKind::Inherit, SymbolKind::Trait));
    }
}
