//! Type bindings (SDD 18.3: "the receiver's declared or annotated type"):
//! the names a file binds and the type written at each binding, for the
//! resolver's receiver step. Run after the references, with the same
//! deadline, by a tree walk per language. Nothing is inferred: a name whose
//! type is not written is recorded with an empty type, so that a later
//! binding of the same name hides an earlier typed one.
//!
//! Rust, Python, TypeScript, TSX and JavaScript have walkers; other
//! languages return no bindings.

mod python;
mod rust;
mod typescript;

use std::time::Instant;

use atlas_core::{Lang, TypeBinding};
use tree_sitter::Node;

use crate::Symbol;

/// How many nodes are visited between two looks at the clock.
const DEADLINE_STRIDE: usize = 1024;

/// One binding before its scope is known: the byte offset of its name.
pub(crate) struct RawBinding {
    pub at: usize,
    pub binding: TypeBinding,
}

/// A [`RawBinding`]'s scope before scopes are found: bound at module level,
/// so no scope whatever symbol holds it (Python `FOO = Foo()` sits inside
/// the constant `FOO`).
pub(crate) const TOP: Option<u32> = Some(u32::MAX);

/// The bindings of one file, in source order, each with the innermost
/// enclosing symbol as its scope. `None` when the walk ran past `deadline`.
pub(crate) fn extract_bindings(
    lang: Lang,
    root: Node<'_>,
    src: &[u8],
    symbols: &[Symbol],
    deadline: Instant,
) -> Option<Vec<TypeBinding>> {
    let mut raw = match lang {
        Lang::Rust => rust::walk(root, src, deadline)?,
        Lang::Python => python::walk(root, src, deadline)?,
        Lang::TypeScript | Lang::Tsx | Lang::JavaScript => {
            typescript::walk(lang, root, src, deadline)?
        }
        _ => return Some(Vec::new()),
    };
    raw.sort_by_key(|b| b.at);
    let scopes = crate::refs::scopes(symbols, raw.iter().map(|b| b.at));
    Some(
        raw.into_iter()
            .zip(scopes)
            .map(|(r, s)| {
                let mut b = r.binding;
                b.scope = if b.scope == TOP { None } else { s };
                b
            })
            .collect(),
    )
}

/// Visit every node of `root` depth first, in source order, calling `f`
/// with the node and its ancestors (root first); the children of a node
/// for which `skip` is true are not visited. `None` when `deadline` passes
/// first. The ancestors are kept here because [`Node::parent`] searches
/// down from the root on every call.
pub(crate) fn visit<'t>(
    root: Node<'t>,
    deadline: Instant,
    skip: impl Fn(u16) -> bool,
    mut f: impl FnMut(Node<'t>, &[Node<'t>]),
) -> Option<()> {
    let mut cursor = root.walk();
    let mut path: Vec<Node<'t>> = Vec::new();
    let mut seen = 0usize;
    loop {
        let n = cursor.node();
        f(n, &path);
        seen += 1;
        if seen.is_multiple_of(DEADLINE_STRIDE) && Instant::now() >= deadline {
            return None;
        }
        if !skip(n.kind_id()) && cursor.goto_first_child() {
            path.push(n);
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return Some(());
            }
            path.pop();
        }
    }
}
