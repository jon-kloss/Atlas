//! Bind only literal registrations on chains rooted at a known constructor.
//! Work from the outer router inwards so a dynamic mount cannot turn into
//! a false unprefixed route. Nothing expands macros or follows arbitrary calls.

use std::collections::{HashMap, HashSet};

use atlas_core::Lang;
use atlas_parse::lang::spec;
use tree_sitter::{Node, QueryCursor, StreamingIterator};

use super::{Route, literal};
use crate::{Adapter, Declaration};

type Captures<'t> = HashMap<usize, Vec<Candidate<'t>>>;

struct Candidate<'t> {
    method: Node<'t>,
    resource: Option<Node<'t>>,
    path: Node<'t>,
    handler: Node<'t>,
    start: Node<'t>,
    end: Node<'t>,
}

struct Module<'a, 't> {
    source: &'a [u8],
    axum: bool,
    imports: HashMap<String, String>,
    functions: HashMap<&'a str, Node<'t>>,
    captures: Captures<'t>,
}

pub(super) fn collect(adapter: &Adapter, root: Node<'_>, source: &[u8], out: &mut Vec<Route>) {
    let captures = candidates(adapter, root, source);
    if captures.is_empty() {
        return;
    }
    let mut module = Module {
        source,
        axum: adapter.name == "axum",
        imports: HashMap::new(),
        functions: HashMap::new(),
        captures,
    };
    let Some(rust) = spec(Lang::Rust) else {
        return;
    };
    // Reuse the grammar's grouped/aliased use handling even on a cold
    // index without references. Only module-level imports are in scope.
    let mut imports = Vec::new();
    let mut ambiguous = HashSet::new();
    for item in root.named_children(&mut root.walk()) {
        match item.kind() {
            "use_declaration" => (rust.imports)(item, source, &mut imports),
            "function_item" => {
                if let Some(id) = item.child_by_field_name("name") {
                    let name = module.text(id);
                    if module.functions.insert(name, item).is_some() {
                        ambiguous.insert(name);
                    }
                }
            }
            "mod_item"
                if item
                    .child_by_field_name("name")
                    .is_some_and(|n| module.text(n) == adapter.import) =>
            {
                return;
            }
            _ => {}
        }
    }
    for name in ambiguous {
        module.functions.remove(name);
    }
    for raw in imports {
        let import = raw.import;
        for name in import.names {
            let path = format!("{}::{}", import.module, name.name);
            let local = name.alias.unwrap_or(name.name);
            module.functions.remove(local.as_str());
            module
                .imports
                .entry(local)
                .and_modify(String::clear)
                .or_insert(path);
        }
    }
    for function in root.named_children(&mut root.walk()) {
        if function.kind() == "function_item" {
            let _ = module.mount(function, out);
        }
    }
}

fn candidates<'t>(adapter: &Adapter, root: Node<'t>, source: &[u8]) -> Captures<'t> {
    let mut captures = Captures::new();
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
            let (Some(target), Some(method), Some(path), Some(handler)) = (
                capture("target"),
                capture("method"),
                capture("path"),
                capture("handler"),
            ) else {
                continue;
            };
            let attribute = target.kind() == "attribute_item";
            let key = if attribute {
                handler.parent()
            } else {
                Some(target)
            };
            let Some(key) = key else { continue };
            captures.entry(key.id()).or_default().push(Candidate {
                method,
                resource: capture("resource"),
                path,
                handler,
                start: if attribute {
                    target
                } else {
                    capture("name").unwrap_or(target)
                },
                end: target,
            });
        }
    }
    captures
}

// Simple immutable bindings in a single function. Reject parameter and
// local shadowing rather than attaching a route to a same-named function.
type Locals<'a, 't> = HashMap<&'a str, Option<Node<'t>>>;

impl<'a, 't> Module<'a, 't> {
    fn text(&self, node: Node<'_>) -> &'a str {
        node.utf8_text(self.source).unwrap_or_default()
    }

    fn resolve(&self, node: Node<'_>, locals: &Locals<'_, '_>) -> Option<String> {
        let path = self.text(node);
        let head = path.split("::").next()?;
        if locals.contains_key(head) {
            return None;
        }
        match self.imports.get(head) {
            Some(import) if !import.is_empty() => Some(format!("{import}{}", &path[head.len()..])),
            Some(_) => None,
            None => Some(path.to_owned()),
        }
    }

    fn mount(&self, function: Node<'t>, out: &mut Vec<Route>) -> Option<()> {
        let mut locals = HashMap::new();
        let params = function.child_by_field_name("parameters")?;
        for param in params.named_children(&mut params.walk()) {
            if param.is_extra() {
                continue;
            }
            let pattern = param.child_by_field_name("pattern")?;
            if pattern.kind() != "identifier" {
                return None;
            }
            locals.insert(self.text(pattern), None);
        }
        let body = function.child_by_field_name("body")?;
        let mut last = None;
        for stmt in body
            .named_children(&mut body.walk())
            .filter(|s| !s.is_extra())
        {
            last = match stmt.kind() {
                "let_declaration" => {
                    let pattern = stmt.child_by_field_name("pattern")?;
                    if pattern.kind() != "identifier" {
                        return None;
                    }
                    let value = stmt.child_by_field_name("value")?;
                    let immutable = !stmt
                        .named_children(&mut stmt.walk())
                        .any(|n| n.kind() == "mutable_specifier");
                    if locals
                        .insert(self.text(pattern), immutable.then_some(value))
                        .is_some()
                    {
                        return None;
                    }
                    Some(value)
                }
                "expression_statement" => stmt.named_child(0),
                "call_expression" | "identifier" => Some(stmt),
                _ => return None,
            };
        }
        self.follow(last?, &locals, out);
        Some(())
    }

    fn follow(&self, start: Node<'t>, locals: &Locals<'a, 't>, out: &mut Vec<Route>) {
        let mut pending = vec![(start, String::new(), false)];
        let mut seen = HashSet::new();
        while let Some((mut node, prefix, mounted)) = pending.pop() {
            if node.kind() == "identifier" {
                let name = self.text(node);
                match locals.get(name) {
                    Some(Some(value)) if value.end_byte() <= node.start_byte() => node = *value,
                    None if !self.axum && mounted => {
                        if let Some(def) = self.functions.get(name) {
                            self.emit(*def, &prefix, locals, out);
                        }
                        continue;
                    }
                    _ => continue,
                }
            }
            if !seen.insert(node.id()) {
                continue;
            }
            let Some(chain) = chain(node) else { continue };
            let Some(constructor) = self.resolve(chain.constructor, locals) else {
                continue;
            };
            let mut prefix = prefix;
            let resource = match (self.axum, constructor.as_str()) {
                (true, "axum::Router::new") | (false, "actix_web::App::new")
                    if chain.args.named_child_count() == 0 =>
                {
                    false
                }
                (false, "actix_web::HttpServer::new") if !mounted => {
                    if let Some(body) = factory_body(chain.args) {
                        pending.push((body, prefix, false));
                    }
                    continue;
                }
                (false, "actix_web::web::scope")
                    if mounted && chain.args.named_child_count() == 1 =>
                {
                    let Some(path) = chain.args.named_child(0).and_then(|n| self.path(n)) else {
                        continue;
                    };
                    prefix.push_str(path);
                    false
                }
                (false, "actix_web::web::resource") if mounted => true,
                _ => continue,
            };
            for (field, call) in chain.calls {
                match (self.axum, self.text(field)) {
                    (_, "route") => {
                        if argument(call, 0, if resource { 1 } else { 2 }).is_some() {
                            self.emit(call, &prefix, locals, out);
                        }
                    }
                    (true, "nest") => {
                        if let Some(path) = argument(call, 0, 2).and_then(|n| self.path(n))
                            && let Some(child) = argument(call, 1, 2)
                        {
                            pending.push((child, join(&prefix, path), true));
                        }
                    }
                    (false, "service") if !resource => {
                        if let Some(child) = argument(call, 0, 1) {
                            pending.push((child, prefix.clone(), true));
                        }
                    }
                    _ => break,
                }
            }
        }
    }

    fn path(&self, node: Node<'_>) -> Option<&'a str> {
        let path = literal(self.text(node))?;
        (node.kind() == "string_literal" && path.starts_with('/')).then_some(path)
    }

    fn verb(&self, c: &Candidate<'_>, locals: &Locals<'_, '_>) -> Option<String> {
        let resolve = |node| self.resolve(node, locals);
        let verb = if self.axum {
            if c.method.kind() == "field_identifier" {
                http(resolve(c.resource?)?.strip_prefix("axum::routing::")?)?;
                self.text(c.method).to_owned()
            } else {
                resolve(c.method)?
                    .strip_prefix("axum::routing::")?
                    .to_owned()
            }
        } else if c.end.kind() == "attribute_item" {
            if c.method.kind() == "string_literal" {
                if resolve(c.resource?)? != "actix_web::route" {
                    return None;
                }
                let method = literal(self.text(c.method))?;
                if method != method.to_ascii_uppercase() {
                    return None;
                }
                method.to_ascii_lowercase()
            } else {
                resolve(c.method)?.strip_prefix("actix_web::")?.to_owned()
            }
        } else {
            resolve(c.method)?
                .strip_prefix("actix_web::web::")?
                .to_owned()
        };
        http(&verb)
    }

    fn emit(&self, node: Node<'_>, prefix: &str, locals: &Locals<'_, '_>, out: &mut Vec<Route>) {
        let Some(candidates) = self.captures.get(&node.id()) else {
            return;
        };
        for c in candidates {
            let handler = self.text(c.handler);
            if !locals.contains_key(handler)
                && let Some(def) = self.functions.get(handler)
                && let Some(path) = self.path(c.path)
                && let Some(method) = self.verb(c, locals)
            {
                out.push(Route {
                    method,
                    path: if self.axum {
                        join(prefix, path)
                    } else {
                        format!("{prefix}{path}")
                    },
                    handler: handler.to_owned(),
                    handler_line: def.start_position().row as u32 + 1,
                    start_line: c.start.start_position().row as u32 + 1,
                    end_line: c.end.end_position().row as u32 + 1,
                });
            }
        }
    }
}

fn http(verb: &str) -> Option<String> {
    matches!(
        verb,
        "get" | "post" | "put" | "patch" | "delete" | "options" | "head"
    )
    .then(|| verb.to_ascii_uppercase())
}

fn join(prefix: &str, path: &str) -> String {
    if !prefix.is_empty() && path == "/" {
        prefix.to_owned()
    } else {
        format!("{}{path}", prefix.strip_suffix('/').unwrap_or(prefix))
    }
}

fn argument(call: Node<'_>, i: u32, count: usize) -> Option<Node<'_>> {
    let args = call.child_by_field_name("arguments")?;
    (args.named_child_count() == count).then(|| args.named_child(i))?
}

struct Chain<'t> {
    constructor: Node<'t>,
    args: Node<'t>,
    calls: Vec<(Node<'t>, Node<'t>)>,
}

fn chain(mut call: Node<'_>) -> Option<Chain<'_>> {
    let mut calls = Vec::new();
    loop {
        let function = call.child_by_field_name("function")?;
        if function.kind() != "field_expression" {
            calls.reverse();
            return Some(Chain {
                constructor: function,
                args: call.child_by_field_name("arguments")?,
                calls,
            });
        }
        calls.push((function.child_by_field_name("field")?, call));
        call = function.child_by_field_name("value")?;
    }
}

// HttpServer::new(|| App::new()...) with no closure-local bindings.
fn factory_body(args: Node<'_>) -> Option<Node<'_>> {
    let closure = args.named_child(0)?;
    if args.named_child_count() != 1
        || closure.kind() != "closure_expression"
        || closure
            .child_by_field_name("parameters")?
            .named_child_count()
            != 0
    {
        return None;
    }
    let body = closure.child_by_field_name("body")?;
    if body.kind() == "block" && body.named_child_count() == 1 {
        body.named_child(0)
    } else {
        Some(body)
    }
}
