//! The language-neutral steps: same-file scope, unique name (SDD 18.3 step
//! 3) and candidates (step 4).

use std::collections::HashMap;

use atlas_core::{RefKind, Reference, SymbolKind};

use super::input::{FileIdx, FileInput, Repo, SymRef};
use super::resolver::{Bindings, Prepared};
use super::table::{SymbolTable, first_of_duplicates};

/// The most candidates recorded for one reference (open question Q30,
/// default b). A reference with more records none and is counted.
pub const CANDIDATE_CAP: usize = 8;

/// Whether a reference of kind `r` can point at a symbol of kind `s`: a call
/// at a function, method or class (a constructor); a type use at a class,
/// struct, trait, interface, enum or type alias; a base at a class, trait
/// or interface.
pub fn compatible(r: RefKind, s: SymbolKind) -> bool {
    use SymbolKind as S;
    match r {
        RefKind::Call => matches!(s, S::Function | S::Method | S::Class),
        RefKind::TypeUse => matches!(
            s,
            S::Class | S::Struct | S::Trait | S::Interface | S::Enum | S::Type
        ),
        RefKind::Inherit => matches!(s, S::Class | S::Trait | S::Interface),
    }
}

fn is_type(s: SymbolKind) -> bool {
    compatible(RefKind::TypeUse, s)
}

/// Qualifiers that mean "the enclosing type": the walk skips the top level.
pub(crate) fn is_self_qualifier(q: &str) -> bool {
    matches!(q, "self" | "this" | "Self" | "cls")
}

/// The last segment of a qualifier (`a::B` gives `B`, `x.y` gives `y`).
fn last_segment(q: &str) -> &str {
    let a = q.rfind("::").map_or(0, |i| i + 2);
    let b = q.rfind('.').map_or(0, |i| i + 1);
    &q[a.max(b)..]
}

/// One file's symbols by (parent, short name), for the same-file step.
/// Duplicates (same qualified name and kind) are left out.
pub(crate) struct FileScope<'a> {
    syms: &'a [super::input::SymbolIn],
    children: HashMap<(Option<u32>, &'a str), Vec<u32>>,
}

impl<'a> FileScope<'a> {
    pub(crate) fn new(f: &FileInput<'a>) -> Self {
        let syms = f.symbols;
        let first = first_of_duplicates(syms);
        let mut children: HashMap<_, Vec<u32>> = HashMap::new();
        for (i, s) in syms.iter().enumerate() {
            if first[i] {
                children
                    .entry((Self::valid(syms, s.parent), s.name.as_str()))
                    .or_default()
                    .push(i as u32);
            }
        }
        FileScope { syms, children }
    }

    fn valid(syms: &[super::input::SymbolIn], p: Option<u32>) -> Option<u32> {
        p.filter(|&p| (p as usize) < syms.len())
    }

    fn children_named(
        &self,
        parent: Option<u32>,
        name: &str,
        ok: impl Fn(SymbolKind) -> bool,
    ) -> Vec<u32> {
        self.children
            .get(&(parent, name))
            .map(|v| {
                v.iter()
                    .copied()
                    .filter(|&i| ok(self.syms[i as usize].kind))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The same-file step. With no qualifier: the innermost scope outward,
    /// up to the top level, skipping type scopes (a method body does not
    /// see its type's members by plain name). With `self`, `this`, `Self` or
    /// `cls`: the members of the nearest enclosing type only. With another
    /// qualifier whose last segment names a type of this file: that type's
    /// members. The first level with a match answers: one symbol, or
    /// several (ambiguous).
    pub(crate) fn resolve(&self, r: &Reference) -> Vec<u32> {
        let ok = |k| compatible(r.kind, k);
        let q = r.qualifier.as_str();
        let parent = |s: u32| Self::valid(self.syms, self.syms[s as usize].parent);
        if q.is_empty() {
            let mut scope = Self::valid(self.syms, r.scope);
            // Bounded: guards against parent cycles in bad input.
            for _ in 0..=self.syms.len() {
                let member_scope = scope.is_some_and(|s| is_type(self.syms[s as usize].kind));
                if !member_scope {
                    let found = self.children_named(scope, &r.name, ok);
                    if !found.is_empty() {
                        return found;
                    }
                }
                match scope {
                    None => break,
                    Some(s) => scope = parent(s),
                }
            }
            return Vec::new();
        }
        if is_self_qualifier(q) {
            let mut scope = Self::valid(self.syms, r.scope);
            for _ in 0..=self.syms.len() {
                match scope {
                    None => break,
                    Some(s) if is_type(self.syms[s as usize].kind) => {
                        return self.children_named(Some(s), &r.name, ok);
                    }
                    Some(s) => scope = parent(s),
                }
            }
            return Vec::new();
        }
        let seg = last_segment(q);
        if seg.is_empty()
            || !seg
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        {
            return Vec::new();
        }
        // The type named by the qualifier, looked up from the reference's
        // scope outward like any name.
        let as_type = Reference {
            kind: RefKind::TypeUse,
            name: seg.to_owned(),
            qualifier: String::new(),
            scope: r.scope,
            line: r.line,
            col: r.col,
        };
        let types = self.resolve(&as_type);
        let mut out = Vec::new();
        for t in types {
            debug_assert!(is_type(self.syms[t as usize].kind));
            out.extend(self.children_named(Some(t), &r.name, ok));
        }
        out
    }
}

/// Outcome of the unique-name and candidates steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NameMatch {
    Nothing,
    /// Exactly one compatible visible definition: Likely.
    Unique(SymRef),
    /// 2 to [`CANDIDATE_CAP`] definitions: each Possible. Fewer when some
    /// are never targets ([`by_name`]).
    Candidates(Vec<SymRef>),
    /// More than the cap: none recorded.
    TooMany,
}

/// Unique name, then candidates, on the short name. With a `self`-like
/// qualifier only members (symbols with a parent) match. `bindings` is `None` when no language
/// resolver ran for the file: every definition of the repository is
/// visible. Otherwise a definition is visible when it is in this file, in
/// a file the bindings imported or saw, or in this file's unit and `lang`
/// says the file sees it ([`Prepared::sees`]). A definition `allowed`
/// rejects ([`super::Prepared::fallback_target`]) is never a target but
/// still counts: with one, no other match is unique (the name alone no
/// longer picks it), and the cap counts it. A definition the form of the
/// reference cannot reach ([`super::Prepared::call_form_target`], asked of
/// `lang`) is not counted at all. `f` is file `file` as the caller resolves
/// it, with its full references and bindings, which `repo` may not hold:
/// the index's resolve stage keeps only what `prepare` reads (bug #595).
pub(crate) fn by_name(
    repo: &Repo,
    table: &SymbolTable,
    (file, f): (FileIdx, &FileInput),
    r: &Reference,
    bindings: Option<&Bindings>,
    lang: Option<&dyn Prepared>,
    allowed: impl Fn(SymRef) -> bool,
) -> NameMatch {
    let unit = repo.file(file).unit;
    // `self.x()` that the same-file step did not find can only be a member
    // defined elsewhere (a base class, another `impl` file): never a free
    // function.
    let member_only = is_self_qualifier(&r.qualifier);
    let visible = |d: &SymRef| match bindings {
        None => true,
        Some(b) => {
            d.file == file
                || b.is_visible(d.file)
                || (unit.is_some()
                    && repo.file(d.file).unit == unit
                    && lang.is_none_or(|p| p.sees(file, d.file)))
        }
    };
    let mut found: Vec<SymRef> = Vec::new();
    let mut n = 0usize;
    for d in table.defs(&r.name) {
        let sym = repo.symbol(*d);
        if compatible(r.kind, sym.kind)
            && (!member_only || sym.parent.is_some())
            && visible(d)
            && lang.is_none_or(|p| p.call_form_target(f, r, *d))
        {
            n += 1;
            if n > CANDIDATE_CAP {
                // Past the cap the exact number does not matter.
                return NameMatch::TooMany;
            }
            if allowed(*d) {
                found.push(*d);
            }
        }
    }
    match (n, found.len()) {
        (_, 0) => NameMatch::Nothing,
        (1, _) => NameMatch::Unique(found[0]),
        _ => NameMatch::Candidates(found),
    }
}

/// The type part of a method's qualified name: `A` for `A::m`, and for
/// `<A as T>::m` too.
fn owner_type(qualified: &str) -> Option<&str> {
    let (owner, _) = qualified.rsplit_once("::")?;
    let owner = match owner.strip_prefix('<').and_then(|o| o.strip_suffix('>')) {
        Some(inner) => inner.split_once(" as ").map_or(inner, |(t, _)| t),
        None => owner,
    };
    let owner = owner.split('<').next().unwrap_or(owner).trim();
    (!owner.is_empty()).then_some(owner)
}

/// Whether `target` is a method of the type that holds the method (or
/// one of the methods) `r` sits in, by the type's name.
pub(crate) fn method_of_enclosing_type(
    repo: &Repo,
    f: &FileInput,
    r: &Reference,
    target: SymRef,
) -> bool {
    let t = repo.symbol(target);
    if t.kind != SymbolKind::Method {
        return false;
    }
    let Some(owner) = owner_type(&t.qualified) else {
        return false;
    };
    let mut cur = r.scope;
    let mut steps = 0;
    while let Some(s) = cur.filter(|&s| (s as usize) < f.symbols.len()) {
        let sym = &f.symbols[s as usize];
        if sym.kind == SymbolKind::Method && owner_type(&sym.qualified) == Some(owner) {
            return true;
        }
        cur = sym.parent;
        steps += 1;
        if steps > f.symbols.len() {
            break;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_types() {
        assert_eq!(owner_type("A::m"), Some("A"));
        assert_eq!(owner_type("a::A::m"), Some("a::A"));
        assert_eq!(owner_type("<A as T>::m"), Some("A"));
        assert_eq!(owner_type("<A<u8> as T<u8>>::m"), Some("A"));
        assert_eq!(owner_type("m"), None);
    }

    #[test]
    fn last_segment_of_paths() {
        assert_eq!(last_segment("a::B"), "B");
        assert_eq!(last_segment("x.y"), "y");
        assert_eq!(last_segment("Foo"), "Foo");
        assert_eq!(last_segment(""), "");
    }

    #[test]
    fn kinds() {
        assert!(compatible(RefKind::Call, SymbolKind::Function));
        assert!(compatible(RefKind::Call, SymbolKind::Class));
        assert!(!compatible(RefKind::Call, SymbolKind::Struct));
        assert!(!compatible(RefKind::Call, SymbolKind::Constant));
        assert!(compatible(RefKind::TypeUse, SymbolKind::Type));
        assert!(!compatible(RefKind::TypeUse, SymbolKind::Function));
        assert!(compatible(RefKind::Inherit, SymbolKind::Trait));
        assert!(!compatible(RefKind::Inherit, SymbolKind::Enum));
    }
}
