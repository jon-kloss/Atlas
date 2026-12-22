//! File-local Flask evidence. A decorator alone cannot distinguish a
//! blueprint from an application, or even from another framework's router.
//! Resolve direct imports and constructors, then actual mounts, in this
//! module only. Never join blueprint names across files by spelling.

use std::collections::{BTreeSet, HashMap};

use tree_sitter::{Node, QueryCursor, StreamingIterator};

use crate::{Adapter, Declaration, Route};

fn field<'s>(node: Node<'_>, name: &str, source: &'s [u8]) -> Option<&'s str> {
    node.child_by_field_name(name)?.utf8_text(source).ok()
}

fn literal<'s>(node: Node<'_>, source: &'s [u8]) -> Option<&'s str> {
    if node.kind() != "string" {
        return None;
    }
    let raw = node.utf8_text(source).ok()?;
    let quote = raw.chars().next()?;
    // No interpolation, escapes, triple quotes or computed strings.
    if !matches!(quote, '\'' | '"') || raw.starts_with("'''") || raw.starts_with("\"\"\"") {
        return None;
    }
    let value = raw.strip_prefix(quote)?.strip_suffix(quote)?;
    (!value.contains('\\') && !value.chars().any(char::is_control)).then_some(value)
}

fn arguments(call: Node<'_>) -> Option<Node<'_>> {
    let args = call.child_by_field_name("arguments")?;
    (args.kind() == "argument_list").then_some(args)
}

// Distinguish absent options from options that cannot be established.
// In particular **kwargs could supply either methods or url_prefix.
fn options<'t>(
    args: Node<'t>,
    source: &[u8],
    positional: usize,
    key: &str,
) -> Option<Option<Node<'t>>> {
    let mut found = None;
    let mut count = 0;
    for arg in args.named_children(&mut args.walk()) {
        match arg.kind() {
            "comment" => continue,
            "list_splat" | "dictionary_splat" => return None,
            "keyword_argument" => {
                let name = field(arg, "name", source)?;
                let value = arg.child_by_field_name("value")?;
                // Build-only and redirect rules never dispatch the HTTP handler.
                // WebSocket rules and aliases are not direct HTTP registrations.
                if key == "methods" {
                    match name {
                        "build_only" | "websocket" | "alias" if value.kind() != "false" => {
                            return None;
                        }
                        "redirect_to" if value.kind() != "none" => return None,
                        _ => {}
                    }
                }
                if name == key {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(value);
                }
            }
            _ => count += 1,
        }
    }
    (count == positional).then_some(found)
}

// None as a Python value falls back to the blueprint's current prefix.
// An unknown value cannot fall back to an earlier literal.
fn url_prefix<'s>(
    value: Option<Node<'_>>,
    source: &'s [u8],
    fallback: Option<&'s str>,
) -> Option<&'s str> {
    match value {
        Some(node) if node.kind() != "none" => literal(node, source),
        _ => fallback,
    }
}

fn methods(verb: &str, args: Node<'_>, source: &[u8]) -> Option<BTreeSet<String>> {
    let Some(values) = options(args, source, 1, "methods")? else {
        let method = if verb == "route" { "GET" } else { verb };
        return Some(BTreeSet::from([method.to_ascii_uppercase()]));
    };
    if verb != "route" || !matches!(values.kind(), "list" | "tuple" | "set") {
        return None;
    }
    let mut result = BTreeSet::new();
    for value in values.named_children(&mut values.walk()) {
        if value.kind() == "comment" {
            continue;
        }
        let method = literal(value, source)?;
        if method.is_empty() || !method.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-') {
            return None;
        }
        result.insert(method.to_ascii_uppercase());
    }
    Some(result)
}

enum Binding<'s> {
    Module,
    Factory(&'s str),
    App,
    Blueprint {
        prefix: Option<&'s str>,
        mounts: Vec<(usize, &'s str)>,
    },
    Other,
}

#[derive(Default)]
struct Module<'s> {
    names: HashMap<&'s str, (usize, Binding<'s>)>,
    replaced: HashMap<(&'s str, &'s str), usize>,
}

impl<'s> Module<'s> {
    fn bind(&mut self, name: &'s str, at: usize, value: Binding<'s>) {
        self.names
            .entry(name)
            .and_modify(|v| v.1 = Binding::Other)
            .or_insert((at, value));
    }

    fn import(&mut self, node: Node<'_>, source: &'s [u8], module: &str) -> Option<()> {
        let from = node.child_by_field_name("module_name");
        for item in node.children_by_field_name("name", &mut node.walk()) {
            let name = item.child_by_field_name("name").unwrap_or(item);
            let original = name.utf8_text(source).ok()?;
            let local = match item.child_by_field_name("alias") {
                Some(alias) => alias.utf8_text(source).ok()?,
                None => original.split('.').next()?,
            };
            let value = match from {
                Some(m) if m.utf8_text(source).ok()? == module => Binding::Factory(original),
                None if original == module => Binding::Module,
                _ => Binding::Other,
            };
            self.bind(local, node.start_byte(), value);
        }
        Some(())
    }

    fn constructor(&self, call: Node<'_>, source: &'s [u8]) -> Option<Binding<'s>> {
        let function = call.child_by_field_name("function")?;
        let factory = match function.kind() {
            "identifier" => {
                let local = function.utf8_text(source).ok()?;
                let (_, Binding::Factory(name)) = self.names.get(local)? else {
                    return None;
                };
                *name
            }
            "attribute" => {
                let object = field(function, "object", source)?;
                let (_, Binding::Module) = self.names.get(object)? else {
                    return None;
                };
                let attr = field(function, "attribute", source)?;
                if self.replaced.contains_key(&(object, attr)) {
                    return None;
                }
                attr
            }
            _ => return None,
        };
        let args = arguments(call)?;
        match factory {
            "Flask" if args.named_child_count() > 0 => Some(Binding::App),
            "Blueprint" => {
                let prefix = url_prefix(options(args, source, 2, "url_prefix")?, source, Some(""));
                Some(Binding::Blueprint {
                    prefix,
                    mounts: Vec::new(),
                })
            }
            _ => None,
        }
    }

    fn register(&mut self, call: Node<'_>, source: &'s [u8]) -> Option<()> {
        let function = call.child_by_field_name("function")?;
        let object = field(function, "object", source)?;
        if field(function, "attribute", source)? != "register_blueprint"
            || self.replaced.contains_key(&(object, "register_blueprint"))
            || !matches!(self.names.get(object), Some((_, Binding::App)))
        {
            return None;
        }
        let args = arguments(call)?;
        let first = args
            .named_children(&mut args.walk())
            .find(|n| n.kind() != "comment")?;
        let name = first.utf8_text(source).ok()?;
        let (_, Binding::Blueprint { prefix, mounts }) = self.names.get_mut(name)? else {
            return None;
        };
        let effective = url_prefix(options(args, source, 1, "url_prefix")?, source, *prefix)?;
        mounts.push((call.start_byte(), effective));
        Some(())
    }

    fn invalidate(&mut self, target: Node<'_>, source: &'s [u8]) -> Option<()> {
        let mut targets = vec![target];
        while let Some(node) = targets.pop() {
            match node.kind() {
                "identifier" => {
                    self.bind(
                        node.utf8_text(source).ok()?,
                        node.start_byte(),
                        Binding::Other,
                    );
                }
                "attribute" => {
                    let object = field(node, "object", source)?;
                    let attr = field(node, "attribute", source)?;
                    if attr == "url_prefix"
                        && let Some((_, Binding::Blueprint { prefix, .. })) =
                            self.names.get_mut(object)
                    {
                        *prefix = None;
                    } else {
                        self.replaced
                            .entry((object, attr))
                            .or_insert(node.start_byte());
                    }
                }
                "subscript" => {}
                _ => targets.extend(node.named_children(&mut node.walk())),
            }
        }
        Some(())
    }

    fn read(root: Node<'_>, source: &'s [u8], module: &str) -> Option<Self> {
        let mut scope = Self::default();
        // Only unconditional module statements establish receivers. A write
        // in a conditional block can invalidate one. Skip local scopes.
        let mut cursor = root.walk();
        loop {
            let node = cursor.node();
            let direct = cursor.depth() == 2
                && node
                    .parent()
                    .is_some_and(|p| p.kind() == "expression_statement");
            let mut descend = true;
            match node.kind() {
                // Discard damaged evidence without losing intact siblings.
                _ if cursor.depth() == 1 && node.has_error() => descend = false,
                "import_statement" | "import_from_statement" => {
                    if node
                        .named_children(&mut node.walk())
                        .any(|n| n.kind() == "wildcard_import")
                    {
                        return None;
                    }
                    let origin = if cursor.depth() == 1 { module } else { "" };
                    scope.import(node, source, origin)?;
                }
                "assignment" | "augmented_assignment" | "for_statement" => {
                    let left = node.child_by_field_name("left")?;
                    if direct
                        && node.kind() == "assignment"
                        && left.kind() == "attribute"
                        && field(left, "attribute", source)? == "url_prefix"
                        && let Some(value) = node.child_by_field_name("right")
                        && let Some((_, Binding::Blueprint { prefix, .. })) =
                            scope.names.get_mut(field(left, "object", source)?)
                    {
                        *prefix = url_prefix(Some(value), source, Some(""));
                    } else if direct
                        && node.kind() == "assignment"
                        && left.kind() == "identifier"
                        && let Some(call) = node.child_by_field_name("right")
                        && call.kind() == "call"
                        && let Some(value) = scope.constructor(call, source)
                    {
                        scope.bind(left.utf8_text(source).ok()?, node.start_byte(), value);
                    } else {
                        scope.invalidate(left, source)?;
                    }
                }
                "function_definition" | "class_definition" => {
                    scope.invalidate(node.child_by_field_name("name")?, source)?;
                    descend = false;
                }
                "delete_statement" => scope.invalidate(node, source)?,
                "as_pattern" => scope.invalidate(node.child_by_field_name("alias")?, source)?,
                "named_expression" => {
                    scope.invalidate(node.child_by_field_name("name")?, source)?
                }
                "call" if direct => {
                    scope.register(node, source);
                }
                _ => {}
            }
            if !descend || !cursor.goto_first_child() {
                while !cursor.goto_next_sibling() {
                    if !cursor.goto_parent() {
                        return Some(scope);
                    }
                }
            }
        }
    }

    fn paths(&self, receiver: &str, at: usize, path: &str) -> Vec<String> {
        let Some((start, binding)) = self.names.get(receiver) else {
            return Vec::new();
        };
        if *start >= at {
            return Vec::new();
        }
        match binding {
            Binding::App if path.starts_with('/') => vec![path.to_owned()],
            Binding::Blueprint { mounts, .. } => mounts
                .iter()
                .filter(|(registration, _)| *registration > at)
                .map(|(_, prefix)| {
                    if prefix.is_empty() {
                        path.to_owned()
                    } else if path.is_empty() {
                        prefix.to_string()
                    } else {
                        format!(
                            "{}/{}",
                            prefix.trim_end_matches('/'),
                            path.trim_start_matches('/')
                        )
                    }
                })
                .filter(|path| path.starts_with('/'))
                .collect(),
            _ => Vec::new(),
        }
    }
}

pub(super) fn collect(adapter: &Adapter, root: Node<'_>, source: &[u8], out: &mut Vec<Route>) {
    let Some(scope) = Module::read(root, source, &adapter.import) else {
        return;
    };
    for rule in &adapter.rules {
        if rule.declaration != Declaration::HttpRoute {
            continue;
        }
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&rule.query, root, source);
        while let Some(m) = matches.next() {
            let capture = |name| {
                let index = rule.query.capture_index_for_name(name)?;
                m.nodes_for_capture_index(index).next()
            };
            let text = |name| capture(name)?.utf8_text(source).ok();
            let Some(decorator) = capture("target") else {
                continue;
            };
            let Some(args) = decorator.named_child(0).and_then(arguments) else {
                continue;
            };
            if let Some(receiver) = text("name")
                && let Some(path) = capture("path").and_then(|n| literal(n, source))
                && let Some(handler) = text("handler")
                && let Some(definition) = capture("resource")
                && !definition.has_error()
                && let Some(verb) = text("method")
                && scope
                    .replaced
                    .get(&(receiver, verb))
                    .is_none_or(|at| *at > decorator.start_byte())
                && let Some(verbs) = methods(verb, args, source)
            {
                for path in scope.paths(receiver, decorator.start_byte(), path) {
                    for method in &verbs {
                        out.push(Route {
                            method: method.clone(),
                            path: path.clone(),
                            handler: handler.to_owned(),
                            handler_line: definition.start_position().row as u32 + 1,
                            start_line: decorator.start_position().row as u32 + 1,
                            end_line: decorator.end_position().row as u32 + 1,
                        });
                    }
                }
            }
        }
    }
}
