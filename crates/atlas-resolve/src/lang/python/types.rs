//! Calls on values through written types (SDD 18.3: "Method calls resolve
//! through the receiver's declared or annotated type when one is in
//! scope"), for Python.
//!
//! - The receiver's type comes from the parser's bindings
//!   ([`atlas_core::TypeBinding`]): `self` and `cls` (the class), annotated
//!   parameters and locals, `x = Foo(...)`, and for a name the function
//!   does not bind, a module-level `x = Foo(...)` or `x: Foo` that is the
//!   only binding of `x` at module level, in the same file or in the module
//!   a `from m import x` leads to. The written type resolves like a type
//!   use at the binding, to a class of the repository.
//! - Fields (`self.cache.get()`, `Model.objects.get()`): attributes typed
//!   in `__init__` or in the class body, looked up in method resolution
//!   order; two typed assignments that disagree make the field unknown.
//! - Methods are looked up in the class's method resolution order (C3 over
//!   the written bases, in order). A base that is not a class of the
//!   repository (installed, standard library, unresolved) may define any
//!   name: when it comes before the match, the step gives up. `object` is
//!   left out. `super().m()` starts after the enclosing class.
//! - Chains (`a.b().c()`, `Foo().c()`): the link before resolves as a call
//!   of its own; a class gives its instances, a function or method its
//!   declared return type.
//! - Every give-up returns [`Resolution::None`], so the reference goes on to
//!   the other steps as before.

use std::collections::HashMap;

use atlas_core::{BindingKind, RefKind, Reference, SymbolKind, TypeBinding};
use rayon::prelude::*;

use super::{BindKind, Def, M, PyPrepared, Stack};
use crate::core::receiver::{Bound, binding_at, receiver_path, split_chain};
use crate::core::{FileIdx, FileInput, Repo, Resolution, SymRef, Target};

/// Files per parallel task when building [`Types`].
const MIN_FILES: usize = 64;

/// `f` of every file index below `n`, in order: in parallel when called on
/// a rayon pool's thread (the caller's pool: `atlas-index` runs the link
/// stage's builds and patches inside its own), else on this thread alone,
/// never on rayon's global pool (story #438).
fn per_file<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync + Send) -> Vec<T> {
    if rayon::current_thread_index().is_some() {
        (0..n)
            .into_par_iter()
            .with_min_len(MIN_FILES)
            .map(f)
            .collect()
    } else {
        (0..n).map(f).collect()
    }
}

/// What one file gives to [`Types`] ([`PyPrepared::file_types`]).
#[derive(Default)]
struct FileTypes {
    classes: Vec<SymRef>,
    bases: Vec<(SymRef, Mro)>,
    returns: Vec<(SymRef, u32)>,
    globals: HashMap<String, u32>,
}

/// The most links of a chain followed (as the core's chain step).
const MAX_CHAIN: usize = 64;

/// A class in a method resolution order: one of the repository's, or a
/// base Atlas cannot see into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Mro {
    Class(SymRef),
    Unknown,
}

/// What the receiver step knows about a run's classes.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Types {
    /// Method resolution order of each class of the repository, itself
    /// first; `None` when C3 fails.
    pub mro: HashMap<SymRef, Option<Vec<Mro>>>,
    /// (class, attribute) to the attribute's type; `None` when two typed
    /// assignments disagree or the type is unknown.
    pub fields: HashMap<(SymRef, String), Option<SymRef>>,
    /// The `Return` binding of each function, by index in its file's
    /// bindings.
    pub returns: HashMap<SymRef, u32>,
    /// Per file, module-level names bound exactly once with a written type,
    /// to the binding's index.
    pub globals: Vec<HashMap<String, u32>>,
}

fn is_class(k: SymbolKind) -> bool {
    k == SymbolKind::Class
}

/// C3 linearisation of `c` given its bases' orders.
fn c3(c: Mro, mut seqs: Vec<Vec<Mro>>) -> Option<Vec<Mro>> {
    let mut out = vec![c];
    loop {
        seqs.retain(|s| !s.is_empty());
        if seqs.is_empty() {
            return Some(out);
        }
        let head = seqs.iter().map(|s| s[0]).find(|h| {
            // Unknown bases are distinct leaves: never in a tail.
            *h == Mro::Unknown || !seqs.iter().any(|s| s[1..].contains(h))
        })?;
        out.push(head);
        for s in &mut seqs {
            if s[0] == head {
                s.remove(0);
            }
        }
        if out.len() > 4096 {
            return None;
        }
    }
}

impl<'a> PyPrepared<'a> {
    /// Build [`Types`] from the files' bindings and base classes. Runs once,
    /// after the module index. The per-file parts run in parallel on the
    /// caller's rayon pool (story #438) and are merged in file order, so
    /// the result is the same on any number of threads.
    pub(super) fn build_types(&self) -> Types {
        let repo: &'a Repo<'a> = self.repo;
        let n = repo.files().len();
        let mut t = Types {
            globals: vec![HashMap::new(); n],
            ..Types::default()
        };
        // Written bases, in order.
        let files: Vec<Option<FileTypes>> = per_file(n, |fi| {
            self.files[fi]
                .as_ref()
                .map(|_| self.file_types(fi as FileIdx))
        });
        let mut bases: HashMap<SymRef, Vec<Mro>> = HashMap::new();
        for (fi, ft) in files.into_iter().enumerate() {
            let Some(ft) = ft else { continue };
            for c in ft.classes {
                bases.entry(c).or_default();
            }
            for (c, b) in ft.bases {
                bases.entry(c).or_default().push(b);
            }
            for (s, bi) in ft.returns {
                t.returns.entry(s).or_insert(bi);
            }
            t.globals[fi] = ft.globals;
        }
        // Orders, bases first (iteratively, with a guard against cycles).
        let mut keys: Vec<SymRef> = bases.keys().copied().collect();
        keys.sort_unstable();
        for &k in &keys {
            self.mro_of(k, &bases, &mut t.mro, &mut Vec::new());
        }
        // Fields: typed per file in parallel, merged in file order.
        let fields: Vec<Vec<(SymRef, String, Option<SymRef>)>> = per_file(n, |fi| {
            if self.files[fi].is_none() {
                return Vec::new();
            }
            let f = repo.file(fi as FileIdx);
            f.refs
                .bindings
                .iter()
                .filter(|b| b.kind == BindingKind::Field)
                .filter_map(|b| {
                    let owner = field_owner(f, b.scope)?;
                    let owner = SymRef {
                        file: fi as FileIdx,
                        sym: owner,
                    };
                    Some((owner, b.name.clone(), self.type_of(f, b)))
                })
                .collect()
        });
        for (owner, name, ty) in fields.into_iter().flatten() {
            t.fields
                .entry((owner, name))
                .and_modify(|x| {
                    if *x != ty {
                        *x = None;
                    }
                })
                .or_insert(ty);
        }
        t
    }

    /// The parts of [`Types`] one file gives: its classes, their written
    /// bases in order, the `Return` bindings and the module-level names.
    fn file_types(&self, fi: FileIdx) -> FileTypes {
        let f = self.repo.file(fi);
        let mut out = FileTypes::default();
        for (si, s) in f.symbols.iter().enumerate() {
            if is_class(s.kind) {
                out.classes.push(SymRef {
                    file: fi,
                    sym: si as u32,
                });
            }
        }
        for r in f.refs.refs.iter().filter(|r| r.kind == RefKind::Inherit) {
            let Some(c) = r.scope.filter(|&s| (s as usize) < f.symbols.len()) else {
                continue;
            };
            if !is_class(f.symbols[c as usize].kind) {
                continue;
            }
            if r.qualifier.is_empty() && r.name == "object" {
                continue;
            }
            let own = SymRef { file: fi, sym: c };
            let b = match self.type_named(fi, &r.qualifier, &r.name, Some(c)) {
                // `class Field(Field)`: the base is the imported name the
                // class shadows.
                Some(s) if s == own => match self.imported_class(fi, &r.name) {
                    Some(s) => Mro::Class(s),
                    None => Mro::Unknown,
                },
                Some(s) => Mro::Class(s),
                None => Mro::Unknown,
            };
            out.bases.push((own, b));
        }
        // Returns and module-level names.
        let mut seen: HashMap<&str, Option<u32>> = HashMap::new();
        for (bi, b) in f.refs.bindings.iter().enumerate() {
            let bi = bi as u32;
            if b.kind == BindingKind::Return {
                if let Some(s) = b.scope.filter(|&s| (s as usize) < f.symbols.len()) {
                    out.returns.push((SymRef { file: fi, sym: s }, bi));
                }
                continue;
            }
            if matches!(b.kind, BindingKind::Param | BindingKind::Field)
                || !module_level(f, b.scope)
            {
                continue;
            }
            seen.entry(b.name.as_str())
                .and_modify(|x| *x = None)
                .or_insert((!b.type_name.is_empty()).then_some(bi));
        }
        out.globals = seen
            .into_iter()
            .filter_map(|(k, v)| v.map(|v| (k.to_owned(), v)))
            .collect();
        out
    }

    fn mro_of(
        &self,
        c: SymRef,
        bases: &HashMap<SymRef, Vec<Mro>>,
        memo: &mut HashMap<SymRef, Option<Vec<Mro>>>,
        stack: &mut Vec<SymRef>,
    ) -> Option<Vec<Mro>> {
        if let Some(m) = memo.get(&c) {
            return m.clone();
        }
        if stack.contains(&c) || stack.len() > 64 {
            return None;
        }
        stack.push(c);
        let own = bases.get(&c).cloned().unwrap_or_default();
        let mut seqs = Vec::new();
        let mut ok = true;
        for b in &own {
            match b {
                Mro::Class(s) => match self.mro_of(*s, bases, memo, stack) {
                    Some(m) => seqs.push(m),
                    None => ok = false,
                },
                Mro::Unknown => seqs.push(vec![Mro::Unknown]),
            }
        }
        stack.pop();
        let r = if ok {
            seqs.push(own);
            c3(Mro::Class(c), seqs)
        } else {
            None
        };
        memo.insert(c, r.clone());
        r
    }

    /// A class named `qualifier.name` as a type use in file `i` at
    /// `scope`: a top-level class, an import, a class of an enclosing
    /// class, or the only class of that name in the file.
    pub(super) fn type_named(
        &self,
        i: FileIdx,
        qualifier: &str,
        name: &str,
        scope: Option<u32>,
    ) -> Option<SymRef> {
        let f = self.repo.file(i);
        let r = Reference {
            kind: RefKind::TypeUse,
            name: name.to_owned(),
            qualifier: qualifier.to_owned(),
            scope,
            line: 0,
            col: 0,
        };
        let s = match self.resolve_qualified(i, f, &r) {
            Resolution::One(Target::Symbol(s)) => Some(s),
            _ if qualifier.is_empty() => {
                // Same file: an enclosing class's nested class, else the only
                // class of that name.
                let mut st = Stack::new();
                match self.name_def(i, name, scope, &mut st) {
                    Def::Sym(s) => Some(s),
                    // Imported from outside, a module: not a class here.
                    Def::Outside | Def::Mod(_) | Def::Ns(_) => None,
                    Def::Missing(_) | Def::Unresolved => {
                        let v: Vec<u32> = f
                            .symbols
                            .iter()
                            .enumerate()
                            .filter(|(_, s)| s.name == name && is_class(s.kind))
                            .map(|(k, _)| k as u32)
                            .collect();
                        match v.as_slice() {
                            [one] => Some(SymRef { file: i, sym: *one }),
                            _ => None,
                        }
                    }
                }
            }
            _ => None,
        }?;
        is_class(self.repo.symbol(s).kind).then_some(s)
    }

    /// The class the written type of `b` names. The first parameter of a
    /// method, and any type named like a class enclosing the binding, is
    /// that class.
    pub(super) fn type_of(&self, f: &FileInput, b: &TypeBinding) -> Option<SymRef> {
        if b.type_name.is_empty() {
            return None;
        }
        let i = self.idx(f)?;
        // A type name the function binds itself (`User = get_user_model()`)
        // is a value, not a class. Annotations of parameters and returns are
        // evaluated where the function is defined.
        let head = b
            .type_qualifier
            .split('.')
            .next()
            .filter(|h| !h.is_empty())
            .unwrap_or(&b.type_name);
        if matches!(b.kind, BindingKind::Local | BindingKind::Constructed)
            && in_function_scope(f, b.scope, head)
        {
            return None;
        }
        if b.type_qualifier.is_empty() {
            let mut cur = b.scope.filter(|&s| (s as usize) < f.symbols.len());
            let mut hops = 0;
            while let Some(c) = cur {
                let s = &f.symbols[c as usize];
                if is_class(s.kind) && s.name == b.type_name {
                    return Some(SymRef { file: i, sym: c });
                }
                cur = s.parent.filter(|&p| (p as usize) < f.symbols.len());
                hops += 1;
                if hops > 64 {
                    break;
                }
            }
        }
        self.type_named(i, &b.type_qualifier, &b.type_name, b.scope)
    }

    /// Attribute `name` of class `c`, through its method resolution order.
    fn field(&self, c: SymRef, name: &str) -> Option<SymRef> {
        for m in self.types.mro.get(&c)?.as_ref()? {
            match m {
                Mro::Unknown => return None,
                Mro::Class(x) => {
                    if let Some(t) = self.types.fields.get(&(*x, name.to_owned())) {
                        return *t;
                    }
                }
            }
        }
        None
    }

    /// Method `name` of class `c` in method resolution order, skipping the
    /// first `skip` entries (1 for `super()`).
    pub(super) fn method(&self, c: SymRef, name: &str, skip: usize) -> Option<SymRef> {
        for m in self.types.mro.get(&c)?.as_ref()?.iter().skip(skip) {
            match m {
                Mro::Unknown => return None,
                Mro::Class(x) => {
                    if let Some(s) = self.class_member(*x, name) {
                        let k = self.repo.symbol(s).kind;
                        return matches!(k, SymbolKind::Method | SymbolKind::Function).then_some(s);
                    }
                }
            }
        }
        None
    }

    /// The class a value named `name` has at reference `r` of file `i`: a
    /// binding in the function, else a module-level one of this file or of
    /// the module an import leads to. `Err` when the name is bound in the
    /// function with no usable type (the step gives up).
    fn value_type(
        &self,
        i: FileIdx,
        f: &FileInput,
        r: &Reference,
        name: &str,
    ) -> Result<Option<SymRef>, ()> {
        match binding_at(f, r, name) {
            // Q31: a constructed local counts only when it is the name's one
            // binding in its function (not `x = A()` in one branch and
            // `x = f()` in another).
            Bound::Typed(b)
                if b.kind == BindingKind::Constructed
                    && f.refs
                        .bindings
                        .iter()
                        .filter(|o| {
                            o.name == b.name
                                && o.scope == b.scope
                                && o.kind != BindingKind::Field
                                && o.kind != BindingKind::Return
                        })
                        .count()
                        > 1 =>
            {
                return Err(());
            }
            Bound::Typed(b) => return Ok(self.type_of(f, b)),
            Bound::Untyped => return Err(()),
            Bound::Unbound => {}
        }
        if name == "self" || name == "cls" {
            return Ok(None);
        }
        // A function-local import, or a module-level name.
        Ok(self
            .global_of(i, name, r.scope, 0)
            .and_then(|(g, n)| self.global_type(g, &n)))
    }

    /// The module-level name `name` stands for in file `f` at `scope`: the
    /// file and the name as that file binds it, followed through
    /// `from m import n [as x]` (aliases included) and module-level
    /// constants. `None` for anything else (a star import, a module, a
    /// symbol that is not a constant).
    fn global_of(
        &self,
        f: FileIdx,
        name: &str,
        scope: Option<u32>,
        depth: usize,
    ) -> Option<(FileIdx, String)> {
        if depth > 20 {
            return None;
        }
        let pf = self.pf(f)?;
        let file = self.repo.file(f);
        if let Some(&i) = pf.top.get(name) {
            return (file.symbols[i as usize].kind == SymbolKind::Constant)
                .then(|| (f, name.to_owned()));
        }
        if let Some(bs) = pf.binds.get(name) {
            for b in bs {
                let visible = match b.scope {
                    None => true,
                    Some(s) => Self::encloses(file, s, scope),
                };
                if !visible {
                    continue;
                }
                let BindKind::Name(ni) = b.kind else {
                    return None;
                };
                let imp = &file.refs.imports[b.imp as usize];
                let mr = self.module_of(f, imp);
                let (Some(M::File(g)), false) = (mr.target, mr.likely) else {
                    return None;
                };
                return self.global_of(g, &imp.names[ni as usize].name, None, depth + 1);
            }
        }
        self.types
            .globals
            .get(f as usize)?
            .contains_key(name)
            .then(|| (f, name.to_owned()))
    }

    /// The class an import of `name` at module level of file `f` leads to
    /// (for `class Field(Field)`).
    fn imported_class(&self, f: FileIdx, name: &str) -> Option<SymRef> {
        let mut st = Stack::new();
        for b in self
            .pf(f)?
            .binds
            .get(name)?
            .iter()
            .filter(|b| b.scope.is_none())
        {
            if let Def::Sym(s) = self.eval(f, b, &mut st) {
                return is_class(self.repo.symbol(s).kind).then_some(s);
            }
        }
        None
    }

    fn global_type(&self, g: FileIdx, name: &str) -> Option<SymRef> {
        let b = *self.types.globals.get(g as usize)?.get(name)?;
        let file = self.repo.file(g);
        self.type_of(file, file.refs.bindings.get(b as usize)?)
    }

    /// The receiver step for call `r` (see the module text). `None` when
    /// it does not apply or gives up.
    pub(super) fn resolve_typed_call(
        &self,
        i: FileIdx,
        f: &FileInput,
        r: &Reference,
    ) -> Option<SymRef> {
        if r.kind != RefKind::Call {
            return None;
        }
        let q = r.qualifier.trim();
        if q.ends_with(')') {
            if let Some(c) = self.super_class(f, r, q) {
                return self.method(c, &r.name, 1);
            }
            return self.chain(i, f, r, q);
        }
        let segs = receiver_path(q)?;
        let mut ty = match self.value_type(i, f, r, segs[0]) {
            Ok(Some(t)) => t,
            Err(()) => return None,
            Ok(None) => {
                // A class named by the first segment (`Model.objects.get()`),
                // only when a field follows.
                if segs.len() < 2 || binding_at(f, r, segs[0]) != Bound::Unbound {
                    return None;
                }
                self.type_named(i, "", segs[0], r.scope)?
            }
        };
        for seg in &segs[1..] {
            ty = self.field(ty, seg)?;
        }
        self.method(ty, &r.name, 0)
    }

    /// The enclosing class for `super()` and `super(C, self)` naming it.
    fn super_class(&self, f: &FileInput, r: &Reference, q: &str) -> Option<SymRef> {
        let args = q.strip_prefix("super(")?.strip_suffix(')')?.trim();
        let i = self.idx(f)?;
        let c = Self::enclosing_class(f, r.scope)?;
        if !args.is_empty() {
            let first = args.split(',').next()?.trim();
            if first != f.symbols[c as usize].name {
                return None;
            }
        }
        Some(SymRef { file: i, sym: c })
    }

    /// `a.b().c()`, `Foo().c()`: the link before, then the call on its type.
    fn chain(&self, i: FileIdx, f: &FileInput, r: &Reference, q: &str) -> Option<SymRef> {
        if q.len() >= atlas_core::refs::MAX_QUALIFIER_BYTES || q.matches(')').count() > MAX_CHAIN {
            return None;
        }
        let (prev, name, after_try) = split_chain(q)?;
        if after_try {
            return None;
        }
        let link = Reference {
            kind: RefKind::Call,
            name: name.to_owned(),
            qualifier: prev.to_owned(),
            ..r.clone()
        };
        let target = match self.resolve_typed_call(i, f, &link) {
            Some(s) => Some(s),
            None => match self.resolve_qualified(i, f, &link) {
                Resolution::One(Target::Symbol(s)) => Some(s),
                Resolution::None if prev.is_empty() => {
                    // A class or function this file defines.
                    let mut st = Stack::new();
                    match self.name_def(i, name, r.scope, &mut st) {
                        Def::Sym(s) => Some(s),
                        _ => None,
                    }
                }
                _ => None,
            },
        }?;
        let sym = self.repo.symbol(target);
        let ty = match sym.kind {
            SymbolKind::Class => target,
            SymbolKind::Function | SymbolKind::Method => {
                let b = *self.types.returns.get(&target)?;
                let file = self.repo.file(target.file);
                self.type_of(file, file.refs.bindings.get(b as usize)?)?
            }
            _ => return None,
        };
        self.method(ty, &r.name, 0)
    }
}

/// Whether `name` is bound (parameter or local) in function `scope` or a
/// function enclosing it.
fn in_function_scope(f: &FileInput, scope: Option<u32>, name: &str) -> bool {
    let mut chain = Vec::new();
    let mut cur = scope.filter(|&s| (s as usize) < f.symbols.len());
    while let Some(c) = cur {
        if chain.contains(&c) || chain.len() > 64 {
            break;
        }
        let s = &f.symbols[c as usize];
        if matches!(s.kind, SymbolKind::Function | SymbolKind::Method) {
            chain.push(c);
        }
        cur = s.parent.filter(|&p| (p as usize) < f.symbols.len());
    }
    f.refs.bindings.iter().any(|b| {
        b.name == name
            && matches!(
                b.kind,
                BindingKind::Param | BindingKind::Local | BindingKind::Constructed
            )
            && b.scope.is_some_and(|s| chain.contains(&s))
    })
}

/// Whether a binding scoped to `scope` is at module level (the parser
/// gives module-level bindings no scope).
fn module_level(_f: &FileInput, scope: Option<u32>) -> bool {
    scope.is_none()
}

/// The class a field binding belongs to: its scope when that is a class,
/// else the class holding its scope (`__init__`).
fn field_owner(f: &FileInput, scope: Option<u32>) -> Option<u32> {
    let s = scope.filter(|&s| (s as usize) < f.symbols.len())?;
    let sym = &f.symbols[s as usize];
    if is_class(sym.kind) {
        return Some(s);
    }
    let p = sym.parent.filter(|&p| (p as usize) < f.symbols.len())?;
    is_class(f.symbols[p as usize].kind).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u32) -> Mro {
        Mro::Class(SymRef { file: 0, sym: n })
    }

    #[test]
    fn c3_orders_diamonds() {
        // class D(B, C); B(A); C(A)
        let a = vec![s(0)];
        let b = vec![s(1), s(0)];
        let c = vec![s(2), s(0)];
        assert_eq!(
            c3(s(3), vec![b.clone(), c.clone(), vec![s(1), s(2)]]),
            Some(vec![s(3), s(1), s(2), s(0)])
        );
        let _ = a;
        // Inconsistent: class X(A, B) with B(A).
        assert_eq!(c3(s(4), vec![vec![s(0)], b, vec![s(0), s(1)]]), None);
        // Unknown bases stay where they are written.
        assert_eq!(
            c3(s(5), vec![vec![Mro::Unknown], c, vec![Mro::Unknown, s(2)]]),
            Some(vec![s(5), Mro::Unknown, s(2), s(0)])
        );
    }
}
