//! Language-neutral reference extraction: run a language's references query
//! on the tree the symbols came from, hand `@import` nodes to the language's
//! import walker, and give every record the innermost enclosing symbol as
//! its scope. Nothing is resolved here (SDD 18.2 stage 3).

use std::ops::ControlFlow;
use std::time::Instant;

use atlas_core::refs::cap_qualifier;
use atlas_core::{FileRefs, ModuleSpan, Reference};
use tree_sitter::{Node, QueryCursor, QueryCursorOptions, StreamingIterator};

use crate::Symbol;
use crate::lang::{Extract, RawImport, RefMatch, RefRole, RefState, text};

/// How many matches are handled between two looks at the clock.
const DEADLINE_STRIDE: usize = 256;

/// What [`extract_refs`] found in one file.
#[derive(Default)]
pub(crate) struct Found {
    pub refs: FileRefs,
    pub macro_invocations: u32,
}

/// Run the references query of `ex` over `root`. `None` when the file ran
/// past `deadline`: the lists would be incomplete, so none are returned.
/// A language without a references query returns empty lists.
pub(crate) fn extract_refs(
    cursor: &mut QueryCursor,
    ex: &Extract,
    root: Node<'_>,
    src: &[u8],
    symbols: &[Symbol],
    deadline: Instant,
) -> Option<Found> {
    let Some((query, roles)) = &ex.refs else {
        return Some(Found::default());
    };
    let mut state = RefState::default();
    let mut refs: Vec<(usize, Reference)> = Vec::new();
    let mut imports: Vec<RawImport> = Vec::new();
    let mut macro_invocations = 0u32;
    let mut modules: Vec<ModuleSpan> = Vec::new();
    let mut mentions: Vec<String> = Vec::new();
    let mut bare: Vec<(usize, String)> = Vec::new();
    let mut locals: Vec<(usize, String)> = Vec::new();
    let mut timed_out = false;
    {
        let mut progress = |_: &tree_sitter::QueryCursorState| {
            if Instant::now() >= deadline {
                timed_out = true;
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let mut matches = cursor.matches_with_options(
            query,
            root,
            src,
            QueryCursorOptions::new().progress_callback(&mut progress),
        );
        let mut seen = 0usize;
        // A match is only valid until the next `next()`: everything kept is
        // copied out before it.
        while let Some(m) = matches.next() {
            seen += 1;
            if seen.is_multiple_of(DEADLINE_STRIDE) && Instant::now() >= deadline {
                return None;
            }
            let (mut kind, mut node, mut name, mut qualifier) = (None, None, None, None);
            for c in m.captures() {
                match roles.get(c.index as usize) {
                    Some(RefRole::Ref(k)) => {
                        kind = Some(*k);
                        node = Some(c.node);
                    }
                    Some(RefRole::Name) => name = Some(c.node),
                    Some(RefRole::Qualifier) => qualifier = Some(c.node),
                    Some(RefRole::Import) => (ex.spec.imports)(c.node, src, &mut imports),
                    Some(RefRole::Macro) => {
                        macro_invocations = macro_invocations.saturating_add(1);
                        if let Some(f) = ex.spec.macro_refs {
                            f(c.node, src, &mut state, &mut refs);
                        }
                    }
                    Some(RefRole::MacroDef) => {
                        if let Some(f) = ex.spec.macro_refs {
                            f(c.node, src, &mut state, &mut refs);
                        }
                    }
                    Some(RefRole::Module) => {
                        if let Some(n) = c.node.child_by_field_name("name") {
                            modules.push(ModuleSpan {
                                name: text(n, src),
                                line: u32_of(c.node.start_position().row + 1),
                                end_line: u32_of(c.node.end_position().row + 1),
                            });
                        }
                    }
                    Some(RefRole::Mention { bare: false }) => mentions.push(text(c.node, src)),
                    Some(RefRole::Mention { bare: true }) => {
                        bare.push((c.node.start_byte(), text(c.node, src)));
                    }
                    Some(RefRole::Local) => {
                        locals.push((c.node.start_byte(), text(c.node, src)));
                    }
                    Some(RefRole::Other) | None => {}
                }
            }
            let (Some(kind), Some(node), Some(name)) = (kind, node, name) else {
                continue;
            };
            let rm = RefMatch {
                kind,
                node,
                name,
                qualifier,
            };
            let Some(q) = (ex.spec.refine)(&rm, src, &mut state) else {
                continue;
            };
            let p = name.start_position();
            let (rname, shift) = state.rename.take().unwrap_or_else(|| (text(name, src), 0));
            refs.push((
                name.start_byte() + shift as usize,
                Reference {
                    kind,
                    name: rname,
                    qualifier: cap_qualifier(&q).to_owned(),
                    scope: None,
                    line: u32_of(p.row + 1),
                    col: u32_of(p.column) + shift,
                },
            ));
        }
    }
    if timed_out {
        return None;
    }

    // Source order; one record per name node and kind.
    refs.sort_by_key(|(at, r)| (*at, r.kind));
    refs.dedup_by_key(|(at, r)| (*at, r.kind));
    // Stable: the imports of one node stay in the order the walker gave.
    imports.sort_by_key(|i| i.at);
    imports.dedup();
    modules.sort_by_key(|m| (m.line, std::cmp::Reverse(m.end_line)));
    modules.dedup();
    mentions.append(&mut state.mentions);
    // A bare name that is also bound in the file is most likely the local
    // (and the index stays small); a path or a method call is kept.
    // (Per enclosing symbol: a local of another function does not hide it.)
    bare.append(&mut state.bare_mentions);
    bare.sort_unstable();
    locals.sort_unstable();
    let local_scopes = scopes(symbols, locals.iter().map(|(at, _)| *at));
    let bound_here: std::collections::HashSet<(Option<u32>, &str)> = local_scopes
        .into_iter()
        .zip(&locals)
        .map(|(s, (_, n))| (s, n.as_str()))
        .collect();
    let bare_scopes = scopes(symbols, bare.iter().map(|(at, _)| *at));
    for (s, (_, n)) in bare_scopes.into_iter().zip(&bare) {
        if !bound_here.contains(&(s, n.as_str())) {
            mentions.push(n.clone());
        }
    }
    mentions.sort_unstable();
    mentions.dedup();

    let ref_scopes = scopes(symbols, refs.iter().map(|(at, _)| *at));
    let import_scopes = scopes(symbols, imports.iter().map(|i| i.at));
    let refs = refs
        .into_iter()
        .zip(ref_scopes)
        .map(|((_, mut r), s)| {
            r.scope = s;
            r
        })
        .collect();
    let imports: Vec<_> = imports
        .into_iter()
        .zip(import_scopes)
        .map(|(i, s)| {
            let mut i = i.import;
            i.scope = s;
            i
        })
        .collect();
    // A name bound by more than one import of one scope: alternatives of
    // which one is compiled (`#[cfg(linux)] use imp_linux::f;`,
    // `#[cfg(macos)] use imp_macos::f;`); a call through it may name more
    // definitions than the resolver keeps (bug #395).
    if roles.contains(&RefRole::Mention { bare: false }) {
        // The imported names are kept, not the alias: the unused rule
        // matches a definition's own name.
        let mut bound: Vec<(Option<u32>, String, &str, &str)> = Vec::new();
        for i in &imports {
            let module = atlas_core::refs::module_path_at(&modules, i.line);
            for n in &i.names {
                let local = n.alias.as_deref().unwrap_or(&n.name);
                bound.push((i.scope, module.clone(), local, &n.name));
            }
        }
        bound.sort_unstable();
        for g in bound.chunk_by(|a, b| (a.0, &a.1, a.2) == (b.0, &b.1, b.2)) {
            if g.len() > 1 && g[0].2 != "_" {
                mentions.extend(g.iter().map(|b| b.3.to_owned()));
            }
        }
        mentions.sort_unstable();
        mentions.dedup();
    }
    Some(Found {
        refs: FileRefs {
            imports,
            refs,
            bindings: Vec::new(),
            modules,
            mentions,
        },
        macro_invocations,
    })
}

/// For each byte offset (ascending), the index of the innermost symbol whose
/// byte range holds it. `symbols` is in source order, outer before inner,
/// and properly nested, as [`crate::extract_file`] builds it.
pub(crate) fn scopes(symbols: &[Symbol], at: impl Iterator<Item = usize>) -> Vec<Option<u32>> {
    let start = |i: usize| symbols[i].bytes.0 as usize;
    let end = |i: usize| symbols[i].bytes.1 as usize;
    let mut out = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut next = 0usize;
    for pos in at {
        while next < symbols.len() && start(next) <= pos {
            while stack.last().is_some_and(|&t| end(t) <= start(next)) {
                stack.pop();
            }
            stack.push(next);
            next += 1;
        }
        while stack.last().is_some_and(|&t| end(t) <= pos) {
            stack.pop();
        }
        out.push(stack.last().map(|&t| u32_of(t)));
    }
    out
}

fn u32_of(x: usize) -> u32 {
    u32::try_from(x).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::scopes;
    use crate::Symbol;
    use atlas_core::SymbolKind;

    fn sym(start: u32, end: u32) -> Symbol {
        Symbol {
            name: String::new(),
            qualified: String::new(),
            kind: SymbolKind::Function,
            parent: None,
            start_line: 0,
            end_line: 0,
            bytes: (start, end),
            sig: (start, start),
            sig_lines: (0, 0),
            doc: None,
            exported: false,
            test: false,
            complexity: 0,
            ordinal: 0,
        }
    }

    #[test]
    fn innermost_symbol_wins() {
        // 0..100 holds 10..40 (which holds 20..30) and 50..60.
        let s = [sym(0, 100), sym(10, 40), sym(20, 30), sym(50, 60)];
        let at = [0, 5, 10, 25, 30, 39, 40, 55, 60, 99, 100, 200];
        let want = [
            Some(0),
            Some(0),
            Some(1),
            Some(2),
            Some(1),
            Some(1),
            Some(0),
            Some(3),
            Some(0),
            Some(0),
            None,
            None,
        ];
        assert_eq!(scopes(&s, at.into_iter()), want);
        assert_eq!(scopes(&[], [1, 2].into_iter()), [None, None]);
        // Siblings that touch: the first has ended where the second starts.
        let s = [sym(0, 10), sym(10, 20)];
        assert_eq!(scopes(&s, [9, 10].into_iter()), [Some(0), Some(1)]);
    }
}
