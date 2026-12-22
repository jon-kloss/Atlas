//! Pair literal clap builders with written ArgMatches dispatch. No implicit
//! handler by spelling, macro expansion, or inference across functions.

use std::collections::{HashMap, HashSet};

use tree_sitter::{Node, Query, QueryCursor, StreamingIterator};

fn text<'s>(node: Node<'_>, src: &'s [u8]) -> Option<&'s str> {
    node.utf8_text(src).ok()
}

fn literal<'s>(node: Node<'_>, src: &'s [u8]) -> Option<&'s str> {
    if node.kind() != "string_literal" {
        return None;
    }
    let name = text(node, src)?.strip_prefix('"')?.strip_suffix('"')?;
    (!name.is_empty() && !name.contains('\\') && !name.chars().any(char::is_control))
        .then_some(name)
}

// A file-local module or import can hide the external crate even above the
// declaration. Do not infer crate identity from the qualified name alone.
fn shadows_clap(stmt: Node<'_>, src: &[u8]) -> bool {
    if stmt.kind() == "mod_item" {
        return stmt.child_by_field_name("name").and_then(|n| text(n, src)) == Some("clap");
    }
    if !matches!(stmt.kind(), "use_declaration" | "extern_crate_declaration") {
        return false;
    }
    let mut pending = vec![stmt];
    while let Some(node) = pending.pop() {
        if let Some(alias) = node.child_by_field_name("alias") {
            if text(alias, src) == Some("clap") {
                return true;
            }
        } else if let Some(arg) = node.child_by_field_name("argument") {
            pending.push(arg);
        } else if let Some(list) = node.child_by_field_name("list") {
            pending.push(list);
        } else if node.kind() == "use_list" {
            pending.extend(node.named_children(&mut node.walk()));
        } else if node.kind() != "extern_crate_declaration"
            && text(node.child_by_field_name("name").unwrap_or(node), src) == Some("clap")
        {
            return true;
        }
    }
    false
}

fn constructors<'s>(root: Node<'_>, src: &'s [u8]) -> HashSet<&'s str> {
    let mut names: HashSet<&'s str> = HashSet::from(["clap::Command"]);
    for stmt in root.named_children(&mut root.walk()) {
        if shadows_clap(stmt, src) {
            return HashSet::new();
        }
        if stmt.kind() != "use_declaration" {
            continue;
        }
        let Some(arg) = stmt.child_by_field_name("argument") else {
            continue;
        };
        let mut add = |item: Node<'_>, expected| {
            let path = if item.kind() == "use_as_clause" {
                item.child_by_field_name("path").unwrap_or(item)
            } else {
                item
            };
            if text(path, src) == Some(expected) {
                names.insert(
                    item.child_by_field_name("alias")
                        .and_then(|n| text(n, src))
                        .unwrap_or("Command"),
                );
            }
        };
        if let Some(list) = arg.child_by_field_name("list")
            && arg.child_by_field_name("path").and_then(|p| text(p, src)) == Some("clap")
        {
            for item in list.named_children(&mut list.walk()) {
                add(item, "Command");
            }
        } else {
            add(arg, "clap::Command");
        }
    }
    names
}

fn method<'t, 's>(node: Node<'t>, src: &'s [u8]) -> Option<(Node<'t>, &'s str, Node<'t>)> {
    let function = node.child_by_field_name("function")?;
    let receiver = function.child_by_field_name("value")?;
    let name = text(function.child_by_field_name("field")?, src)?;
    Some((receiver, name, node.child_by_field_name("arguments")?))
}

struct Command<'t, 's> {
    name: &'s str,
    site: Node<'t>,
    aliases: Vec<(&'s str, Node<'t>)>,
    children: Vec<Node<'t>>,
}

fn builder<'t, 's>(
    mut node: Node<'t>,
    src: &'s [u8],
    constructors: &HashSet<&str>,
) -> Option<Command<'t, 's>> {
    let mut children = Vec::new();
    let mut aliases = Vec::new();
    while let Some((receiver, name, args)) = method(node, src) {
        match name {
            "subcommand" => children.push(args.named_child(0)?),
            "alias" | "visible_alias" => {
                let alias = args.named_child(0)?;
                aliases.push((literal(alias, src)?, alias));
            }
            "about"
            | "version"
            | "author"
            | "arg"
            | "subcommand_required"
            | "arg_required_else_help" => {}
            _ => return None,
        }
        node = receiver;
    }
    let factory = text(node.child_by_field_name("function")?, src)?.strip_suffix("::new")?;
    if !constructors.contains(factory) {
        return None;
    }
    let site = node.child_by_field_name("arguments")?.named_child(0)?;
    Some(Command {
        name: literal(site, src)?,
        site,
        aliases,
        children,
    })
}

// Only the adjacent, unshadowed local binding in a free function. A second
// statement between construction and dispatch could replace the receiver.
fn dispatch<'t, 's>(function: Node<'t>, src: &'s [u8]) -> Option<(Node<'t>, Node<'t>, &'s str)> {
    if function
        .child_by_field_name("parameters")?
        .named_child_count()
        != 0
    {
        return None;
    }
    let body = function.child_by_field_name("body")?;
    let mut cursor = body.walk();
    let mut stmts = body.named_children(&mut cursor).filter(|n| !n.is_extra());
    let binding = stmts.next()?;
    let mut branch = stmts.next()?;
    if binding.kind() != "let_declaration" || stmts.next().is_some() {
        return None;
    }
    if branch.kind() == "expression_statement" {
        branch = branch.named_child(0)?;
    }
    let receiver = text(binding.child_by_field_name("pattern")?, src)?;
    let (command, method, _) = method(binding.child_by_field_name("value")?, src)?;
    if !matches!(method, "get_matches" | "get_matches_from") {
        return None;
    }
    Some((command, branch, receiver))
}

type Arms<'t, 's> = HashMap<Option<&'s str>, (Node<'t>, &'s str)>;

fn arms<'t, 's>(branch: Node<'t>, receiver: &str, src: &'s [u8]) -> Option<Arms<'t, 's>> {
    if branch.kind() != "match_expression" {
        return None;
    }
    let (object, method, args) = method(branch.child_by_field_name("value")?, src)?;
    if method != "subcommand" || args.named_child_count() != 0 || text(object, src)? != receiver {
        return None;
    }
    let block = branch.child_by_field_name("body")?;
    let mut arms = HashMap::new();
    for arm in block
        .named_children(&mut block.walk())
        .filter(|n| !n.is_extra())
    {
        let pattern = arm.child_by_field_name("pattern")?;
        if pattern.child_by_field_name("condition").is_some() {
            return None;
        }
        let (key, local) = match text(pattern, src)? {
            "_" => break,
            "None" => (None, ""),
            _ => {
                let some = pattern.named_child(0)?;
                if text(some.child_by_field_name("type")?, src)? != "Some" {
                    return None;
                }
                let pair = some.named_child(1)?;
                if pair.kind() != "tuple_pattern" {
                    return None;
                }
                let name = literal(pair.named_child(0)?, src)?;
                let local = pair.named_child(1).and_then(|n| text(n, src)).unwrap_or("");
                (Some(name), local)
            }
        };
        if arms.insert(key, (arm, local)).is_some() {
            return None;
        }
    }
    Some(arms)
}

pub(crate) fn bind(
    root: Node<'_>,
    src: &[u8],
    query: &Query,
    mut emit: impl FnMut(String, Node<'_>, &str, u32),
) {
    let constructors = constructors(root, src);
    let mut functions = HashMap::new();
    let mut pending = Vec::new();
    for item in root
        .named_children(&mut root.walk())
        .filter(|n| n.kind() == "function_item")
    {
        if let Some(name) = item.child_by_field_name("name").and_then(|n| text(n, src)) {
            let line = item.start_position().row as u32 + 1;
            functions
                .entry(name)
                .and_modify(|v| *v = None)
                .or_insert(Some(line));
        }
        if let Some((node, branch, receiver)) = dispatch(item, src)
            && let Some(cmd) = builder(node, src, &constructors)
        {
            pending.push((cmd, branch, receiver, String::new()));
        }
    }
    let mut callbacks = HashMap::new();
    let (Some(pattern_id), Some(handler_id)) = (
        query.capture_index_for_name("name"),
        query.capture_index_for_name("handler"),
    ) else {
        return;
    };
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, root, src);
    while let Some(m) = matches.next() {
        let mut patterns = m.nodes_for_capture_index(pattern_id);
        let mut handlers = m.nodes_for_capture_index(handler_id);
        if let Some(arm) = patterns.next().and_then(|n| n.parent())
            && let Some(handler) = handlers.next().and_then(|n| text(n, src))
            && patterns.next().is_none()
            && handlers.next().is_none()
            && let Some(&Some(line)) = functions.get(handler)
        {
            callbacks.insert(arm.start_byte(), (handler, line));
        }
    }

    while let Some((cmd, branch, receiver, prefix)) = pending.pop() {
        let Some(arms) = arms(branch, receiver, src) else {
            continue;
        };
        let mut register = |command: &Command<'_, '_>, arm: Node<'_>, local: &str, parent: &str| {
            if let Some(&(handler, line)) = callbacks.get(&arm.start_byte())
                && handler != receiver
                && handler != local
            {
                let mut seen = HashSet::new();
                for (name, site) in std::iter::once((command.name, command.site))
                    .chain(command.aliases.iter().copied())
                {
                    if seen.insert(name) {
                        emit(format!("{parent}{name}"), site, handler, line);
                    }
                }
            }
        };
        if let Some(&(arm, _)) = arms.get(&None) {
            register(&cmd, arm, "", &prefix);
        }
        let parent = format!("{prefix}{} ", cmd.name);
        for node in cmd.children {
            let Some(child) = builder(node, src, &constructors) else {
                continue;
            };
            let Some(&(arm, local)) = arms.get(&Some(child.name)) else {
                continue;
            };
            if let Some(nested) = arm.child_by_field_name("value")
                && nested.kind() == "match_expression"
                && !local.is_empty()
            {
                pending.push((child, nested, local, parent.clone()));
            } else {
                register(&child, arm, local, &parent);
            }
        }
    }
}
