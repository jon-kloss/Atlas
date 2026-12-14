//! Receiver types for TypeScript and JavaScript method calls (story #406,
//! SDD 18.3: "Method calls resolve through the receiver's declared or
//! annotated type when one is in scope").
//!
//! The bindings come from `atlas-parse` (`bindings/typescript.rs`); the
//! language-neutral steps are [`crate::core::receiver`]. Here:
//!
//! - A written type resolves like a type use in its file: a class or
//!   interface the file defines (not a member), else the name an import
//!   binds (followed through re-exports), else a default import's file's
//!   exported class or interface of that name, or its only one; `ns.Foo`
//!   through a namespace import. Type aliases, generic parameters and
//!   anything outside the repository are unknown.
//! - `this` has the class whose body holds it.
//! - Supertypes: every `extends` and `implements` of a class and `extends`
//!   of an interface that resolves to a class or interface.
//! - Methods of a type: its members of that name that are methods or
//!   functions (an arrow function property is a function symbol).
//! - Return types: a function's or method's `Return` binding, resolved in
//!   its own file when the run is prepared.
//! - An unqualified call whose name a parameter or local of an enclosing
//!   function binds (`function f(pop: () => void) { pop() }`) calls that
//!   value: outside, no edge. A parameter of the function symbol itself
//!   always counts; any other parameter or local (a callback's, which
//!   belongs to the function around the callback and so would reach past
//!   it) only when the file neither imports nor defines the name.

use std::collections::HashMap;

use atlas_core::{BindingKind, RefKind, Reference, SymbolKind, TypeBinding};

use super::{DEFAULT_KEY, Found, TsPrepared, first_segment, is_js};
use crate::core::receiver::{Bound, receiver_path, resolve_receiver_from, scope_chain};
use crate::core::{
    Binding, Bindings, FileIdx, FileInput, Prepared, ReceiverHooks, Repo, Resolution, SymRef,
    TypeGraph, resolve_chain,
};

fn is_type(k: SymbolKind) -> bool {
    matches!(k, SymbolKind::Class | SymbolKind::Interface)
}

/// What the receiver step knows of the run, built once in `prepare`.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Types {
    pub graph: TypeGraph,
    /// Each function's or method's declared return type, resolved.
    pub returns: HashMap<SymRef, SymRef>,
}

/// The hooks for one file: its import bindings resolve its type names.
pub(super) struct Hooks<'p, 'a> {
    pub p: &'p TsPrepared<'a>,
    pub file: FileIdx,
    pub bindings: &'p Bindings,
}

impl TsPrepared<'_> {
    /// Supertypes, field types and return types of every TypeScript and
    /// JavaScript file.
    pub(super) fn types(&self) -> Types {
        let repo: &Repo = self.repo;
        let mut t = Types::default();
        for (fi, f) in repo.files().iter().enumerate() {
            if !is_js(f.lang) {
                continue;
            }
            let needs = f.refs.refs.iter().any(|r| r.kind == RefKind::Inherit)
                || f.refs
                    .bindings
                    .iter()
                    .any(|b| matches!(b.kind, BindingKind::Field | BindingKind::Return));
            if !needs {
                continue;
            }
            let fi = fi as FileIdx;
            let mut b = Bindings::default();
            self.resolve_imports(f, &mut b);
            let h = Hooks {
                p: self,
                file: fi,
                bindings: &b,
            };
            for r in f.refs.refs.iter().filter(|r| r.kind == RefKind::Inherit) {
                let Some(s) = r.scope.filter(|&s| (s as usize) < f.symbols.len()) else {
                    continue;
                };
                if !is_type(f.symbols[s as usize].kind) {
                    continue;
                }
                if let Some(sup) = h.resolve_type(&r.qualifier, &r.name) {
                    t.graph.add_super(SymRef { file: fi, sym: s }, sup);
                }
            }
            for b in &f.refs.bindings {
                match b.kind {
                    BindingKind::Field => t.graph.add_field(fi, f, b, || h.type_of(f, b)),
                    BindingKind::Return => {
                        let Some(s) = b.scope.filter(|&s| (s as usize) < f.symbols.len()) else {
                            continue;
                        };
                        let sym = &f.symbols[s as usize];
                        if sym.name != b.name
                            || !matches!(sym.kind, SymbolKind::Function | SymbolKind::Method)
                        {
                            continue;
                        }
                        if let Some(ty) = h.type_of(f, b) {
                            t.returns.entry(SymRef { file: fi, sym: s }).or_insert(ty);
                        }
                    }
                    _ => {}
                }
            }
        }
        t.graph.finish(repo);
        t
    }

    /// The receiver and chain steps for call `r` (see the module text).
    /// [`Resolution::None`] when they give up.
    pub(super) fn receiver_call(
        &self,
        file: &FileInput,
        r: &Reference,
        bindings: &Bindings,
    ) -> Resolution {
        if r.kind != RefKind::Call {
            return Resolution::None;
        }
        let Some(fi) = self.idx(file) else {
            return Resolution::None;
        };
        let h = Hooks {
            p: self,
            file: fi,
            bindings,
        };
        if r.qualifier.is_empty() {
            return if own_param(file, r, &r.name)
                || (!self.named_elsewhere(file, r, bindings) && bound_in_function(file, r, &r.name))
            {
                Resolution::Outside
            } else {
                Resolution::None
            };
        }
        if let Some(segs) = receiver_path(&r.qualifier) {
            if segs[0] == "super" {
                return Resolution::None;
            }
            return match binding_at(file, r, segs[0]) {
                Bound::Typed(b) => {
                    resolve_receiver_from(self.repo, &h, &self.types.graph, file, r, b)
                }
                _ => Resolution::None,
            };
        }
        if r.qualifier.ends_with(')') {
            let link = |l: &Reference| self.resolve_ref(file, l, bindings);
            return resolve_chain(self.repo, &h, &self.types.graph, r, &link);
        }
        Resolution::None
    }
}

impl TsPrepared<'_> {
    /// Whether an import or a definition of the file has `r`'s name.
    fn named_elsewhere(&self, file: &FileInput, r: &Reference, bindings: &Bindings) -> bool {
        !bindings.get(&r.name).is_empty()
            || !bindings.get(&format!("{DEFAULT_KEY}{}", r.name)).is_empty()
            || file.symbols.iter().any(|s| s.name == r.name)
    }
}

/// The enclosing function symbols of `r`, innermost first, up to the
/// first type (a class body).
fn function_chain(f: &FileInput, r: &Reference) -> Vec<u32> {
    let mut chain = Vec::new();
    let mut cur = r.scope;
    while let Some(c) = cur.filter(|&c| (c as usize) < f.symbols.len()) {
        if chain.contains(&c) {
            break;
        }
        let s = &f.symbols[c as usize];
        if is_type(s.kind) {
            break;
        }
        chain.push(c);
        cur = s.parent;
    }
    chain
}

/// Whether `name` is a parameter of an enclosing function symbol itself:
/// a binding of its scope before its body mark (an empty-named `Param`).
fn own_param(f: &FileInput, r: &Reference, name: &str) -> bool {
    function_chain(f, r).into_iter().any(|s| {
        f.refs
            .bindings
            .iter()
            .filter(|b| b.scope == Some(s))
            .take_while(|b| !(b.kind == BindingKind::Param && b.name.is_empty()))
            .any(|b| b.kind == BindingKind::Param && b.name == name)
    })
}

/// The binding `name` has at reference `r` of `f`, by the core's rule
/// ([`crate::core::receiver`] step 2) with two TypeScript additions: a
/// scope none of whose bindings of the name holds yet passes the name on to
/// the scope around it (a method whose `this` is rebound by a function
/// expression further down), and after the enclosing scopes comes the
/// file's top level (the parse's module-level bindings, with no scope),
/// where a call before every binding of the name sees the first (a
/// function body runs after the module's declarations).
fn binding_at<'a>(f: &FileInput<'a>, r: &Reference, name: &str) -> Bound<'a> {
    let named: Vec<&'a TypeBinding> = f
        .refs
        .bindings
        .iter()
        .filter(|b| {
            b.name == name
                && matches!(
                    b.kind,
                    BindingKind::Param | BindingKind::Local | BindingKind::Constructed
                )
        })
        .collect();
    if named.is_empty() {
        return Bound::Unbound;
    }
    let holds = |b: &TypeBinding| match b.kind {
        BindingKind::Local | BindingKind::Constructed if !b.type_name.is_empty() => b.line < r.line,
        _ => b.line <= r.line,
    };
    let scopes = scope_chain(f, r.scope).into_iter().map(Some).chain([None]);
    for s in scopes {
        let here: Vec<&TypeBinding> = named.iter().copied().filter(|b| b.scope == s).collect();
        if here.is_empty() {
            continue;
        }
        let mut before: Vec<&TypeBinding> = here.iter().copied().filter(|b| holds(b)).collect();
        if before.is_empty() && s.is_none() {
            before.push(here[0]);
        }
        let Some(&b) = before.last() else {
            continue;
        };
        let typed = before.iter().filter(|b| !b.type_name.is_empty()).count();
        if b.type_name.is_empty() || (b.kind == BindingKind::Constructed && typed > 1) {
            return Bound::Untyped;
        }
        return Bound::Typed(b);
    }
    Bound::Unbound
}

/// Whether `name` is a parameter or local of a function enclosing `r`
/// (bound at or before its line), not a top-level name and not one of a
/// class body (the parameters of a callback in a property's value).
fn bound_in_function(f: &FileInput, r: &Reference, name: &str) -> bool {
    let chain = function_chain(f, r);
    f.refs.bindings.iter().any(|b| {
        b.name == name
            && matches!(
                b.kind,
                BindingKind::Param | BindingKind::Local | BindingKind::Constructed
            )
            && b.line <= r.line
            && b.scope.is_some_and(|s| chain.contains(&s))
    })
}

impl Hooks<'_, '_> {
    fn repo(&self) -> &Repo<'_> {
        self.p.repo
    }

    /// The class or interface type name `name` (with qualifier `q`, as
    /// written) means in this file.
    fn resolve_type(&self, q: &str, name: &str) -> Option<SymRef> {
        let f = self.repo().file(self.file);
        let one = |v: Vec<SymRef>| -> Option<SymRef> {
            let mut v = v;
            v.sort_unstable();
            v.dedup();
            match v.as_slice() {
                [s] => Some(*s),
                _ => None,
            }
        };
        if q.is_empty() {
            let own: Vec<SymRef> = f
                .symbols
                .iter()
                .enumerate()
                .filter(|(_, s)| s.name == name && is_type(s.kind) && !super::is_member(f, s))
                .map(|(i, _)| SymRef {
                    file: self.file,
                    sym: i as u32,
                })
                .collect();
            if !own.is_empty() {
                return one(own);
            }
            let bound = self.bindings.get(name);
            if !bound.is_empty() {
                let syms: Vec<SymRef> = bound
                    .iter()
                    .filter_map(|b| match *b {
                        Binding::Symbol(s) if is_type(self.repo().symbol(s).kind) => Some(s),
                        _ => None,
                    })
                    .collect();
                return one(syms);
            }
            if let [Binding::File(t)] = self.bindings.get(&format!("{DEFAULT_KEY}{name}")) {
                return self.default_type(*t, name);
            }
            return None;
        }
        let (first, rest) = first_segment(q)?;
        let &[Binding::File(mut t)] = self.bindings.get(first) else {
            return None;
        };
        for seg in rest {
            match self.p.lookup(t, seg).as_slice() {
                [Found::Namespace(n)] => t = *n,
                _ => return None,
            }
        }
        let found: Vec<SymRef> = self
            .p
            .lookup(t, name)
            .into_iter()
            .filter_map(|x| match x {
                Found::Sym(s) if is_type(self.repo().symbol(s).kind) => Some(s),
                _ => None,
            })
            .collect();
        one(found)
    }

    /// The class or interface a default import of file `t` named `name`
    /// gives: its exported type of that name, else its only exported type.
    fn default_type(&self, t: FileIdx, name: &str) -> Option<SymRef> {
        let f = self.repo().file(t);
        let types: Vec<u32> = f
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| s.exported && s.parent.is_none() && is_type(s.kind))
            .map(|(i, _)| i as u32)
            .collect();
        let pick = types
            .iter()
            .copied()
            .find(|&i| f.symbols[i as usize].name == name)
            .or(match types.as_slice() {
                [i] => Some(*i),
                _ => None,
            })?;
        Some(SymRef { file: t, sym: pick })
    }
}

impl ReceiverHooks for Hooks<'_, '_> {
    fn type_of(&self, file: &FileInput, b: &TypeBinding) -> Option<SymRef> {
        if b.type_name.is_empty() || !is_js(file.lang) {
            return None;
        }
        // `this`: the class whose body holds it (a binding restored after
        // a function expression sits in the method's scope).
        if b.name == "this" && b.kind == BindingKind::Param {
            let mut cur = b.scope;
            for _ in 0..=file.symbols.len() {
                let s = cur.filter(|&s| (s as usize) < file.symbols.len())?;
                let sym = &file.symbols[s as usize];
                if sym.kind == SymbolKind::Class {
                    return (sym.name == b.type_name).then_some(SymRef {
                        file: self.file,
                        sym: s,
                    });
                }
                cur = sym.parent;
            }
            return None;
        }
        self.resolve_type(&b.type_qualifier, &b.type_name)
    }

    fn own_methods(&self, t: SymRef, name: &str) -> Vec<SymRef> {
        let f = self.repo().file(t.file);
        if !is_js(f.lang) {
            return Vec::new();
        }
        f.symbols
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                m.parent == Some(t.sym)
                    && m.name == name
                    && matches!(m.kind, SymbolKind::Method | SymbolKind::Function)
            })
            .map(|(i, _)| SymRef {
                file: t.file,
                sym: i as u32,
            })
            .collect()
    }

    fn return_type(&self, f: SymRef, after_try: bool) -> Option<SymRef> {
        if after_try {
            return None;
        }
        self.p.types.returns.get(&f).copied()
    }
}
