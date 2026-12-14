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
//!   through a namespace import. Generic parameters and anything outside
//!   the repository are unknown. As a receiver's, a field's or a return
//!   type (not a supertype), a type alias (`type A = ..`) counts too: its
//!   fields are the property signatures of an object type that is its
//!   whole value (`type A = { scene: Scene }`, story #419); any other
//!   alias has no fields or methods, so a call through it gives up.
//! - An indexed access type `A["x"]["y"]` (story #419) is the type of
//!   field `x` of `A`, then of field `y` of that, each written in the
//!   source; a key is looked up on the type, then level by level on its
//!   supertypes, and the nearest level that declares it (a field or a
//!   method) must declare it once. A field whose
//!   written type is an indexed access ending in a method of the base
//!   (`scrollToContent: App["scrollToContent"]`) is that method: a call of
//!   the field calls it. Field types of this kind are found once every
//!   plain field is known, in node id order, following other such fields
//!   (a cycle, an unknown key or two declarations that disagree leave the
//!   field unknown; a lookup more than [`MAX_LOOKUP`] fields of this kind
//!   deep gives up without deciding the fields on its way, so each is
//!   tried again from its own start). A parameter's, local's or return type written this way
//!   follows plain and such fields alike, but never ends in a method.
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

use std::collections::{BTreeMap, HashMap};

use atlas_core::{BindingKind, RefKind, Reference, SymbolKind, TypeBinding};

use super::{DEFAULT_KEY, Found, TsPrepared, first_segment, is_js};
use crate::core::receiver::{Bound, MAX_DEPTH, receiver_path, resolve_receiver_from, scope_chain};
use crate::core::{
    Binding, Bindings, FileIdx, FileInput, Prepared, ReceiverHooks, Repo, Resolution, SymRef,
    TypeGraph, resolve_chain,
};

fn is_type(k: SymbolKind) -> bool {
    matches!(k, SymbolKind::Class | SymbolKind::Interface)
}

/// How many indexed access fields one lookup follows through others
/// before it gives up.
pub(super) const MAX_LOOKUP: usize = 32;

/// The keys of an indexed access type as the parse writes its name
/// (`[x][y]`), or `None` for any other name.
fn lookup_keys(name: &str) -> Option<Vec<&str>> {
    let inner = name.strip_prefix('[')?.strip_suffix(']')?;
    let keys: Vec<&str> = inner.split("][").collect();
    keys.iter()
        .all(|k| !k.is_empty() && !k.contains(['[', ']']))
        .then_some(keys)
}

/// The written base type of an indexed access type: (qualifier, name) of
/// its whole path (`a.A` gives (`a`, `A`)).
fn lookup_base(path: &str) -> (&str, &str) {
    path.rsplit_once('.').unwrap_or(("", path))
}

/// What a member of a type is, for an indexed access type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Member {
    Type(SymRef),
    Method(SymRef),
    Unknown,
}

/// An indexed access field waiting for the plain fields: its base type
/// (resolved in its own file) and keys.
struct Pending {
    base: Option<SymRef>,
    keys: Vec<String>,
}

/// Where a pending field stands while the lookups run.
#[derive(Clone, Copy)]
enum Mark {
    Busy,
    Done(Member),
}

/// What the receiver step knows of the run, built once in `prepare`.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Types {
    pub graph: TypeGraph,
    /// Each function's or method's declared return type, resolved.
    pub returns: HashMap<SymRef, SymRef>,
    /// Fields whose written type is an indexed access ending in a method
    /// (`f: App["m"]`): calling the field calls that method (story #419).
    pub methods: HashMap<(SymRef, String), SymRef>,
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
        // Indexed access fields, by (owner, name), in declaration order.
        let mut pending: HashMap<(SymRef, String), Vec<Pending>> = HashMap::new();
        // Return types in declaration order; an indexed access one is
        // followed once the fields are known.
        let mut returns: Vec<(SymRef, Result<SymRef, Pending>)> = Vec::new();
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
                if let Some(sup) = h.resolve_type(&r.qualifier, &r.name, false) {
                    t.graph.add_super(SymRef { file: fi, sym: s }, sup);
                }
            }
            for b in &f.refs.bindings {
                match b.kind {
                    BindingKind::Field => {
                        let alias = alias_owner(f, b).map(|sym| SymRef { file: fi, sym });
                        if let Some(keys) = lookup_keys(&b.type_name) {
                            let owner = alias.or_else(|| {
                                crate::core::receiver::field_owner(f, b.scope)
                                    .map(|sym| SymRef { file: fi, sym })
                            });
                            let Some(owner) = owner else {
                                continue;
                            };
                            let (q, name) = lookup_base(&b.type_qualifier);
                            pending
                                .entry((owner, b.name.clone()))
                                .or_default()
                                .push(Pending {
                                    base: h.resolve_type(q, name, true),
                                    keys: keys.into_iter().map(str::to_owned).collect(),
                                });
                        } else if let Some(owner) = alias {
                            t.graph.add_field_type(owner, &b.name, h.type_of(f, b));
                        } else {
                            t.graph.add_field(fi, f, b, || h.type_of(f, b));
                        }
                    }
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
                        let at = SymRef { file: fi, sym: s };
                        if let Some(keys) = lookup_keys(&b.type_name) {
                            let (q, name) = lookup_base(&b.type_qualifier);
                            returns.push((
                                at,
                                Err(Pending {
                                    base: h.resolve_type(q, name, true),
                                    keys: keys.into_iter().map(str::to_owned).collect(),
                                }),
                            ));
                        } else if let Some(ty) = h.type_of(f, b) {
                            returns.push((at, Ok(ty)));
                        }
                    }
                    _ => {}
                }
            }
        }
        t.graph.finish(repo);
        self.lookup_fields(&mut t, pending);
        for (f, ty) in returns {
            let ty = match ty {
                Ok(ty) => Some(ty),
                Err(p) => p.base.and_then(|mut ty| {
                    for k in &p.keys {
                        ty = t.graph.field(ty, k)?;
                    }
                    Some(ty)
                }),
            };
            if let Some(ty) = ty {
                t.returns.entry(f).or_insert(ty);
            }
        }
        t
    }

    /// Resolve every pending indexed access field (see the module text)
    /// and record it on `t`.
    fn lookup_fields(&self, t: &mut Types, pending: HashMap<(SymRef, String), Vec<Pending>>) {
        if pending.is_empty() {
            return;
        }
        let repo = self.repo;
        let mut keys: Vec<(SymRef, String)> = pending.keys().cloned().collect();
        keys.sort_by(|a, b| {
            (repo.symbol(a.0).id.as_i64(), &a.1).cmp(&(repo.symbol(b.0).id.as_i64(), &b.1))
        });
        let mut l = Lookups {
            p: self,
            graph: &t.graph,
            pending: &pending,
            marks: BTreeMap::new(),
        };
        let found: Vec<((SymRef, String), Member)> = keys
            .into_iter()
            .map(|k| {
                let m = l.pending_member(&k, 0, &mut false);
                (k, m)
            })
            .collect();
        for ((owner, name), m) in found {
            match m {
                Member::Type(ty) => t.graph.add_field_type(owner, &name, Some(ty)),
                Member::Unknown => t.graph.add_field_type(owner, &name, None),
                Member::Method(f) => {
                    t.methods.insert((owner, name), f);
                }
            }
        }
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

/// The type alias a field binding of `f` is scoped to, if any.
fn alias_owner(f: &FileInput, b: &TypeBinding) -> Option<u32> {
    let s = b.scope.filter(|&s| (s as usize) < f.symbols.len())?;
    (f.symbols[s as usize].kind == SymbolKind::Type).then_some(s)
}

/// The indexed access lookups of one build: the plain fields are all in
/// `graph`; the pending ones are resolved on demand and marked.
struct Lookups<'l, 'a> {
    p: &'l TsPrepared<'a>,
    graph: &'l crate::core::TypeGraph,
    pending: &'l HashMap<(SymRef, String), Vec<Pending>>,
    marks: BTreeMap<(SymRef, String), Mark>,
}

impl Lookups<'_, '_> {
    /// What pending field `k` is: every declaration's lookup must agree
    /// with the others and with a plain field of the same name on the
    /// same type. `depth` counts the pending fields followed to get here.
    /// A lookup cut off at [`MAX_LOOKUP`] sets `cut`; then neither it nor
    /// any field waiting on it is marked, so from another start (in node id
    /// order, the next key) it is looked up again.
    fn pending_member(&mut self, k: &(SymRef, String), depth: usize, cut: &mut bool) -> Member {
        match self.marks.get(k) {
            Some(Mark::Done(m)) => return *m,
            Some(Mark::Busy) => return Member::Unknown,
            None => {}
        }
        if depth > MAX_LOOKUP {
            *cut = true;
            return Member::Unknown;
        }
        let Some(decls) = self.pending.get(k) else {
            return Member::Unknown;
        };
        self.marks.insert(k.clone(), Mark::Busy);
        let mut mine = false;
        let mut all: Vec<Member> = Vec::new();
        if let Some(plain) = self.graph.own_field(k.0, &k.1) {
            all.push(plain.map_or(Member::Unknown, Member::Type));
        }
        for d in decls {
            let m = match d.base {
                Some(base) => self.walk(base, &d.keys, depth, &mut mine),
                None => Member::Unknown,
            };
            all.push(m);
        }
        let m = match all.split_first() {
            Some((first, rest)) if rest.iter().all(|x| x == first) => *first,
            _ => Member::Unknown,
        };
        if mine {
            *cut = true;
            self.marks.remove(k);
        } else {
            self.marks.insert(k.clone(), Mark::Done(m));
        }
        m
    }

    /// The member `keys` reach from type `t`: each key but the last must
    /// be a field with a known type.
    fn walk(&mut self, mut t: SymRef, keys: &[String], depth: usize, cut: &mut bool) -> Member {
        let Some((last, path)) = keys.split_last() else {
            return Member::Unknown;
        };
        for k in path {
            match self.member(t, k, depth, cut) {
                Member::Type(n) => t = n,
                _ => return Member::Unknown,
            }
        }
        self.member(t, last, depth, cut)
    }

    /// Member `name` of `t`: at the nearest level of `t` and its
    /// supertypes that declares the name, its field (plain or pending) or
    /// its one method; two declarations at that level give up.
    fn member(&mut self, t: SymRef, name: &str, depth: usize, cut: &mut bool) -> Member {
        let mut seen = std::collections::HashSet::from([t]);
        let mut level = vec![t];
        for _ in 0..=MAX_DEPTH {
            let mut here: Vec<Member> = Vec::new();
            for &x in &level {
                let k = (x, name.to_owned());
                if self.pending.contains_key(&k) {
                    here.push(self.pending_member(&k, depth + 1, cut));
                } else if let Some(plain) = self.graph.own_field(x, name) {
                    here.push(plain.map_or(Member::Unknown, Member::Type));
                }
                here.extend(
                    symbol_methods(self.p.repo, x, name)
                        .into_iter()
                        .map(Member::Method),
                );
            }
            here.dedup();
            match here.as_slice() {
                [] => {}
                [m] => return *m,
                _ => return Member::Unknown,
            }
            let mut n = Vec::new();
            for &x in &level {
                for &y in self.graph.supers(x) {
                    if seen.insert(y) {
                        n.push(y);
                    }
                }
            }
            if n.is_empty() {
                break;
            }
            level = n;
        }
        Member::Unknown
    }
}

/// The methods named `name` that type `t`'s own body declares (an arrow
/// function property is a function symbol).
fn symbol_methods(repo: &Repo, t: SymRef, name: &str) -> Vec<SymRef> {
    let f = repo.file(t.file);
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
    /// written) means in this file; with `alias`, a type alias too.
    fn resolve_type(&self, q: &str, name: &str, alias: bool) -> Option<SymRef> {
        let is_type = |k: SymbolKind| is_type(k) || (alias && k == SymbolKind::Type);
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
                return self.default_type(*t, name, alias);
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
    /// gives: its exported type of that name, else its only exported type;
    /// with `alias` and no such type, its type alias of that name.
    fn default_type(&self, t: FileIdx, name: &str, alias: bool) -> Option<SymRef> {
        if let Some(s) = self.default_class(t, name) {
            return Some(s);
        }
        let f = self.repo().file(t);
        if !alias {
            return None;
        }
        let v: Vec<u32> = f
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| s.parent.is_none() && s.kind == SymbolKind::Type && s.name == name)
            .map(|(i, _)| i as u32)
            .collect();
        match v.as_slice() {
            [i] => Some(SymRef { file: t, sym: *i }),
            _ => None,
        }
    }

    fn default_class(&self, t: FileIdx, name: &str) -> Option<SymRef> {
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
        if let Some(keys) = lookup_keys(&b.type_name) {
            // Fields only: a binding of a method's type is not a receiver.
            let (q, name) = lookup_base(&b.type_qualifier);
            let mut t = self.resolve_type(q, name, true)?;
            for k in keys {
                t = self.p.types.graph.field(t, k)?;
            }
            return Some(t);
        }
        self.resolve_type(&b.type_qualifier, &b.type_name, true)
    }

    fn own_methods(&self, t: SymRef, name: &str) -> Vec<SymRef> {
        let mut v = symbol_methods(self.repo(), t, name);
        if let Some(&m) = self.p.types.methods.get(&(t, name.to_owned())) {
            v.push(m);
        }
        v
    }

    fn return_type(&self, f: SymRef, after_try: bool) -> Option<SymRef> {
        if after_try {
            return None;
        }
        self.p.types.returns.get(&f).copied()
    }
}
