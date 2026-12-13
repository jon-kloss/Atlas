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
//!    Anything other than plain names (a call, an index) gives up: chained
//!    calls resolve only their first link.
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

use std::collections::{HashMap, HashSet};

use atlas_core::{BindingKind, RefKind, Reference, SymbolKind, TypeBinding};

use super::input::{FileIdx, FileInput, Repo, SymRef};
use super::resolver::{Resolution, Target};

/// How far supertypes and implementations are followed.
pub const MAX_DEPTH: usize = 10;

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
#[derive(Debug, Default)]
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
                let Some(owner) = field_owner(f, b.scope) else {
                    continue;
                };
                let owner = SymRef {
                    file: fi as FileIdx,
                    sym: owner,
                };
                let ty = hooks.type_of(f, b);
                self.fields
                    .entry((owner, b.name.clone()))
                    .and_modify(|t| {
                        if *t != ty {
                            *t = None;
                        }
                    })
                    .or_insert(ty);
            }
        }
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
fn field_owner(f: &FileInput, scope: Option<u32>) -> Option<u32> {
    let s = scope.filter(|&s| (s as usize) < f.symbols.len())?;
    let sym = &f.symbols[s as usize];
    if is_type(sym.kind) {
        return Some(s);
    }
    let p = sym.parent.filter(|&p| (p as usize) < f.symbols.len())?;
    is_type(f.symbols[p as usize].kind).then_some(p)
}

/// A plain name segment of a receiver path (`x`, `self`, `0`, `$el`).
fn is_segment(s: &str) -> bool {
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
fn scope_chain(f: &FileInput, s: Option<u32>) -> Vec<u32> {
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
        .filter(|b| b.name == name && b.kind != BindingKind::Field)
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
    let Some(mut ty) = hooks.type_of(f, b) else {
        return Resolution::None;
    };
    for seg in &segs[1..] {
        match graph.field(ty, seg) {
            Some(t) => ty = t,
            None => return Resolution::None,
        }
    }
    let mut found: Option<Result<SymRef, ()>> = None;
    {
        let mut seen = HashSet::from([ty]);
        let mut level = vec![ty];
        for _ in 0..=MAX_DEPTH {
            let mut here: Vec<SymRef> = level
                .iter()
                .flat_map(|&t| hooks.own_methods(t, &r.name))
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
                impls.extend(hooks.implementations(x, ty, &r.name));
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
}
