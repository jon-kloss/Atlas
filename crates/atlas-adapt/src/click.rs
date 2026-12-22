//! Click decorators create objects in module order. Only a proven group
//! can register children. An add_command alias retains the original callback.

use std::collections::{HashMap, HashSet};

use tree_sitter::{Node, Query, QueryCursor, StreamingIterator};

enum Binding {
    Module,
    Factory {
        group: bool,
    },
    Command {
        group: bool,
        path: String,
        line: u32,
    },
}

type Scope<'a> = HashMap<&'a str, Binding>;

fn imports<'a>(scope: &mut Scope<'a>, node: Node<'_>, src: &'a [u8]) {
    let module = node.child_by_field_name("module_name");
    let from_click = module.is_some_and(|m| m.utf8_text(src) == Ok("click"));
    let mut cursor = node.walk();
    if node
        .named_children(&mut cursor)
        .any(|n| n.kind() == "wildcard_import")
    {
        scope.clear();
        return;
    }
    for item in node.children_by_field_name("name", &mut cursor) {
        let name = item.child_by_field_name("name").unwrap_or(item);
        let Ok(name) = name.utf8_text(src) else {
            continue;
        };
        let alias = item
            .child_by_field_name("alias")
            .and_then(|n| n.utf8_text(src).ok());
        let local = alias.unwrap_or_else(|| name.split('.').next().unwrap_or(name));
        scope.remove(local);
        if module.is_none() && name == "click" {
            scope.insert(local, Binding::Module);
        } else if from_click && matches!(name, "command" | "group") {
            scope.insert(
                local,
                Binding::Factory {
                    group: name == "group",
                },
            );
        }
    }
}

fn literal(node: Node<'_>, src: &[u8]) -> Option<String> {
    if node.kind() != "string" {
        return None;
    }
    let raw = node.utf8_text(src).ok()?;
    let quote = raw.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let name = raw.strip_prefix(quote)?.strip_suffix(quote)?;
    (!name.is_empty() && !name.contains([quote, '\\']) && !name.chars().any(char::is_control))
        .then(|| name.to_owned())
}

// A dynamic name must never fall back to the function's name.
fn command_name(call: Node<'_>, src: &[u8], handler: &str) -> Option<String> {
    let mut name = None;
    if let Some(args) = call.child_by_field_name("arguments") {
        for (index, arg) in args.named_children(&mut args.walk()).enumerate() {
            let value = match arg.kind() {
                "keyword_argument" => {
                    if arg.child_by_field_name("name")?.utf8_text(src).ok()? != "name" {
                        continue;
                    }
                    arg.child_by_field_name("value")?
                }
                "string" if index == 0 => arg,
                "comment" => continue,
                _ => return None,
            };
            if name.replace(literal(value, src)?).is_some() {
                return None;
            }
        }
    }
    if name.is_some() {
        return name;
    }
    // Click 8.2+ drops a conventional suffix before converting underscores.
    let lower = handler.to_lowercase();
    let stem = ["_command", "_cmd", "_group", "_grp"]
        .iter()
        .find_map(|suffix| lower.strip_suffix(suffix))
        .unwrap_or(&lower);
    (!stem.is_empty()).then(|| stem.replace('_', "-"))
}

fn decorator(
    scope: &Scope<'_>,
    expr: Node<'_>,
    src: &[u8],
    handler: &str,
) -> Option<(String, bool)> {
    let factory = expr.child_by_field_name("function").unwrap_or(expr);
    let (parent, group) = if factory.kind() == "identifier" {
        let Binding::Factory { group } = scope.get(factory.utf8_text(src).ok()?)? else {
            return None;
        };
        ("", *group)
    } else {
        let receiver = factory.child_by_field_name("object")?.utf8_text(src).ok()?;
        let method = factory
            .child_by_field_name("attribute")?
            .utf8_text(src)
            .ok()?;
        let parent = match scope.get(receiver)? {
            Binding::Module => "",
            Binding::Command {
                group: true, path, ..
            } => path.as_str(),
            _ => return None,
        };
        match method {
            "command" => (parent, false),
            "group" => (parent, true),
            _ => return None,
        }
    };
    let name = command_name(expr, src, handler)?;
    let path = if parent.is_empty() {
        name
    } else {
        format!("{parent} {name}")
    };
    Some((path, group))
}

fn alias(scope: &Scope<'_>, call: Node<'_>, src: &[u8], handler: &str) -> Option<(String, u32)> {
    let receiver = call
        .child_by_field_name("function")?
        .child_by_field_name("object")?;
    let Binding::Command {
        group: true, path, ..
    } = scope.get(receiver.utf8_text(src).ok()?)?
    else {
        return None;
    };
    let Binding::Command { line, .. } = scope.get(handler)? else {
        return None;
    };
    let args = call.child_by_field_name("arguments")?;
    if args.named_child_count() != 2 {
        return None;
    }
    let mut name = args.named_child(1)?;
    if name.kind() == "keyword_argument" {
        if name.child_by_field_name("name")?.utf8_text(src).ok()? != "name" {
            return None;
        }
        name = name.child_by_field_name("value")?;
    }
    Some((format!("{path} {}", literal(name, src)?), *line))
}

/// Emit the full command label, declaration span, callback and symbol line.
/// Python symbol spans begin at the first decorator, not the def keyword.
pub(crate) fn bind(
    root: Node<'_>,
    src: &[u8],
    query: &Query,
    mut emit: impl FnMut(String, Node<'_>, &str, u32),
) {
    let mut sites = HashMap::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, root, src);
    while let Some(m) = matches.next() {
        let capture = |name| {
            m.nodes_for_capture_index(query.capture_index_for_name(name)?)
                .next()
        };
        if let Some(target) = capture("target")
            && let Some(name) = capture("name")
            && let Some(handler) = capture("handler").and_then(|n| n.utf8_text(src).ok())
        {
            sites.insert(target.start_byte(), (name, handler));
        }
    }
    let mut scope = Scope::new();
    let mut registered = HashSet::new();
    for stmt in root.named_children(&mut root.walk()) {
        let site = sites.get(&stmt.start_byte());
        match stmt.kind() {
            "import_statement" | "import_from_statement" => imports(&mut scope, stmt, src),
            "decorated_definition" | "function_definition" | "class_definition" => {
                let def = stmt.child_by_field_name("definition").unwrap_or(stmt);
                let Some(local) = def
                    .child_by_field_name("name")
                    .and_then(|n| n.utf8_text(src).ok())
                else {
                    continue;
                };
                let binding = site.and_then(|&(expr, handler)| {
                    decorator(&scope, expr, src, handler).map(|result| (expr, result))
                });
                scope.remove(local);
                if let Some((decl, (path, group))) = binding {
                    let line = stmt.start_position().row as u32 + 1;
                    registered.insert((path.clone(), line));
                    emit(path.clone(), decl, local, line);
                    scope.insert(local, Binding::Command { group, path, line });
                }
            }
            "expression_statement" => {
                if let Some(&(_, handler)) = site
                    && let Some(call) = stmt.named_child(0)
                    && let Some((path, line)) = alias(&scope, call, src, handler)
                    && registered.insert((path.clone(), line))
                {
                    emit(path, call, handler, line);
                } else if let Some(expr) = stmt.named_child(0)
                    && let Some(left) = expr.child_by_field_name("left")
                {
                    if left.kind() == "identifier"
                        && let Ok(name) = left.utf8_text(src)
                    {
                        scope.remove(name);
                    } else {
                        scope.clear();
                    }
                }
            }
            "comment" | "pass_statement" => {}
            // Do not carry evidence through conditional bindings or deletes.
            _ => scope.clear(),
        }
    }
}
