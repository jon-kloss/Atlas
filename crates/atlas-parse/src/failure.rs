//! JS, TS and TSX error sites. Walk only clean trees: recovery can attach
//! a perfectly formed catch to the wrong try. An ordinary try protects
//! throws and awaits in its body, never a floating or returned promise.

use std::collections::HashMap;
use std::time::Instant;

use atlas_core::failure::{ErrorFact, ErrorKind};
use tree_sitter::Node;

use crate::Symbol;

type Fact = ErrorFact<u32>;

#[derive(Clone, Copy, Default)]
struct Context {
    function: Option<u32>,
    handler: Option<u32>,
    /// Rejection path for a promise callback's result, outside local tries.
    forward: Option<u32>,
    /// Nearest catch binding in Targets::bindings, reset at function entry.
    caught: Option<usize>,
    block_end: usize,
}

impl Context {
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
}

struct Binding {
    name: std::ops::Range<usize>,
    outer: Option<usize>,
    state: BindingState,
}

#[derive(Clone, Copy)]
enum BindingState {
    Visible,
    ShadowedUntil(usize),
    Reassigned,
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
    // JS names the optional call operator, TS leaves it anonymous.
    if member.kind() != "member_expression"
        || member.child_by_field_name("optional_chain").is_some()
        || call
            .children(&mut call.walk())
            .any(|child| matches!(child.kind(), "optional_chain" | "?." | "template_string"))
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

fn inline_callback(node: &Node<'_>) -> bool {
    matches!(node.kind(), "function_expression" | "arrow_function")
}

/// Accept inline callbacks and simple names or member paths as written.
/// Any optional hop can produce undefined, including one before the final
/// member. A computed or dynamically produced receiver is also uncertain.
fn recovery_callback(mut node: Node<'_>, src: &[u8]) -> bool {
    if inline_callback(&node) {
        return true;
    }
    let member = node.kind() == "member_expression";
    while node.kind() == "member_expression" {
        if node.child_by_field_name("optional_chain").is_some() {
            return false;
        }
        let Some(object) = node.child_by_field_name("object") else {
            return false;
        };
        node = unwrap_expr(object);
    }
    match node.kind() {
        "identifier" => &src[node.byte_range()] != b"undefined",
        "this" | "super" => member,
        _ => false,
    }
}

fn non_callable(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "null" | "undefined" | "false" | "true" | "number" | "string" | "array" | "object"
    )
}

fn parameter(function: Node<'_>) -> Option<Node<'_>> {
    if let Some(p) = function.child_by_field_name("parameter") {
        return Some(p);
    }
    let first = operand(function.child_by_field_name("parameters")?, 0)?;
    Some(
        first
            .child_by_field_name("pattern")
            .or_else(|| first.child_by_field_name("name"))
            .unwrap_or(first),
    )
}

#[derive(Default)]
struct Callback {
    forward: Option<u32>,
    rejection: bool,
}

/// The next contexts are attached to exact child nodes. This keeps an
/// argument, a sibling and a callback out of the receiver's rejection path.
#[derive(Default)]
struct Targets {
    protected: HashMap<usize, u32>,
    promises: HashMap<usize, u32>,
    callbacks: HashMap<usize, Callback>,
    bindings: Vec<Binding>,
}

impl Targets {
    fn route(&mut self, value: Node<'_>, handler: u32) {
        if value.kind() == "call_expression" {
            self.promises.insert(value.id(), handler);
        }
    }

    /// The two callbacks of then handle the receiver independently. Throws
    /// and returned rejections in either callback (or in finally) go to
    /// the handler of the resulting promise, never to the other callback.
    fn chain(
        &mut self,
        call: Node<'_>,
        src: &[u8],
        forward: Option<u32>,
        cx: Context,
    ) -> Option<Fact> {
        let (receiver, name) = method(call)?;
        let method = &src[name.byte_range()];
        if !matches!(method, b"then" | b"catch" | b"finally") {
            return None;
        }
        let args = call.child_by_field_name("arguments")?;
        let first = operand(args, 0).map(unwrap_expr);
        if method != b"catch"
            && let Some(callback) = first.filter(inline_callback)
            && forward.is_some()
        {
            self.callbacks.insert(
                callback.id(),
                Callback {
                    forward,
                    rejection: false,
                },
            );
        }
        // A spread can contribute zero or many arguments. Do not assign a
        // position to a handler after it, or assume rejection passes through.
        let rejection = match method {
            b"then" if first.is_some_and(|n| n.kind() == "spread_element") => return None,
            b"then" => operand(args, 1).map(unwrap_expr),
            b"catch" => first,
            _ => None,
        };
        if let Some(callback) = rejection.filter(|n| recovery_callback(*n, src)) {
            self.route(unwrap_expr(receiver), start(name));
            if inline_callback(&callback) {
                self.callbacks.insert(
                    callback.id(),
                    Callback {
                        forward,
                        rejection: true,
                    },
                );
            }
            return Some(cx.fact(ErrorKind::Recovery, name, receiver));
        }
        // Only an absent or visibly non-callable callback proves pass-through.
        // A factory, spread or conditional could supply a working handler.
        if let Some(site) = forward
            && rejection.is_none_or(non_callable)
        {
            self.route(unwrap_expr(receiver), site);
        }
        None
    }

    fn returned(
        &mut self,
        site: Node<'_>,
        value: Node<'_>,
        src: &[u8],
        cx: Context,
    ) -> Option<Fact> {
        // A returned chain can carry a rejection even when the outer call
        // is not itself a direct error value.
        let value = unwrap_expr(value);
        if let Some(target) = cx.forward {
            self.route(value, target);
        }
        let caught = self.binding(cx, value, src).is_some();
        (caught || rejects(value, src) || error_value(value, src))
            .then(|| cx.fact(ErrorKind::Return, site, value))
    }

    /// Lookup stops at the first matching name, even after a write. A
    /// shadowed binding must not reveal an older binding of the same name.
    fn binding(&self, cx: Context, value: Node<'_>, src: &[u8]) -> Option<usize> {
        if !matches!(
            value.kind(),
            "identifier" | "shorthand_property_identifier_pattern"
        ) {
            return None;
        }
        let mut current = cx.caught;
        while let Some(i) = current {
            let binding = &self.bindings[i];
            if src[binding.name.clone()] == src[value.byte_range()] {
                return match binding.state {
                    BindingState::Visible => Some(i),
                    BindingState::ShadowedUntil(end) if value.start_byte() >= end => Some(i),
                    _ => None,
                };
            }
            current = binding.outer;
        }
        None
    }

    fn bind(&mut self, cx: &mut Context, param: Node<'_>) {
        // A destructured name refers to part of the error, not the error.
        if param.kind() != "identifier" {
            return;
        }
        self.bindings.push(Binding {
            name: param.byte_range(),
            outer: cx.caught,
            state: BindingState::Visible,
        });
        cx.caught = Some(self.bindings.len() - 1);
    }

    fn invalidate(&mut self, node: Node<'_>, cx: Context, src: &[u8]) {
        use BindingState::*;

        let (field, state) = match node.kind() {
            // A nested var shares the binding. Only an initializer writes
            // to it, and the write survives the end of the block.
            "variable_declarator"
                if node
                    .parent()
                    .is_some_and(|p| p.kind() == "variable_declaration") =>
            {
                if node.child_by_field_name("value").is_none() {
                    return;
                }
                ("name", Reassigned)
            }
            "variable_declarator" | "class_declaration" | "function_declaration" => {
                ("name", ShadowedUntil(cx.block_end))
            }
            "assignment_expression" | "augmented_assignment_expression" => ("left", Reassigned),
            "update_expression" => ("argument", Reassigned),
            // Both for-in and for-of use this node. A lexical declaration
            // shadows the catch binding only in the loop. An assignment
            // (including var) can overwrite it beyond the loop.
            "for_in_statement" => {
                let lexical = node
                    .child_by_field_name("kind")
                    .is_some_and(|kind| matches!(kind.kind(), "let" | "const" | "using" | "await"));
                let state = if lexical {
                    ShadowedUntil(node.end_byte())
                } else {
                    Reassigned
                };
                ("left", state)
            }
            "catch_clause" => ("parameter", ShadowedUntil(node.end_byte())),
            _ => return,
        };
        let Some(target) = node.child_by_field_name(field).map(unwrap_expr) else {
            return;
        };
        if let Some(i) = self.binding(cx, target, src) {
            self.bindings[i].state = state;
        } else if matches!(target.kind(), "array_pattern" | "object_pattern") {
            // Only the bound names shadow an outer catch. Skip property
            // keys and the right-hand side of default values.
            let mut pending = vec![target];
            while let Some(n) = pending.pop() {
                match n.kind() {
                    "array_pattern" | "object_pattern" | "rest_pattern" => {
                        pending.extend(n.named_children(&mut n.walk()));
                    }
                    "pair_pattern" => pending.extend(n.child_by_field_name("value")),
                    "assignment_pattern" | "object_assignment_pattern" => {
                        pending.extend(n.child_by_field_name("left"));
                    }
                    _ => {
                        if let Some(i) = self.binding(cx, n, src) {
                            self.bindings[i].state = state;
                        }
                    }
                }
            }
        }
    }

    fn visit(
        &mut self,
        node: Node<'_>,
        src: &[u8],
        mut cx: Context,
        facts: &mut Vec<Fact>,
    ) -> Context {
        use ErrorKind::*;

        if cx.caught.is_some() {
            self.invalidate(node, cx, src);
        }
        match node.kind() {
            "function_declaration"
            | "generator_function_declaration"
            | "method_definition"
            | "function_expression"
            | "generator_function"
            | "arrow_function" => {
                let callback = self.callbacks.remove(&node.id()).unwrap_or_default();
                cx = Context {
                    function: Some(start(node)),
                    forward: callback.forward,
                    ..Context::default()
                };
                if callback.rejection
                    && let Some(param) = parameter(node)
                {
                    self.bind(&mut cx, param);
                }
                if node.kind() == "arrow_function"
                    && let Some(body) = node.child_by_field_name("body")
                    && body.kind() != "statement_block"
                    && let Some(fact) = self.returned(body, body, src, cx)
                {
                    facts.push(fact);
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
                cx.block_end = node.end_byte();
                if let Some(site) = self.protected.remove(&node.id()) {
                    cx.handler = Some(site);
                }
            }
            "for_statement" | "switch_body" => cx.block_end = node.end_byte(),
            "catch_clause" => {
                if let Some(param) = node.child_by_field_name("parameter") {
                    self.bind(&mut cx, param);
                }
            }
            "return_statement" => {
                if let Some(value) = operand(node, 0)
                    && let Some(fact) = self.returned(node, value, src, cx)
                {
                    facts.push(fact);
                }
            }
            "throw_statement" | "await_expression" => {
                if let Some(value) = operand(node, 0).map(unwrap_expr) {
                    let kind = match node.kind() {
                        "throw_statement" if self.binding(cx, value, src).is_some() => Rethrow,
                        "throw_statement" => Throw,
                        _ => Await,
                    };
                    let mut fact = cx.fact(kind, node, value);
                    fact.handler = cx.handler.or(cx.forward);
                    if kind == Await
                        && let Some(site) = fact.handler
                    {
                        self.route(value, site);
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
                } else if let Some(fact) = self.chain(node, src, handler, cx) {
                    facts.push(fact);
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
