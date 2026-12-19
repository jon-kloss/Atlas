//! JS, TS and TSX error sites. Walk only clean trees: recovery can attach
//! a perfectly formed catch to the wrong try. An ordinary try protects
//! throws and awaits in its body, never a floating or returned promise.

use std::time::Instant;

use atlas_core::failure::{ErrorFact, ErrorKind};
use tree_sitter::Node;

use crate::Symbol;

type Fact = ErrorFact<u32>;

#[derive(Clone, Copy, Default)]
struct Context<'t> {
    function: Option<u32>,
    handler: Option<u32>,
    caught: Option<Node<'t>>,
}

impl Context<'_> {
    fn fact(self, kind: ErrorKind, site: Node<'_>, evidence: Node<'_>) -> Fact {
        Fact {
            symbol: None,
            function: self.function,
            kind,
            site: start(site),
            line: site.start_position().row as u32 + 1,
            evidence: (start(evidence), evidence.end_byte() as u32),
            handler: None,
        }
    }

    fn is_caught(self, value: Node<'_>, src: &[u8]) -> bool {
        value.kind() == "identifier"
            && self.caught.is_some_and(|param| {
                param.kind() == "identifier" && src[param.byte_range()] == src[value.byte_range()]
            })
    }
}

fn start(node: Node<'_>) -> u32 {
    node.start_byte() as u32
}

fn operand(node: Node<'_>, index: usize) -> Option<Node<'_>> {
    node.named_children(&mut node.walk())
        .filter(|n| !n.is_extra())
        .nth(index)
}

fn unwrap_expr(mut node: Node<'_>) -> Node<'_> {
    while matches!(
        node.kind(),
        "parenthesized_expression"
            | "as_expression"
            | "non_null_expression"
            | "satisfies_expression"
    ) {
        let Some(inner) = operand(node, 0) else {
            break;
        };
        node = inner;
    }
    node
}

fn method(call: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    let member = call.child_by_field_name("function")?;
    if member.kind() != "member_expression"
        || member.child_by_field_name("optional_chain").is_some()
    {
        return None;
    }
    Some((
        member.child_by_field_name("object")?,
        member.child_by_field_name("property")?,
    ))
}

fn rejects(node: Node<'_>, src: &[u8]) -> bool {
    node.kind() == "call_expression"
        && method(node).is_some_and(|(object, name)| {
            &src[object.byte_range()] == b"Promise" && &src[name.byte_range()] == b"reject"
        })
}

fn error_value(value: Node<'_>, src: &[u8]) -> bool {
    let ctor = match value.kind() {
        "new_expression" => value.child_by_field_name("constructor"),
        "call_expression" => value.child_by_field_name("function"),
        _ => None,
    };
    ctor.is_some_and(|n| {
        matches!(
            &src[n.byte_range()],
            b"Error"
                | b"TypeError"
                | b"RangeError"
                | b"SyntaxError"
                | b"ReferenceError"
                | b"EvalError"
                | b"URIError"
                | b"AggregateError"
        )
    })
}

fn recovery<'t>(call: Node<'t>, src: &[u8]) -> Option<(Node<'t>, Node<'t>, Node<'t>)> {
    let (receiver, name) = method(call)?;
    let index = match &src[name.byte_range()] {
        b"catch" => 0,
        b"then" => 1,
        _ => return None,
    };
    let args = call.child_by_field_name("arguments")?;
    if args.kind() != "arguments" || call.child_by_field_name("optional_chain").is_some() {
        return None;
    }
    let callback = unwrap_expr(operand(args, index)?);
    match callback.kind() {
        "identifier" if &src[callback.byte_range()] != b"undefined" => {}
        "member_expression" | "function_expression" | "arrow_function" => {}
        _ => return None,
    }
    Some((receiver, name, callback))
}

fn parameter(function: Node<'_>) -> Option<Node<'_>> {
    if let Some(p) = function.child_by_field_name("parameter") {
        return Some(p);
    }
    let first = operand(function.child_by_field_name("parameters")?, 0)?;
    Some(first.child_by_field_name("pattern").unwrap_or(first))
}

/// The next contexts are attached to exact child nodes. This keeps an
/// argument, a sibling and a callback out of the receiver's rejection path.
#[derive(Default)]
struct Targets {
    protected: std::collections::HashMap<usize, u32>,
    promises: std::collections::HashMap<usize, u32>,
    callbacks: std::collections::HashSet<usize>,
}

impl Targets {
    fn visit<'t>(
        &mut self,
        node: Node<'t>,
        src: &[u8],
        mut cx: Context<'t>,
        facts: &mut Vec<Fact>,
    ) -> Context<'t> {
        use ErrorKind::*;

        match node.kind() {
            "function_declaration"
            | "generator_function_declaration"
            | "method_definition"
            | "function_expression"
            | "generator_function"
            | "arrow_function" => {
                cx = Context {
                    function: Some(start(node)),
                    handler: None,
                    caught: self
                        .callbacks
                        .remove(&node.id())
                        .then(|| parameter(node))
                        .flatten(),
                };
                if node.kind() == "arrow_function"
                    && let Some(body) = node.child_by_field_name("body")
                    && body.kind() != "statement_block"
                {
                    let value = unwrap_expr(body);
                    if rejects(value, src) || error_value(value, src) || cx.is_caught(value, src) {
                        facts.push(cx.fact(Return, body, value));
                    }
                }
            }
            "try_statement" => {
                if let (Some(body), Some(catch)) = (
                    node.child_by_field_name("body"),
                    node.child_by_field_name("handler"),
                ) {
                    self.protected.insert(body.id(), start(catch));
                    facts.push(cx.fact(Catch, catch, body));
                }
            }
            "statement_block" => {
                if let Some(site) = self.protected.remove(&node.id()) {
                    cx.handler = Some(site);
                }
            }
            "catch_clause" => cx.caught = node.child_by_field_name("parameter"),
            "throw_statement" | "return_statement" | "await_expression" => {
                if let Some(value) = operand(node, 0).map(unwrap_expr) {
                    let caught = cx.is_caught(value, src);
                    let kind = match node.kind() {
                        "throw_statement" if caught => Rethrow,
                        "throw_statement" => Throw,
                        "await_expression" => Await,
                        _ if caught || rejects(value, src) || error_value(value, src) => Return,
                        _ => return cx,
                    };
                    let mut fact = cx.fact(kind, node, value);
                    if kind != Return {
                        fact.handler = cx.handler;
                    }
                    if kind == Await
                        && let Some(site) = cx.handler
                    {
                        self.promises.insert(value.id(), site);
                    }
                    facts.push(fact);
                }
            }
            "call_expression" => {
                let handler = self.promises.remove(&node.id());
                if rejects(node, src) {
                    let reason = node
                        .child_by_field_name("arguments")
                        .and_then(|args| operand(args, 0))
                        .unwrap_or(node);
                    let mut fact = cx.fact(Reject, node, reason);
                    fact.handler = handler;
                    facts.push(fact);
                } else if let Some((receiver, name, callback)) = recovery(node, src) {
                    self.promises
                        .insert(unwrap_expr(receiver).id(), start(name));
                    self.callbacks.insert(callback.id());
                    facts.push(cx.fact(Recovery, name, receiver));
                } else if let Some(site) = handler
                    && let Some((receiver, name)) = method(node)
                    && matches!(&src[name.byte_range()], b"then" | b"finally")
                {
                    self.promises.insert(unwrap_expr(receiver).id(), site);
                }
            }
            _ => {}
        }
        cx
    }
}

pub(super) fn extract(
    root: Node<'_>,
    src: &[u8],
    symbols: &[Symbol],
    deadline: Instant,
) -> Option<Vec<Fact>> {
    let mut targets = Targets::default();
    let mut facts = Vec::new();
    let mut stack = vec![Context::default()];
    let mut cursor = root.walk();
    let mut visited = 0usize;
    'walk: loop {
        let node = cursor.node();
        visited += 1;
        if visited.is_multiple_of(256) && Instant::now() >= deadline {
            return None;
        }
        if node.is_named() {
            let cx = targets.visit(node, src, *stack.last()?, &mut facts);
            if cursor.goto_first_child() {
                stack.push(cx);
                continue;
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
            stack.pop();
        }
    }
    // A sink is discovered before visiting its protected range.
    facts.sort_by_key(|f| (f.site, f.kind));
    let scopes = crate::refs::scopes(symbols, facts.iter().map(|f| f.site as usize));
    for (fact, scope) in facts.iter_mut().zip(scopes) {
        fact.symbol = scope;
    }
    (Instant::now() < deadline).then_some(facts)
}
