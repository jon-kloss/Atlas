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

// These embedded profiles share the three script grammars. Their queries
// are inline so they never involve repository file loading or override
// project manifests. Only the generic binding and projection live in Rust.
#[derive(Deserialize)]
struct Profile {
    adapter: Header,
    edge: Vec<Rule>,
}

#[derive(Deserialize)]
struct Header {
    name: String,
    detect: Detection,
}

#[derive(Deserialize)]
struct Detection {
    import: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    exports: Vec<String>,
    binding: Binding,
    #[serde(default)]
    resource_from_constructor: bool,
    kind: Effect,
    r#match: Kind,
    query: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Binding {
    Direct,
    Constructed,
    Factory,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Effect {
    Sql,
    Sends,
    Receives,
    ConfiguredBy,
}

struct Queries {
    bindings: Query,
    clients: Vec<ClientRule>,
}

struct ClientRule {
    module: String,
    rule: Rule,
    query: Query,
}

impl Queries {
    fn new(lang: Lang) -> Self {
        let grammar = lang::language(lang).expect("script grammar");
        let bindings = Query::new(&grammar, include_str!("script.scm")).expect("resource query");
        let mut clients = Vec::new();
        for data in [
            include_str!("pg.toml"),
            include_str!("bullmq.toml"),
            include_str!("mqtt.toml"),
            include_str!("config.toml"),
        ] {
            let Profile { adapter, edge } = toml::from_str(data).expect("built-in resource rules");
            for rule in edge {
                let query = Query::new(&grammar, &rule.query).expect(&adapter.name);
                clients.push(ClientRule {
                    module: adapter.detect.import.clone(),
                    rule,
                    query,
                });
            }
        }
        Self { bindings, clients }
    }
}

static QUERIES: LazyLock<BTreeMap<Lang, Queries>> = LazyLock::new(|| {
    [Lang::JavaScript, Lang::TypeScript, Lang::Tsx]
        .into_iter()
        .map(|lang| (lang, Queries::new(lang)))
        .collect()
});

#[derive(Default)]
struct Bindings<'a> {
    imports: BTreeMap<String, Option<(String, String)>>,
    locals: BTreeMap<&'a str, Option<Node<'a>>>,
}

impl<'a> Bindings<'a> {
    fn import(&mut self, lang: Lang, node: Node<'_>, source: &str) {
        let mut imports = Vec::new();
        (lang::spec(lang).unwrap().imports)(node, source.as_bytes(), &mut imports);
        // Conservatively skip the entire clause for mixed type/value imports.
        let types = source[node.byte_range()]
            .split(|c: char| !c.is_alphanumeric())
            .any(|s| s == "type");
        for raw in imports {
            for name in raw.import.names {
                let local = name.alias.unwrap_or_else(|| name.name.clone());
                let import = (!types).then(|| (raw.import.module.clone(), name.name));
                self.imports
                    .entry(local)
                    .and_modify(|v| *v = None)
                    .or_insert(import);
            }
        }
    }

    // Follow only binding patterns. Type annotations, property keys and
    // parameter defaults may use a client without shadowing it.
    fn bind(&mut self, name: Node<'a>, source: &'a str) {
        let mut stack = vec![name];
        while let Some(node) = stack.pop() {
            match node.kind() {
                "formal_parameters" | "rest_pattern" | "array_pattern" | "object_pattern" => {
                    stack.extend(node.named_children(&mut node.walk()));
                }
                "required_parameter" | "optional_parameter" => {
                    stack.extend(
                        node.child_by_field_name("pattern")
                            .or_else(|| node.child_by_field_name("name")),
                    );
                }
                "assignment_pattern" | "object_assignment_pattern" => {
                    stack.extend(node.child_by_field_name("left"))
                }
                "pair_pattern" => stack.extend(node.child_by_field_name("value")),
                "identifier" | "type_identifier" | "shorthand_property_identifier_pattern" => {
                    self.locals
                        .entry(&source[node.byte_range()])
                        .and_modify(|v| *v = None)
                        .or_insert_with(|| top_level_const(node));
                }
                _ => {}
            }
        }
    }

    fn target(&self, node: Node<'a>, source: &str, module: &str, rule: &Rule) -> Option<Node<'a>> {
        let (origin, binding) = match rule.binding {
            Binding::Direct => (node, node),
            Binding::Constructed | Binding::Factory => {
                let value = (*self.locals.get(&source[node.byte_range()])?)?;
                if value.end_byte() > node.start_byte() || value.has_error() {
                    return None;
                }
                let field = match (rule.binding, value.kind()) {
                    (Binding::Constructed, "new_expression") => "constructor",
                    (Binding::Factory, "call_expression") => "function",
                    _ => return None,
                };
                (value.child_by_field_name(field)?, value)
            }
        };
        let local = &source[origin.byte_range()];
        let (import, export) = self.imports.get(local)?.as_ref()?;
        (!self.locals.contains_key(local) && module == import && rule.exports.contains(export))
            .then_some(binding)
    }
}

fn top_level_const(node: Node<'_>) -> Option<Node<'_>> {
    let variable = node.parent()?;
    let decl = variable.parent()?;
    if variable.kind() == "variable_declarator"
        && decl.child_by_field_name("kind")?.kind() == "const"
        && decl.parent()?.kind() == "program"
    {
        variable.child_by_field_name("value")
    } else {
        None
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
    let queries = &QUERIES[&lang];
    let root = tree.root_node();
    let bindings = collect_bindings(root, lang, source, &queries.bindings, out);
    for client in &queries.clients {
        if !bindings
            .imports
            .values()
            .flatten()
            .any(|(path, _)| path == &client.module)
        {
            continue;
        }
        client.apply(&bindings, root, source, out);
    }
}

fn collect_bindings<'a>(
    root: Node<'a>,
    lang: Lang,
    source: &'a str,
    query: &Query,
    out: &mut Evidence<'_>,
) -> Bindings<'a> {
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, root, source.as_bytes());
    let mut bindings = Bindings::default();
    let mut keys = Vec::new();
    while let Some(m) = matches.next() {
        for capture in m.captures() {
            let node = capture.node;
            match query.capture_names()[capture.index as usize] {
                "name" => bindings.bind(node, source),
                _ if node.has_error() => continue,
                "resource" => keys.push(node),
                _ if node.kind() == "import_statement" => bindings.import(lang, node, source),
                _ => {}
            }
        }
    }
    if !bindings.locals.contains_key("process") && !bindings.imports.contains_key("process") {
        for key in keys.into_iter().filter(|key| env_read(*key)) {
            let name = if key.kind() == "property_identifier" {
                &source[key.byte_range()]
            } else if let Some(name) = literal(key, source) {
                name
            } else {
                continue;
            };
            out.push(
                Kind::Env,
                name,
                EdgeKind::ConfiguredBy,
                key.start_position(),
            );
        }
    }
    bindings
}

impl ClientRule {
    fn apply<'a>(
        &self,
        bindings: &Bindings<'a>,
        root: Node<'a>,
        source: &str,
        out: &mut Evidence<'_>,
    ) {
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&self.query, root, source.as_bytes());
        while let Some(m) = matches.next() {
            let capture = |label: &str| {
                m.captures()
                    .iter()
                    .find(|c| self.query.capture_names()[c.index as usize] == label)
                    .map(|c| c.node)
            };
            let (Some(site), Some(target)) = (capture("name"), capture("target")) else {
                continue;
            };
            if site.has_error() {
                continue;
            }
            let Some(binding) = bindings.target(target, source, &self.module, &self.rule) else {
                continue;
            };
            let resource = if self.rule.resource_from_constructor {
                argument(binding, 0)
            } else {
                capture("resource")
            };
            if let Some(resource) = resource
                && let Some(text) = literal(resource, source)
            {
                self.rule.project(site, resource, text, out);
            }
        }
    }
}

impl Rule {
    fn project(&self, site: Node<'_>, resource: Node<'_>, text: &str, out: &mut Evidence<'_>) {
        let effect = match self.kind {
            Effect::Sql => {
                let mut pos = resource.start_position();
                pos.column += 1; // opening quote
                sql::scan(text, pos, out);
                return;
            }
            Effect::Sends => EdgeKind::Sends,
            Effect::Receives => EdgeKind::Receives,
            Effect::ConfiguredBy => EdgeKind::ConfiguredBy,
        };
        out.push(self.r#match, text, effect, site.start_position());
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
