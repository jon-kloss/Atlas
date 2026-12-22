//! Language-neutral symbol extraction: run a language's symbols query, keep
//! one match per definition, nest definitions by byte range, build
//! qualified names, signatures and ordinals.

use std::collections::HashMap;
use std::time::Instant;

use atlas_core::{Lang, SymbolKind};
use tree_sitter::{Node, QueryCursorOptions, QueryMatch, StreamingIterator};

use crate::lang::{FileState, LangSpec, Role, text};
use crate::lines::{LineCounts, count_lines_plain, count_lines_until};
use crate::problems::{outcome_problem, syntax_errors};
use crate::{FileParse, ParseOutput, ParseProblem, Span, Symbol, ThreadCtx};

/// Parse `bytes` as `lang` and return its symbols in source order.
///
/// A language without extraction support (C in M1) is only counted, as by
/// [`parse_file`]: `symbols` is empty and `outcome.symbols` holds the count.
/// A file that ran past the per-file limit ([`ThreadCtx::timeout`], which
/// covers parsing, the query and building symbols), was too deeply nested or could not be parsed
/// returns no symbols; a file with syntax errors returns the symbols that
/// parsed and `outcome.error_nodes`.
///
/// With [`ThreadCtx::refs`] on, the file's imports and references are
/// extracted too, under the same deadline ([`FileParse::refs`]). When only
/// they run past it, the symbols are kept, the references are empty and the
/// file is marked timed out (so it is not cached). The same holds when the
/// words ([`ThreadCtx::text`]) or the line counts run past it; the file then
/// gets [`count_lines_plain`] counts and no words.
pub fn extract_file(ctx: &mut ThreadCtx<'_>, lang: Lang, bytes: &[u8]) -> FileParse {
    #[cfg(test)]
    {
        ctx.last_query = None;
    }
    let queries = ctx.queries;
    let Some(ex) = queries.get(lang).and_then(|s| s.extract.as_ref()) else {
        let (mut outcome, mut problem, tree) = ctx.run(lang, bytes, true, |_| {});
        // No symbols: every word belongs to the file's remainder row.
        let text = match (&tree, queries.get(lang)) {
            (Some((tree, deadline)), Some(s)) if ctx.text && !outcome.timed_out => {
                crate::text::extract(tree, bytes, &[], &s.text_kinds, &s.comment_ids, *deadline)
                    .unwrap_or_else(|| {
                        // The words ran past the deadline: the file timed out.
                        outcome.timed_out = true;
                        outcome.symbols = 0;
                        problem = Some(ParseProblem::TimedOut);
                        crate::FileText::default()
                    })
            }
            _ => crate::FileText::default(),
        };
        return FileParse {
            outcome,
            lines: count_lines_plain(bytes),
            problem,
            text,
            ..FileParse::default()
        };
    };
    let mut outcome = ParseOutput {
        bytes: bytes.len() as u64,
        ..ParseOutput::default()
    };
    let Some((tree, deadline)) = ctx.parse_tree(lang, bytes, &mut outcome) else {
        return FileParse {
            problem: outcome_problem(&outcome),
            outcome,
            lines: count_lines_plain(bytes),
            ..FileParse::default()
        };
    };

    let mut raws = Vec::new();
    let mut check = crate::QueryDeadline::new(deadline);
    {
        let mut progress = |_: &tree_sitter::QueryCursorState| check.check();
        let mut matches = ctx.cursor.matches_with_options(
            &ex.query,
            tree.root_node(),
            bytes,
            QueryCursorOptions::new().progress_callback(&mut progress),
        );
        // A match is only valid until the next `next()`: copy the nodes out.
        while let Some(m) = matches.next() {
            if let Some(r) = Raw::from_match(m, &ex.roles) {
                if r.kind.is_some_and(|k| (ex.spec.skip)(r.node, k, bytes)) {
                    continue;
                }
                raws.push(r);
            }
        }
    }
    #[cfg(test)]
    {
        ctx.last_query = Some(check);
    }
    if check.timed_out {
        // Halted early: the list is incomplete, so report none.
        outcome.timed_out = true;
        return FileParse {
            problem: Some(ParseProblem::TimedOut),
            outcome,
            lines: count_lines_plain(bytes),
            ..FileParse::default()
        };
    }

    let mut file = FileState::default();
    (ex.spec.scan_file)(tree.root_node(), bytes, &mut file);
    let Some(symbols) = build(ex.spec, raws, bytes, &mut file, deadline) else {
        // Building ran past the deadline: report none, as above.
        outcome.timed_out = true;
        return FileParse {
            problem: Some(ParseProblem::TimedOut),
            outcome,
            lines: count_lines_plain(bytes),
            ..FileParse::default()
        };
    };
    let mut symbols = symbols;
    let complexity = match crate::complexity::measure(lang, tree.root_node(), &symbols, deadline) {
        Some(Some(m)) => {
            for (s, c) in symbols.iter_mut().zip(m.symbols) {
                s.complexity = c;
            }
            Some(m.file)
        }
        Some(None) => None,
        // The walk ran past the deadline: keep the symbols, without a
        // complexity (the file is not marked timed out).
        None => None,
    };
    let mut found = crate::refs::Found::default();
    let mut refs_timed_out = false;
    if ctx.refs {
        match crate::refs::extract_refs(
            &mut ctx.cursor,
            ex,
            tree.root_node(),
            bytes,
            &symbols,
            deadline,
        ) {
            Some(f) => found = f,
            // References ran past the deadline: keep the symbols, return
            // no references, and mark the file timed out so it is not
            // cached half done.
            None => refs_timed_out = true,
        }
        if !refs_timed_out {
            match crate::bindings::extract_bindings(
                lang,
                tree.root_node(),
                bytes,
                &symbols,
                deadline,
            ) {
                Some(b) => found.refs.bindings = b,
                // As above: no references at all rather than some.
                None => {
                    found = crate::refs::Found::default();
                    refs_timed_out = true;
                }
            }
        }
    }
    let has_test_marker = file.has_test_marker;
    let comment_ids = queries.get(lang).map_or(&[][..], |s| &s.comment_ids[..]);
    // The words and the line counts share the deadline too (#553). Once any
    // stage has run past it they are not worked out: the file is timed out
    // and gets the plain line counts, as when the parse itself times out.
    let mut timed_out = refs_timed_out;
    let mut error_facts = Vec::new();
    if !timed_out
        && !outcome.error_nodes
        && matches!(lang, Lang::JavaScript | Lang::TypeScript | Lang::Tsx)
    {
        match crate::failure::extract(tree.root_node(), bytes, &symbols, deadline) {
            Some(facts) => error_facts = facts,
            None => timed_out = true,
        }
    }
    let mut text = match queries.get(lang) {
        Some(s) if ctx.text && !timed_out => {
            crate::text::extract(&tree, bytes, &symbols, &s.text_kinds, comment_ids, deadline)
                .unwrap_or_else(|| {
                    timed_out = true;
                    crate::FileText::default()
                })
        }
        _ => crate::FileText::default(),
    };
    let lines = if !ctx.count_lines {
        LineCounts::default()
    } else if timed_out {
        count_lines_plain(bytes)
    } else {
        count_lines_until(&tree, bytes, comment_ids, deadline).unwrap_or_else(|| {
            timed_out = true;
            count_lines_plain(bytes)
        })
    };
    if timed_out && !refs_timed_out {
        // As for references: keep the symbols, return no references and
        // no words.
        found = crate::refs::Found::default();
        error_facts.clear();
        text = crate::FileText::default();
    }
    outcome.symbols = u32::try_from(symbols.len()).unwrap_or(u32::MAX);
    let problem = if timed_out {
        outcome.timed_out = true;
        Some(ParseProblem::TimedOut)
    } else {
        syntax_errors(&tree, deadline)
    };
    FileParse {
        symbols,
        problem,
        outcome,
        has_test_marker,
        lines,
        refs: found.refs,
        error_facts,
        macro_invocations: found.macro_invocations,
        complexity,
        text,
    }
}

/// One query match, reduced to what extraction needs.
#[derive(Clone, Copy)]
struct Raw<'t> {
    node: Node<'t>,
    name: Node<'t>,
    body: Option<Node<'t>>,
    /// `None` for a scope.
    kind: Option<SymbolKind>,
}

impl<'t> Raw<'t> {
    fn from_match(m: &QueryMatch<'_, 't>, roles: &[Role]) -> Option<Self> {
        let (mut node, mut name, mut body, mut kind) = (None, None, None, None);
        for c in m.captures() {
            match roles.get(c.index as usize) {
                Some(Role::Def(k)) => {
                    node = Some(c.node);
                    kind = Some(Some(*k));
                }
                Some(Role::Scope) => {
                    node = Some(c.node);
                    kind = Some(None);
                }
                Some(Role::Name) => name = Some(c.node),
                Some(Role::Body) => body = Some(c.node),
                Some(Role::Other) | None => {}
            }
        }
        Some(Raw {
            node: node?,
            name: name?,
            body,
            kind: kind?,
        })
    }

    /// Among matches of the same node: any specific kind over `function`,
    /// then a match with a body over one without.
    fn preference(&self) -> u8 {
        let specific = !matches!(self.kind, Some(SymbolKind::Function));
        u8::from(specific) * 2 + u8::from(self.body.is_some())
    }
}

/// What the direct members of a definition or scope get as their parent.
#[derive(Clone)]
enum Parent {
    None,
    Symbol(u32),
    /// A symbol of this file with this qualified name, if there is one.
    Link(String),
}

struct Frame {
    end: usize,
    qualified: String,
    parent: Parent,
}

fn build(
    spec: &LangSpec,
    mut raws: Vec<Raw<'_>>,
    src: &[u8],
    file: &mut FileState,
    deadline: Instant,
) -> Option<Vec<Symbol>> {
    // Outer before inner; for one node, scope before definition and the
    // preferred match first, so the duplicates that follow can be dropped.
    raws.sort_by_key(|r| {
        (
            r.node.start_byte(),
            std::cmp::Reverse(r.node.end_byte()),
            r.kind.is_some(),
            std::cmp::Reverse(r.preference()),
        )
    });
    raws.dedup_by_key(|r| (r.node.byte_range(), r.kind.is_some()));

    let join = |prefix: &str, name: &str| {
        if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}{}{name}", spec.separator)
        }
    };

    let mut symbols: Vec<Symbol> = Vec::with_capacity(raws.len());
    let mut pending: Vec<Parent> = Vec::with_capacity(raws.len());
    let mut stack: Vec<Frame> = Vec::new();
    for (i, r) in raws.into_iter().enumerate() {
        // The file's deadline covers building too; checked every
        // `DEADLINE_STRIDE` matches so the clock stays off the hot path.
        if i % DEADLINE_STRIDE == 0 && Instant::now() >= deadline {
            return None;
        }
        let start = r.node.start_byte();
        while stack.last().is_some_and(|f| f.end <= start) {
            stack.pop();
        }
        let (prefix, inherited) = stack.last().map_or(("", Parent::None), |f| {
            (f.qualified.as_str(), f.parent.clone())
        });
        let Some(kind) = r.kind else {
            let sn = (spec.scope_name)(r.node, r.name, src);
            let qualified = join(prefix, &sn.display);
            let parent = match sn.link {
                Some(l) => Parent::Link(join(prefix, &l)),
                None => inherited,
            };
            stack.push(Frame {
                end: r.node.end_byte(),
                qualified,
                parent,
            });
            continue;
        };
        let name = text(r.name, src);
        let qualified = join(prefix, &name);
        let mut sym = new_symbol(r, src, name, qualified.clone(), kind);
        (spec.decorate)(r.node, src, &mut sym, file);
        let index = u32::try_from(symbols.len()).unwrap_or(u32::MAX);
        symbols.push(sym);
        pending.push(inherited);
        stack.push(Frame {
            end: r.node.end_byte(),
            qualified,
            parent: Parent::Symbol(index),
        });
    }

    // Links name a type-like symbol of this file; the first one wins.
    let mut types: HashMap<&str, u32> = HashMap::new();
    for (i, s) in symbols.iter().enumerate() {
        if is_type_like(s.kind) {
            types
                .entry(s.qualified.as_str())
                .or_insert(u32::try_from(i).unwrap_or(u32::MAX));
        }
    }
    let parents: Vec<Option<u32>> = pending
        .into_iter()
        .map(|p| match p {
            Parent::None => None,
            Parent::Symbol(i) => Some(i),
            Parent::Link(q) => types.get(q.as_str()).copied(),
        })
        .collect();

    let mut seen: HashMap<(String, SymbolKind), u16> = HashMap::new();
    for (s, p) in symbols.iter_mut().zip(parents) {
        s.parent = p;
        let n = seen.entry((s.qualified.clone(), s.kind)).or_insert(0);
        s.ordinal = *n;
        *n = n.saturating_add(1);
    }
    Some(symbols)
}

/// How many matches [`build`] handles between two looks at the clock.
const DEADLINE_STRIDE: usize = 256;

fn is_type_like(k: SymbolKind) -> bool {
    matches!(
        k,
        SymbolKind::Struct
            | SymbolKind::Enum
            | SymbolKind::Trait
            | SymbolKind::Type
            | SymbolKind::Class
            | SymbolKind::Interface
    )
}

fn new_symbol(r: Raw<'_>, src: &[u8], name: String, qualified: String, kind: SymbolKind) -> Symbol {
    let n = r.node;
    let (start, end) = (n.start_byte(), n.end_byte());
    let (sp, ep) = (n.start_position(), n.end_position());
    // A node that ends with its line break ends on the line before.
    let end_line = if ep.column == 0 && ep.row > sp.row {
        ep.row
    } else {
        ep.row + 1
    };
    // Without a body, a function or method declaration is all signature;
    // anything else is cut at its first line.
    let sig_end = match r.body {
        Some(b) => b.start_byte(),
        None if matches!(kind, SymbolKind::Function | SymbolKind::Method) => end,
        None => src[start..end]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(end, |i| start + i),
    };
    let sig = span(src, start, sig_end, sp.row);
    Symbol {
        name,
        qualified,
        kind,
        parent: None,
        start_line: u32_of(sp.row + 1),
        end_line: u32_of(end_line),
        bytes: (u32_of(start), u32_of(end)),
        sig: sig.bytes,
        sig_lines: sig.lines,
        doc: None,
        exported: false,
        test: false,
        complexity: 0,
        ordinal: 0,
    }
}

fn u32_of(x: usize) -> u32 {
    u32::try_from(x).unwrap_or(u32::MAX)
}

/// The span of `src[start..end]` without trailing whitespace, where `start`
/// is on 0-based line `start_row`.
pub(crate) fn span(src: &[u8], start: usize, end: usize, start_row: usize) -> Span {
    let mut end = end.min(src.len()).max(start);
    while end > start && src[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let newlines = src[start..end].iter().filter(|&&b| b == b'\n').count();
    Span {
        bytes: (u32_of(start), u32_of(end)),
        lines: (u32_of(start_row + 1), u32_of(start_row + 1 + newlines)),
    }
}

#[cfg(test)]
mod tests {
    use super::span;

    #[test]
    fn span_trims_trailing_whitespace_and_counts_lines() {
        let src = b"fn a(\n  x: u8,\n) {\n}";
        let s = span(src, 0, 17, 4);
        assert_eq!(
            &src[s.bytes.0 as usize..s.bytes.1 as usize],
            b"fn a(\n  x: u8,\n)"
        );
        assert_eq!(s.lines, (5, 7));
        assert_eq!(span(src, 3, 3, 0).bytes, (3, 3));
        assert_eq!(span(b"  \n ", 0, 4, 0).lines, (1, 1));
    }
}
