//! Classify tests, not arbitrary descendants. In particular the arguments
//! of calls, strings, comments and callback bodies are not predicates.

use std::time::Instant;

use atlas_core::Lang;
use tree_sitter::Node;

use super::{Kind, ParseProblem, first, unwrapped};

struct Comparison<'t> {
    left: Node<'t>,
    op: &'t str,
    right: Node<'t>,
}

fn comparison(node: Node<'_>) -> Option<Comparison<'_>> {
    let (left, op, right) = match node.kind() {
        "binary_expression" | "boolean_operator" => (
            node.child_by_field_name("left")?,
            node.child_by_field_name("operator")?,
            node.child_by_field_name("right")?,
        ),
        "comparison_operator" => {
            let mut cursor = node.walk();
            let mut terms = node.named_children(&mut cursor).filter(|n| !n.is_extra());
            let left = terms.next()?;
            let right = terms.next()?;
            if terms.next().is_some() {
                return None;
            }
            (left, node.child_by_field_name("operators")?, right)
        }
        _ => return None,
    };
    Some(Comparison {
        left: unwrapped(left),
        op: op.kind(),
        right: unwrapped(right),
    })
}

fn numeric(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "number" | "integer" | "float" | "integer_literal" | "float_literal" | "negative_literal"
    )
}

fn literal(lang: Lang, node: Node<'_>, src: &[u8]) -> Option<Kind> {
    let raw = &src[node.byte_range()];
    match node.kind() {
        "null" | "none" | "undefined" => Some(Kind::Null),
        "true" | "false" | "boolean_literal" => Some(Kind::SpecialConstant),
        "identifier" if lang == Lang::Rust && raw == b"None" => Some(Kind::Null),
        "string" | "string_literal" if matches!(raw, b"\"\"" | b"''") => Some(Kind::Empty),
        "string" if lang == Lang::Python => {
            let mut cursor = node.walk();
            let mut parts = node.named_children(&mut cursor);
            (!parts.any(|n| n.kind() == "interpolation")).then_some(Kind::SpecialConstant)
        }
        "string" | "string_literal" | "raw_string_literal" | "char_literal" => {
            Some(Kind::SpecialConstant)
        }
        "unary_expression" | "unary_operator" => {
            let negative = node.child(0).is_some_and(|op| op.kind() == "-");
            (negative && first(node).is_some_and(numeric)).then_some(Kind::SpecialConstant)
        }
        _ if numeric(node) => Some(Kind::SpecialConstant),
        _ => None,
    }
}

pub(super) fn constant(lang: Lang, node: Node<'_>, src: &[u8]) -> Option<Kind> {
    let name = &src[node.byte_range()];
    if node.kind() == "identifier"
        && name.iter().any(u8::is_ascii_uppercase)
        && name
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
    {
        return Some(Kind::SpecialConstant);
    }
    literal(lang, node, src)
}

/// A single comparison of a named input with a literal. Loose equality in
/// JS can coerce either side. In Python use identity only for None.
pub(super) fn rejected<'t>(lang: Lang, test: Node<'t>, src: &[u8]) -> Option<Node<'t>> {
    let Comparison { left, op, right } = comparison(test)?;
    let (input, value) = if literal(lang, left, src).is_some() {
        (right, left)
    } else {
        (left, right)
    };
    if !matches!(
        input.kind(),
        "identifier" | "attribute" | "member_expression" | "field_expression"
    ) || constant(lang, input, src).is_some()
        || literal(lang, value, src).is_none()
    {
        return None;
    }
    // These names may be rebound. Still report a null test, but never
    // present an identifier as a known rejected literal.
    if matches!(value.kind(), "identifier" | "undefined") {
        return None;
    }
    match (lang, op) {
        (Lang::Python, "is") if value.kind() == "none" => Some(value),
        (Lang::Rust | Lang::Python, "==") => Some(value),
        (_, "===") => Some(value),
        _ => None,
    }
}

fn member(node: Node<'_>) -> Option<Node<'_>> {
    let field = match node.kind() {
        "member_expression" => "property",
        "field_expression" => "field",
        "attribute" => "attribute",
        _ => return None,
    };
    node.child_by_field_name(field)
}

fn length(node: Node<'_>, src: &[u8]) -> bool {
    if let Some(field) = member(node) {
        return &src[field.byte_range()] == b"length";
    }
    if let Some(call) = node.child_by_field_name("function") {
        return &src[member(call).unwrap_or(call).byte_range()] == b"len";
    }
    false
}

fn predicate(node: Node<'_>, src: &[u8]) -> Option<Kind> {
    match node.kind() {
        "list" | "tuple" | "dictionary" if first(node).is_none() => Some(Kind::Empty),
        "call" | "call_expression" => {
            let f = node.child_by_field_name("function")?;
            match &src[member(f).unwrap_or(f).byte_range()] {
                b"is_empty" | b"isEmpty" => Some(Kind::Empty),
                b"is_none" | b"is_some" | b"isNull" => Some(Kind::Null),
                _ => None,
            }
        }
        _ => None,
    }
}

fn feature(node: Node<'_>, src: &[u8]) -> bool {
    let raw = |n: Node<'_>| &src[n.byte_range()];
    if node.kind() == "macro_invocation" {
        let name = node.child_by_field_name("macro");
        return name.is_some_and(|m| raw(m) == b"cfg")
            && node
                .named_children(&mut node.walk())
                .find(|n| n.kind() == "token_tree")
                .and_then(first)
                .is_some_and(|key| raw(key) == b"feature");
    }
    let target = node.child_by_field_name("function").unwrap_or(node);
    if target
        .child_by_field_name("object")
        .or_else(|| target.child_by_field_name("value"))
        .is_some_and(|base| {
            matches!(
                raw(base),
                b"flags" | b"features" | b"featureFlags" | b"feature_flags"
            )
        })
    {
        return true;
    }
    let name = member(target).unwrap_or(target);
    if !matches!(
        name.kind(),
        "identifier" | "property_identifier" | "field_identifier"
    ) {
        return false;
    }
    let name = raw(name);
    name.starts_with(b"FEATURE_")
        || matches!(
            name,
            b"feature_enabled" | b"is_feature_enabled" | b"featureEnabled" | b"isFeatureEnabled"
        )
}

pub(super) fn inspect<'t>(
    lang: Lang,
    test: Node<'t>,
    src: &[u8],
    deadline: Instant,
    mut emit: impl FnMut(Kind, Node<'t>),
) -> Result<(), ParseProblem> {
    let mut pending = vec![test];
    while let Some(next) = pending.pop() {
        if Instant::now() >= deadline {
            return Err(ParseProblem::TimedOut);
        }
        let node = unwrapped(next);
        let negated =
            node.kind() == "unary_expression" && node.child(0).is_some_and(|n| n.kind() == "!");
        if node.kind() == "not_operator" || negated {
            pending.extend(first(node));
            continue;
        }
        let Some(Comparison { left, op, right }) = comparison(node) else {
            if node.kind() == "let_condition" {
                if let Some(pattern) = node.child_by_field_name("pattern")
                    && let Some(kind) = constant(lang, pattern, src)
                {
                    emit(kind, node);
                }
            } else if feature(node, src) {
                emit(Kind::FeatureFlag, node);
            } else if let Some(kind) = predicate(node, src) {
                emit(kind, node);
            } else if length(node, src) {
                emit(Kind::Empty, node);
            } else if node.kind() == "comparison_operator" {
                let mut cursor = node.walk();
                let mut ops = node.children_by_field_name("operators", &mut cursor);
                if ops.any(|op| matches!(op.kind(), "<" | "<=" | ">" | ">=")) {
                    emit(Kind::Boundary, node);
                }
            }
            continue;
        };
        match op {
            "&&" | "||" | "and" | "or" => pending.extend([right, left]),
            "<" | "<=" | ">" | ">=" => emit(Kind::Boundary, node),
            "==" | "===" | "!=" | "!==" | "is" | "is not" => {
                if feature(left, src) || feature(right, src) {
                    emit(Kind::FeatureFlag, node);
                }
                if (length(left, src) && &src[right.byte_range()] == b"0")
                    || (length(right, src) && &src[left.byte_range()] == b"0")
                {
                    emit(Kind::Empty, node);
                } else if let Some(kind) = predicate(left, src)
                    .or_else(|| predicate(right, src))
                    .or_else(|| constant(lang, left, src))
                    .or_else(|| constant(lang, right, src))
                {
                    emit(kind, node);
                }
            }
            _ => {}
        }
    }
    Ok(())
}
