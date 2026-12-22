//! Literal script references. Only follow a unique, top-level const back
//! to its imported client. A possible shadow anywhere in the file makes
//! that spelling ambiguous, so leave it out rather than guess the scope.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use atlas_core::{EdgeKind, Lang};
use atlas_parse::lang;
use serde::Deserialize;
use tree_sitter::{Node, Parser, Query, QueryCursor, StreamingIterator};

use super::{Evidence, Kind, sql};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Client {
    Database,
    Queue,
    Worker,
    Connect,
    Config,
}

type Imports = BTreeMap<String, BTreeMap<String, Client>>;

static IMPORTS: LazyLock<Imports> = LazyLock::new(|| {
    toml::from_str(include_str!("clients.toml")).expect("built-in resource bindings")
});

static QUERIES: LazyLock<BTreeMap<Lang, Query>> = LazyLock::new(|| {
    [Lang::JavaScript, Lang::TypeScript, Lang::Tsx]
        .into_iter()
        .map(|lang| {
            let grammar = lang::language(lang).expect("script grammar");
            let query = Query::new(&grammar, include_str!("script.scm")).expect("resource query");
            (lang, query)
        })
        .collect()
});

#[derive(Default)]
struct Bindings<'a> {
    imports: BTreeMap<String, Option<Client>>,
    locals: BTreeMap<&'a str, Option<Node<'a>>>,
}

impl<'a> Bindings<'a> {
    fn import(&mut self, lang: Lang, node: Node<'_>, source: &'a str) {
        let mut imports = Vec::new();
        (lang::spec(lang).unwrap().imports)(node, source.as_bytes(), &mut imports);
        // Conservatively skip the entire clause for mixed type/value imports.
        let types = source[node.byte_range()]
            .split(|c: char| !c.is_alphanumeric())
            .any(|s| s == "type");
        for raw in imports {
            let exports = IMPORTS.get(&raw.import.module);
            for name in raw.import.names {
                let local = name.alias.as_deref().unwrap_or(&name.name);
                if local == "process" {
                    self.locals.insert("process", None);
                }
                let client = exports
                    .and_then(|e| e.get(&name.name))
                    .copied()
                    .filter(|_| !types);
                self.imports
                    .entry(local.to_owned())
                    .and_modify(|v| *v = None)
                    .or_insert(client);
            }
        }
    }

    fn bind(&mut self, name: Node<'a>, source: &'a str) {
        let binding = name
            .parent()
            .filter(|n| n.kind() == "variable_declarator")
            .filter(|_| name.kind() == "identifier")
            .filter(|n| {
                n.parent().is_some_and(|decl| {
                    decl.child_by_field_name("kind")
                        .is_some_and(|k| k.kind() == "const")
                        && decl.parent().is_some_and(|p| p.kind() == "program")
                })
            })
            .and_then(|n| n.child_by_field_name("value"));
        for word in source[name.byte_range()]
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        {
            if !word.is_empty() {
                self.locals
                    .entry(word)
                    .and_modify(|v| *v = None)
                    .or_insert(binding);
            }
        }
    }

    fn imported(&self, local: &str) -> Option<Client> {
        if self.locals.contains_key(local) {
            return None;
        }
        *self.imports.get(local)?
    }

    fn receiver(&self, node: Node<'a>, source: &'a str) -> Option<(Client, Option<Node<'a>>)> {
        let local = &source[node.byte_range()];
        if let Some(Client::Config) = self.imported(local) {
            return Some((Client::Config, None));
        }
        let value = (*self.locals.get(local)?)?;
        if value.end_byte() > node.start_byte() || value.has_error() {
            return None;
        }
        let field = match value.kind() {
            "new_expression" => "constructor",
            "call_expression" => "function",
            _ => return None,
        };
        let constructor = value.child_by_field_name(field)?;
        match (field, self.imported(&source[constructor.byte_range()])?) {
            ("constructor", Client::Queue) => Some((Client::Queue, Some(value))),
            ("constructor", Client::Database) => Some((Client::Database, None)),
            ("function", Client::Connect) => Some((Client::Connect, None)),
            _ => None,
        }
    }
}

pub(super) fn scan(source: &str, lang: Lang, out: &mut Evidence<'_>) {
    let mut parser = Parser::new();
    parser
        .set_language(&lang::language(lang).unwrap())
        .expect("script grammar");
    let Some(tree) = parser.parse(source, None) else {
        return;
    };
    let query = &QUERIES[&lang];
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), source.as_bytes());
    let mut bindings = Bindings::default();
    let mut uses = Vec::new();
    while let Some(m) = matches.next() {
        for capture in m.captures {
            let node = capture.node;
            match query.capture_names()[capture.index as usize] {
                "name" => bindings.bind(node, source),
                _ if node.has_error() => continue,
                "resource" => uses.push(node),
                _ => match node.kind() {
                    "import_statement" => bindings.import(lang, node, source),
                    "call_expression" | "new_expression" => uses.push(node),
                    _ => {}
                },
            }
        }
    }
    for node in uses {
        project(node, source, &bindings, out);
    }
}

fn argument(node: Node<'_>, index: u32) -> Option<Node<'_>> {
    let args = node.child_by_field_name("arguments")?;
    if args.kind() != "arguments" {
        return None;
    }
    let mut cursor = args.walk();
    args.named_children(&mut cursor)
        .filter(|arg| !arg.is_extra())
        .nth(index as usize)
}

fn literal<'a>(node: Node<'_>, source: &'a str) -> Option<&'a str> {
    if node.kind() != "string" || node.has_error() {
        return None;
    }
    let raw = &source[node.byte_range()];
    let inner = raw.get(1..raw.len().checked_sub(1)?)?;
    (!inner.contains('\\')).then_some(inner)
}

fn env_read(key: Node<'_>) -> bool {
    let Some(mut access) = key.parent() else {
        return false;
    };
    while let Some(parent) = access.parent() {
        match parent.kind() {
            "parenthesized_expression" | "as_expression" | "non_null_expression" => access = parent,
            "assignment_expression" | "augmented_assignment_expression" | "for_in_statement" => {
                return parent.child_by_field_name("left") != Some(access);
            }
            "unary_expression" => {
                return parent
                    .child_by_field_name("operator")
                    .is_none_or(|op| op.kind() != "delete");
            }
            "update_expression" | "array_pattern" | "pair_pattern" => return false,
            _ => break,
        }
    }
    true
}

fn project<'a>(
    node: Node<'a>,
    source: &'a str,
    bindings: &Bindings<'a>,
    out: &mut Evidence<'_>,
) -> Option<()> {
    use EdgeKind::{ConfiguredBy, Receives, Sends};

    let start = node.start_position();
    let (line, column) = (start.row as u32 + 1, start.column as u32);
    let (kind, name, effect) = match node.kind() {
        "property_identifier" | "string" => {
            if bindings.locals.contains_key("process") || !env_read(node) {
                return None;
            }
            let key = if node.kind() == "string" {
                literal(node, source)?
            } else {
                &source[node.byte_range()]
            };
            (Kind::Env, key, ConfiguredBy)
        }
        "new_expression" => {
            let constructor = node.child_by_field_name("constructor")?;
            if !matches!(
                bindings.imported(&source[constructor.byte_range()]),
                Some(Client::Worker)
            ) {
                return None;
            }
            let processor = argument(node, 1)?;
            if !matches!(
                processor.kind(),
                "identifier" | "arrow_function" | "function_expression"
            ) {
                return None;
            }
            (Kind::Queue, literal(argument(node, 0)?, source)?, Receives)
        }
        _ => {
            let function = node.child_by_field_name("function")?;
            let receiver = function.child_by_field_name("object")?;
            let method = function.child_by_field_name("property")?;
            let (client, init) = bindings.receiver(receiver, source)?;
            let first = argument(node, 0)?;
            match (client, &source[method.byte_range()]) {
                (Client::Database, "query") => {
                    let pos = first.start_position();
                    sql::scan(
                        literal(first, source)?,
                        pos.row as u32 + 1,
                        pos.column as u32 + 1,
                        out,
                    );
                    return Some(());
                }
                (Client::Queue, "add") => {
                    (Kind::Queue, literal(argument(init?, 0)?, source)?, Sends)
                }
                (Client::Connect, "publish") => (Kind::Topic, literal(first, source)?, Sends),
                (Client::Connect, "subscribe") => (Kind::Topic, literal(first, source)?, Receives),
                (Client::Config, "get") => (Kind::Config, literal(first, source)?, ConfiguredBy),
                _ => return None,
            }
        }
    };
    out.push(kind, name, effect, line, column);
    Some(())
}
