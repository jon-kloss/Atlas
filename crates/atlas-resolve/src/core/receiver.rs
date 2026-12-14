//! Calls on values through the receiver's written type (SDD 18.3: "Method
//! calls resolve through the receiver's declared or annotated type when one
//! is in scope. Calls through interfaces link to the interface method, with
//! possible edges to each implementation.").
//!
//! The language-neutral part, called by a language resolver for a call
//! whose qualifier is a receiver (`x`, `self.cache`, `this.store`):
//!
//! 1. Split the qualifier on `.` into the receiver and a field path
//!    (`self.cache.get()` is receiver `self`, field `cache`, method `get`).
//!    A qualifier that ends in a call (`a.b().c()`, `a.b()?.c()`) is a
//!    chain instead: see [`resolve_chain`]. Anything else (an index, a
//!    literal) gives up.
//! 2. Find the binding of the receiver in the call's scope, innermost
//!    first: the last binding of that name that holds at the call's line
//!    (a typed local from the line after its statement). A binding with no
//!    written type gives up, so does a constructed one when another typed
//!    binding of the name comes before the call in that scope.
//! 3. Resolve the binding's type with the language ([`ReceiverHooks`]).
//! 4. Follow each field through [`TypeGraph`]'s field types (on the type or
//!    its supertypes); an unknown field gives up.
//! 5. Find the method on the type, else on its supertypes, breadth first
//!    to depth [`MAX_DEPTH`]; two matches at one level give up.
//! 6. One `Calls` edge at Resolved. When the receiver's type is itself a
//!    trait or interface, also one at Possible to the same-named method of
//!    each type that implements or extends it, within the candidate cap.
//!
//! Every give-up returns [`Resolution::None`], so the reference goes on to
//! the fallbacks exactly as without this step.
//!
//! Chains ([`resolve_chain`]): for a call whose qualifier ends in a call,
//! the previous link is resolved as a call of its own (by the language,
//! so a chain resolves link by link, up to [`MAX_CHAIN`] links). When it
//! resolves to one function or method whose declared return type the
//! language knows ([`ReceiverHooks::return_type`]; with `?` after the
//! link, the type after `?`), the call is looked up on that type as in
//! steps 5 and 6. A link that does not resolve, resolves to several
//! targets, or has no known return type gives up, and so does a qualifier
//! as long as the qualifier cap (it may have been cut after a link).

use std::collections::{HashMap, HashSet};

use atlas_core::{BindingKind, RefKind, Reference, SymbolKind, TypeBinding};

use super::input::{FileIdx, FileInput, Repo, SymRef};
use super::resolver::{Resolution, Target};

/// How far supertypes and implementations are followed.
pub const MAX_DEPTH: usize = 10;

/// The most links of a chain followed. A qualifier is capped at
/// [`atlas_core::refs::MAX_QUALIFIER_BYTES`], which holds about this many
/// `.x()` links.
pub const MAX_CHAIN: usize = 64;

/// What a language tells the receiver step.
pub trait ReceiverHooks {
    /// The type symbol (struct, enum, class, trait, interface) the written
    /// type of binding `b` in file `file` names, resolved as a type
    /// reference in that file; `None` when unknown, outside the repository
    /// or ambiguous.
    fn type_of(&self, file: &FileInput, b: &TypeBinding) -> Option<SymRef>;

    /// The methods named `name` declared on type `t` itself, not its
    /// supertypes.
    fn own_methods(&self, t: SymRef, name: &str) -> Vec<SymRef>;

    /// The methods named `name` of `t` that implement interface or trait
    /// `iface`'s method (for the Possible edges of a call through
    /// `iface`). By default every one of [`ReceiverHooks::own_methods`].
    fn implementations(&self, t: SymRef, iface: SymRef, name: &str) -> Vec<SymRef> {
        let _ = iface;
        self.own_methods(t, name)
    }

    /// The type symbol a call of function or method `f` gives, from its
    /// declared return type; with `after_try`, the type after `?` (`T` of
    /// a declared `Result<T, E>`). `None` when unknown. By default none:
    /// chains are not followed.
    fn return_type(&self, f: SymRef, after_try: bool) -> Option<SymRef> {
        let _ = (f, after_try);
        None
    }
}

/// Whether symbols of kind `k` dispatch to implementations.
fn is_interface(k: SymbolKind) -> bool {
    matches!(k, SymbolKind::Trait | SymbolKind::Interface)
}

fn is_type(k: SymbolKind) -> bool {
    matches!(
        k,
        SymbolKind::Struct
            | SymbolKind::Enum
            | SymbolKind::Class
            | SymbolKind::Trait
            | SymbolKind::Interface
    )
}

/// Supertypes, implementations and field types of a whole run, built once
/// in a language resolver's `prepare`.
#[derive(Debug, Default, PartialEq)]
pub struct TypeGraph {
    supers: HashMap<SymRef, Vec<SymRef>>,
    subs: HashMap<SymRef, Vec<SymRef>>,
    /// (owner type, field name) to the field's type; `None` when two
    /// declarations disagree or the type is unknown.
    fields: HashMap<(SymRef, String), Option<SymRef>>,
}

impl TypeGraph {
    /// Record that `sub` implements or extends `sup` (a resolved `Inherits`).
    pub fn add_super(&mut self, sub: SymRef, sup: SymRef) {
        if sub == sup {
            return;
        }
        self.supers.entry(sub).or_default().push(sup);
        self.subs.entry(sup).or_default().push(sub);
    }

    /// Record every field binding of `repo`'s files that `take` accepts
    /// (one language's files), with its type resolved by `hooks`. A field's
    /// owner is the type its binding is scoped to, or the type holding the
    /// method it is scoped to (`self.x = ...` in Python's `__init__`).
    pub fn add_fields(
        &mut self,
        repo: &Repo,
        hooks: &dyn ReceiverHooks,
        take: impl Fn(&FileInput) -> bool,
    ) {
        for (fi, f) in repo.files().iter().enumerate() {
            if !take(f) {
                continue;
            }
            for b in f
                .refs
                .bindings
                .iter()
                .filter(|b| b.kind == BindingKind::Field)
            {
                self.add_field(fi as FileIdx, f, b, || hooks.type_of(f, b));
            }
        }
    }

    /// Record one field binding `b` of file `f` (index `file`), with the
    /// type `ty` gives, as [`TypeGraph::add_fields`] does: for a language
    /// whose types resolve with more than the file at hand.
    pub fn add_field(
        &mut self,
        file: FileIdx,
        f: &FileInput,
        b: &TypeBinding,
        ty: impl FnOnce() -> Option<SymRef>,
    ) {
        if b.kind != BindingKind::Field {
            return;
        }
        let Some(owner) = field_owner(f, b.scope) else {
            return;
        };
        let owner = SymRef { file, sym: owner };
        self.add_field_type(owner, &b.name, ty());
    }

    /// Record that field `name` of type `owner` has type `ty` (`None` when
    /// unknown), for a field whose owner the language finds itself (a
    /// TypeScript type alias of an object type). Two declarations that
    /// disagree leave the field unknown.
    pub fn add_field_type(&mut self, owner: SymRef, name: &str, ty: Option<SymRef>) {
        self.fields
            .entry((owner, name.to_owned()))
            .and_modify(|t| {
                if *t != ty {
                    *t = None;
                }
            })
            .or_insert(ty);
    }

    /// The type recorded for field `name` declared on `t` itself: `None`
    /// when `t` declares no such field, `Some(None)` when its type is
    /// unknown.
    pub fn own_field(&self, t: SymRef, name: &str) -> Option<Option<SymRef>> {
        self.fields.get(&(t, name.to_owned())).copied()
    }

    /// Sort every list by node id and drop repeats, so lookups do not
    /// depend on input or thread order.
    pub fn finish(&mut self, repo: &Repo) {
        let key = |s: &SymRef| repo.symbol(*s).id.as_i64();
        for v in self.supers.values_mut().chain(self.subs.values_mut()) {
            v.sort_unstable_by_key(key);
            v.dedup();
        }
    }

    /// The direct supertypes of `t`, in node id order.
    pub fn supers(&self, t: SymRef) -> &[SymRef] {
        self.supers.get(&t).map_or(&[], Vec::as_slice)
    }

    /// The direct implementations and subtypes of `t`, in node id order.
    pub fn subs(&self, t: SymRef) -> &[SymRef] {
        self.subs.get(&t).map_or(&[], Vec::as_slice)
    }

    /// The type of field `name` on `t` or, failing that, its nearest
    /// supertype that declares it.
    pub fn field(&self, t: SymRef, name: &str) -> Option<SymRef> {
        let mut found = None;
        bfs(
            t,
            |x| self.supers(x),
            |x| match self.fields.get(&(x, name.to_owned())) {
                Some(ty) => {
                    found = *ty;
                    true
                }
                None => false,
            },
        );
        found
    }
}

/// Breadth first from `start` along `next`, to [`MAX_DEPTH`], until `stop`
/// returns true for a node.
fn bfs<'g>(
    start: SymRef,
    next: impl Fn(SymRef) -> &'g [SymRef],
    mut stop: impl FnMut(SymRef) -> bool,
) {
    let mut seen = HashSet::from([start]);
    let mut level = vec![start];
    for _ in 0..=MAX_DEPTH {
        for &x in &level {
            if stop(x) {
                return;
            }
        }
        let mut n = Vec::new();
        for &x in &level {
            for &y in next(x) {
                if seen.insert(y) {
                    n.push(y);
                }
            }
        }
        if n.is_empty() {
            return;
        }
        level = n;
    }
}

/// The symbol a field binding belongs to: its scope when that is a type,
/// else the type holding its scope (a method).
pub fn field_owner(f: &FileInput, scope: Option<u32>) -> Option<u32> {
    let s = scope.filter(|&s| (s as usize) < f.symbols.len())?;
    let sym = &f.symbols[s as usize];
    if is_type(sym.kind) {
        return Some(s);
    }
    let p = sym.parent.filter(|&p| (p as usize) < f.symbols.len())?;
    is_type(f.symbols[p as usize].kind).then_some(p)
}

/// A plain name segment of a receiver path (`x`, `self`, `0`, `$el`, a
/// TypeScript private `#store`).
fn is_segment(s: &str) -> bool {
    let s = s.strip_prefix('#').unwrap_or(s);
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// The receiver and field path of qualifier `q`, if it is only plain names
/// joined by `.`.
pub fn receiver_path(q: &str) -> Option<Vec<&str>> {
    let segs: Vec<&str> = q.split('.').collect();
    segs.iter().all(|s| is_segment(s)).then_some(segs)
}

/// The scope `s` and its parents, innermost first.
pub fn scope_chain(f: &FileInput, s: Option<u32>) -> Vec<u32> {
    let mut v = Vec::new();
    let mut cur = s;
    while let Some(c) = cur.filter(|&c| (c as usize) < f.symbols.len()) {
        if v.contains(&c) {
            break;
        }
        v.push(c);
        cur = f.symbols[c as usize].parent;
    }
    v
}

/// Whether bindings of kind `k` bind a name in code (not a field or a
/// function's return type).
fn binds_value(k: BindingKind) -> bool {
    matches!(
        k,
        BindingKind::Param | BindingKind::Local | BindingKind::Constructed
    )
}

/// What a name means at a reference, from the file's bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound<'a> {
    /// No binding of the name in any enclosing scope.
    Unbound,
    /// Bound, but with no usable type: the receiver step gives up.
    Untyped,
    Typed(&'a TypeBinding),
}

/// The binding `name` has at reference `r` of `f` (step 2 above). A
/// parameter or untyped binding counts from its own line, a typed or
/// constructed local from the line after (its line is its statement's
/// last). A constructed binding counts only when no other typed binding of
/// the name comes before the call in that scope.
pub fn binding_at<'a>(f: &FileInput<'a>, r: &Reference, name: &str) -> Bound<'a> {
    let named: Vec<&'a TypeBinding> = f
        .refs
        .bindings
        .iter()
        .filter(|b| b.name == name && binds_value(b.kind))
        .collect();
    if named.is_empty() {
        return Bound::Unbound;
    }
    let holds = |b: &TypeBinding| match b.kind {
        BindingKind::Local | BindingKind::Constructed if !b.type_name.is_empty() => b.line < r.line,
        _ => b.line <= r.line,
    };
    for s in scope_chain(f, r.scope) {
        let mut here = named.iter().filter(|b| b.scope == Some(s)).peekable();
        if here.peek().is_none() {
            continue;
        }
        let before: Vec<&TypeBinding> = here.copied().filter(|b| holds(b)).collect();
        // Source order: the last one that holds at the call.
        let Some(&b) = before.last() else {
            return Bound::Untyped;
        };
        let typed = before.iter().filter(|b| !b.type_name.is_empty()).count();
        if b.type_name.is_empty() || (b.kind == BindingKind::Constructed && typed > 1) {
            return Bound::Untyped;
        }
        return Bound::Typed(b);
    }
    Bound::Unbound
}

/// The receiver step for call `r` of file `f`. See the module text.
pub fn resolve_receiver(
    repo: &Repo,
    hooks: &dyn ReceiverHooks,
    graph: &TypeGraph,
    f: &FileInput,
    r: &Reference,
) -> Resolution {
    if r.kind != RefKind::Call {
        return Resolution::None;
    }
    let Some(segs) = receiver_path(&r.qualifier) else {
        return Resolution::None;
    };
    let Bound::Typed(b) = binding_at(f, r, segs[0]) else {
        return Resolution::None;
    };
    resolve_receiver_from(repo, hooks, graph, f, r, b)
}

/// Steps 3 to 6 of the receiver step for call `r` of file `f` whose
/// receiver (the first segment of its qualifier) has binding `b`, found
/// by the language's own rule (TypeScript looks at the top level too).
pub fn resolve_receiver_from(
    repo: &Repo,
    hooks: &dyn ReceiverHooks,
    graph: &TypeGraph,
    f: &FileInput,
    r: &Reference,
    b: &TypeBinding,
) -> Resolution {
    if r.kind != RefKind::Call {
        return Resolution::None;
    }
    let Some(segs) = receiver_path(&r.qualifier) else {
        return Resolution::None;
    };
    let Some(mut ty) = hooks.type_of(f, b) else {
        return Resolution::None;
    };
    for seg in &segs[1..] {
        match graph.field(ty, seg) {
            Some(t) => ty = t,
            None => return Resolution::None,
        }
    }
    call_on_type(repo, hooks, graph, ty, &r.name)
}

/// The previous link of a chain qualifier: (its qualifier, its name,
/// whether `?` follows it). `a.b(x).c()?` gives (`a.b(x)`, `c`, true);
/// `Foo::new()` gives (`Foo`, `new`, false); `f()` gives (``, `f`,
/// false). A turbofish before the arguments is dropped. `None` when `q`
/// does not end in a call.
pub fn split_chain(q: &str) -> Option<(&str, &str, bool)> {
    let (q, after_try) = match q.strip_suffix('?') {
        Some(q) => (q, true),
        None => (q, false),
    };
    let mut rest = q.strip_suffix(')')?;
    // The matching `(`.
    let mut depth = 1usize;
    let mut open = None;
    for (i, c) in rest.char_indices().rev() {
        match c {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    open = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    rest = &rest[..open?];
    if let Some(t) = rest.strip_suffix('>') {
        // `::<T>` before the arguments.
        let mut depth = 1usize;
        let mut lt = None;
        for (i, c) in t.char_indices().rev() {
            match c {
                '>' => depth += 1,
                '<' => {
                    depth -= 1;
                    if depth == 0 {
                        lt = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = t[..lt?].strip_suffix("::")?;
    }
    let start = rest
        .char_indices()
        .rev()
        .take_while(|&(_, c)| c.is_alphanumeric() || c == '_' || c == '$')
        .last()
        .map(|(i, _)| i)?;
    let (before, name) = rest.split_at(start);
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let prev = if before.is_empty() {
        before
    } else if let Some(p) = before.strip_suffix('.') {
        p
    } else {
        before.strip_suffix("::")?
    };
    if prev.ends_with(['.', ':']) || (!before.is_empty() && prev.is_empty()) {
        return None;
    }
    Some((prev, name, after_try))
}

/// The chain step for call `r` of file `f` (see the module text).
/// `resolve_link` resolves the previous link as a call of its own (the
/// language's whole reference step, so it may come back here for the link
/// before).
pub fn resolve_chain(
    repo: &Repo,
    hooks: &dyn ReceiverHooks,
    graph: &TypeGraph,
    r: &Reference,
    resolve_link: &dyn Fn(&Reference) -> Resolution,
) -> Resolution {
    // A qualifier at the cap may have been cut after a link: the link it
    // ends in need not be the one before the call.
    if r.kind != RefKind::Call || r.qualifier.len() >= atlas_core::refs::MAX_QUALIFIER_BYTES {
        return Resolution::None;
    }
    let Some((qualifier, name, after_try)) = split_chain(&r.qualifier) else {
        return Resolution::None;
    };
    // `a.b().c()` has two calls in its qualifier: the bound keeps a long
    // capped qualifier from recursing far.
    let links = r.qualifier.matches(')').count();
    if links > MAX_CHAIN {
        return Resolution::None;
    }
    let link = Reference {
        kind: RefKind::Call,
        name: name.to_owned(),
        qualifier: qualifier.to_owned(),
        ..r.clone()
    };
    let f = match resolve_link(&link) {
        Resolution::One(Target::Symbol(f)) | Resolution::Dispatch(Target::Symbol(f), _) => f,
        _ => return Resolution::None,
    };
    if !matches!(
        repo.symbol(f).kind,
        SymbolKind::Function | SymbolKind::Method
    ) {
        return Resolution::None;
    }
    let Some(ty) = hooks.return_type(f, after_try) else {
        return Resolution::None;
    };
    call_on_type(repo, hooks, graph, ty, &r.name)
}

/// Steps 5 and 6: method `name` on type `ty` or its supertypes, and the
/// implementations when `ty` is a trait or interface.
fn call_on_type(
    repo: &Repo,
    hooks: &dyn ReceiverHooks,
    graph: &TypeGraph,
    ty: SymRef,
    name: &str,
) -> Resolution {
    let mut found: Option<Result<SymRef, ()>> = None;
    {
        let mut seen = HashSet::from([ty]);
        let mut level = vec![ty];
        for _ in 0..=MAX_DEPTH {
            let mut here: Vec<SymRef> = level
                .iter()
                .flat_map(|&t| hooks.own_methods(t, name))
                .collect();
            here.sort_unstable();
            here.dedup();
            match here.len() {
                0 => {}
                1 => {
                    found = Some(Ok(here[0]));
                    break;
                }
                _ => {
                    found = Some(Err(()));
                    break;
                }
            }
            let mut n = Vec::new();
            for &x in &level {
                for &y in graph.supers(x) {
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
    }
    let Some(Ok(method)) = found else {
        return Resolution::None;
    };
    if !is_interface(repo.symbol(ty).kind) {
        return Resolution::One(Target::Symbol(method));
    }
    // A call through a trait or interface: every implementation's method.
    let mut impls = Vec::new();
    bfs(
        ty,
        |x| graph.subs(x),
        |x| {
            if x != ty {
                impls.extend(hooks.implementations(x, ty, name));
            }
            false
        },
    );
    impls.retain(|&m| m != method);
    impls.sort_unstable();
    impls.dedup();
    if impls.is_empty() {
        Resolution::One(Target::Symbol(method))
    } else {
        Resolution::Dispatch(
            Target::Symbol(method),
            impls.into_iter().map(Target::Symbol).collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receiver_paths() {
        assert_eq!(receiver_path("x"), Some(vec!["x"]));
        assert_eq!(receiver_path("self.cache"), Some(vec!["self", "cache"]));
        assert_eq!(receiver_path("self.0"), Some(vec!["self", "0"]));
        assert_eq!(receiver_path("a.b()"), None);
        assert_eq!(receiver_path("a[0]"), None);
        assert_eq!(receiver_path("a::b"), None);
        assert_eq!(receiver_path(""), None);
        assert_eq!(receiver_path("a..b"), None);
    }

    #[test]
    fn chain_splits() {
        assert_eq!(split_chain("a.b()"), Some(("a", "b", false)));
        assert_eq!(split_chain("a.b(x).c()?"), Some(("a.b(x)", "c", true)));
        assert_eq!(split_chain("a.b(f(1), (2))"), Some(("a", "b", false)));
        assert_eq!(split_chain("Foo::new()"), Some(("Foo", "new", false)));
        assert_eq!(
            split_chain("a::Foo::<T>::new()"),
            Some(("a::Foo::<T>", "new", false))
        );
        assert_eq!(split_chain("x.get::<Vec<u8>>()"), Some(("x", "get", false)));
        assert_eq!(split_chain("f()"), Some(("", "f", false)));
        assert_eq!(split_chain("self.x"), None);
        assert_eq!(split_chain("a.b"), None);
        assert_eq!(split_chain("(a)()"), None);
        assert_eq!(split_chain("a.0()"), None);
        assert_eq!(split_chain("a)"), None);
        assert_eq!(split_chain(".b()"), None);
        assert_eq!(split_chain("x.get<T>()"), None);
        assert_eq!(split_chain(""), None);
    }
}
