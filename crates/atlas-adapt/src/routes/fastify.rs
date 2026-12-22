//! A Fastify route belongs to a const instance or to the first parameter
//! of an inline plugin mounted on one. Walk outwards from the actual call.
//! Missing evidence at any level invalidates the entire path.

use std::collections::HashSet;
use std::sync::OnceLock;

use atlas_core::Lang;
use tree_sitter::{Node, Query, QueryCursor, StreamingIterator};

use super::{Bindings, Route, literal};

fn plain_options(object: Node<'_>, source: &[u8]) -> bool {
    let mut seen = HashSet::new();
    for field in object.named_children(&mut object.walk()) {
        if field.is_extra() {
            continue;
        }
        let Some(key) = field.child_by_field_name("key") else {
            return false;
        };
        if field.kind() != "pair" || key.kind() != "property_identifier" {
            return false;
        }
        let Ok(name) = key.utf8_text(source) else {
            return false;
        };
        // path and url name the same option.
        let name = if name == "path" { "url" } else { name };
        if name.contains('\\') || name == "__proto__" || !seen.insert(name) {
            return false;
        }
    }
    true
}

// Only follow callbacks with simple, distinct parameters and no local
// declarations. Otherwise a parameter or local could hide the handler.
fn plugin_scope(body: Node<'_>, source: &[u8], receiver: &str, handler: &str) -> Option<()> {
    if body.kind() != "statement_block"
        || body
            .named_children(&mut body.walk())
            .any(|n| !n.is_extra() && n.kind() != "expression_statement")
    {
        return None;
    }
    let callback = body.parent()?;
    if callback
        .child_by_field_name("name")
        .is_some_and(|n| n.utf8_text(source) == Ok(handler))
    {
        return None;
    }
    if let Some(single) = callback.child_by_field_name("parameter") {
        return (single.utf8_text(source).ok()? == receiver && receiver != handler).then_some(());
    }
    let params = callback.child_by_field_name("parameters")?;
    let mut seen = HashSet::new();
    for param in params.named_children(&mut params.walk()) {
        if param.is_extra() {
            continue;
        }
        let id = match param.kind() {
            "identifier" => param,
            "required_parameter" if param.child_by_field_name("value").is_none() => {
                param.named_child(0)?
            }
            _ => return None,
        };
        let name = id.utf8_text(source).ok()?;
        if id.kind() != "identifier"
            || name == handler
            || (seen.is_empty() && name != receiver)
            || !seen.insert(name)
        {
            return None;
        }
    }
    (!seen.is_empty()).then_some(())
}

fn mount<'a>(lang: Lang, call: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    // This query describes the enclosing scope, not a standalone entry.
    static JS: OnceLock<Query> = OnceLock::new();
    static TS: OnceLock<Query> = OnceLock::new();
    let cache = match lang {
        Lang::JavaScript => &JS,
        Lang::TypeScript => &TS,
        _ => return None,
    };
    let query = cache.get_or_init(|| {
        Query::new(
            &call.language(),
            include_str!("../../builtins/fastify-plugin.scm"),
        )
        .expect("built-in Fastify plugin query")
    });
    let mut cursor = QueryCursor::new();
    cursor.set_max_start_depth(Some(0));
    let mut matches = cursor.matches(query, call, source);
    let m = matches.next()?;
    let prefix = m
        .nodes_for_capture_index(query.capture_index_for_name("path")?)
        .next();
    match prefix {
        None => Some(""),
        Some(value) => {
            if !plain_options(value.parent()?.parent()?, source) {
                return None;
            }
            let path = literal(value.utf8_text(source).ok()?)?;
            (path.is_empty() || path.starts_with('/')).then_some(path)
        }
    }
}

fn instance(
    program: Node<'_>,
    before: usize,
    receiver: &str,
    source: &[u8],
    bindings: &Bindings<'_>,
) -> bool {
    for stmt in program.named_children(&mut program.walk()) {
        if stmt.end_byte() > before {
            break;
        }
        let decl = stmt.child_by_field_name("declaration").unwrap_or(stmt);
        if stmt.has_error()
            || decl.kind() != "lexical_declaration"
            || decl
                .child_by_field_name("kind")
                .is_none_or(|n| n.kind() != "const")
        {
            continue;
        }
        for item in decl.named_children(&mut decl.walk()) {
            if let Some(name) = item.child_by_field_name("name")
                && name.kind() == "identifier"
                && name.utf8_text(source) == Ok(receiver)
                && let Some(init) = item.child_by_field_name("value")
                && init.kind() == "call_expression"
                && let Some(factory) = init.child_by_field_name("function")
                && factory.kind() == "identifier"
                && let Ok(factory) = factory.utf8_text(source)
            {
                return bindings.factories.contains(factory)
                    && !bindings.assigned.contains(factory);
            }
        }
    }
    false
}

fn full_path(
    lang: Lang,
    mut call: Node<'_>,
    source: &[u8],
    bindings: &Bindings<'_>,
    handler: &str,
    path: &str,
) -> Option<String> {
    let mut parts = vec![path];
    loop {
        let member = call.child_by_field_name("function")?;
        let receiver = member
            .child_by_field_name("object")?
            .utf8_text(source)
            .ok()?;
        let property = member
            .child_by_field_name("property")?
            .utf8_text(source)
            .ok()?;
        if bindings.assigned.contains(receiver) || bindings.replaced.contains(&(receiver, property))
        {
            return None;
        }
        let mut statement = call.parent()?;
        if statement.kind() == "await_expression" {
            statement = statement.parent()?;
        }
        if statement.kind() != "expression_statement" {
            return None;
        }
        let scope = statement.parent()?;
        if scope.kind() == "program" {
            if !instance(scope, statement.start_byte(), receiver, source, bindings) {
                return None;
            }
            break;
        }
        plugin_scope(scope, source, receiver, handler)?;
        let callback = scope.parent()?;
        let args = callback.parent()?;
        if args.kind() != "arguments" || args.named_child(0)? != callback {
            return None;
        }
        call = args.parent()?;
        let prefix = mount(lang, call, source)?;
        if !prefix.is_empty() {
            parts.push(prefix.strip_suffix('/').unwrap_or(prefix));
        }
    }
    parts.reverse();
    Some(parts.concat())
}

pub(super) fn bind<'tree>(
    lang: Lang,
    source: &[u8],
    bindings: &Bindings<'_>,
    capture: impl Fn(&str) -> Option<Node<'tree>>,
) -> Option<Route> {
    let handler = capture("handler")?.utf8_text(source).ok()?;
    if bindings.assigned.contains(handler) {
        return None;
    }
    let handler_line = *bindings.handlers.get(handler)?;
    let path = literal(capture("path")?.utf8_text(source).ok()?)?;
    if !path.starts_with('/') {
        return None;
    }
    let verb = capture("method")?;
    let text = verb.utf8_text(source).ok()?;
    // The member property is the verb in shorthand and "route" otherwise.
    let property = capture("target").unwrap_or(verb);
    let call = property.parent()?.parent()?;
    let args = call.child_by_field_name("arguments")?;
    let options = args
        .named_children(&mut args.walk())
        .find(|n| n.kind() == "object");
    if options.is_some_and(|opts| !plain_options(opts, source)) {
        return None;
    }
    let method = if verb.kind() == "string" {
        let key = capture("handler")?.parent()?.child_by_field_name("key")?;
        if key.utf8_text(source).ok()? != "handler" {
            return None;
        }
        literal(text)?
    } else {
        if let Some(opts) = options
            && opts.named_children(&mut opts.walk()).any(|n| {
                n.child_by_field_name("key")
                    .is_some_and(|key| key.utf8_text(source) == Ok("handler"))
            })
        {
            return None;
        }
        text
    };
    Some(Route {
        method: method.to_ascii_uppercase(),
        path: full_path(lang, call, source, bindings, handler, path)?,
        handler: handler.to_owned(),
        handler_line,
        start_line: call.start_position().row as u32 + 1,
        end_line: call.end_position().row as u32 + 1,
    })
}
