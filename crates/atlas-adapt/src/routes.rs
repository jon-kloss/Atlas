//! Built-in HTTP registrations. A pack supplies the declaration pattern,
//! method allow-list and receiver equality. The shared binder checks the
//! captured factory against a value import and the handler against a
//! module-level definition. Unproven bindings do not create entries.

mod fastify;

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use atlas_core::{Import, Lang};
use atlas_parse::lang::language;
use tree_sitter::{Node, Parser, QueryCursor, StreamingIterator};

use crate::{Catalogue, Declaration, Origin, manifest};

/// Embedded so installed binaries do not depend on a source checkout.
/// Add one invocation per pack and list its query files by manifest path.
pub fn builtins() -> &'static Catalogue {
    macro_rules! pack {
        ($file:literal, $($query:literal),+) => {
            manifest::parse(
                Origin::BuiltIn,
                $file,
                include_str!(concat!("../builtins/", $file)),
                |path| match path {
                    $($query => Ok(include_str!(concat!("../builtins/", $query)).to_owned()),)+
                    _ => Err(format!("missing embedded query {path}")),
                },
            ).expect(concat!("invalid built-in adapter ", $file))
        };
    }
    static PACKS: LazyLock<Catalogue> = LazyLock::new(|| Catalogue {
        adapters: vec![
            pack!("express.toml", "express.scm"),
            pack!(
                "fastify.toml",
                "fastify.scm",
                "fastify-plugin.scm",
                "fastify-route.scm"
            ),
            pack!(
                "fastify-js.toml",
                "fastify.scm",
                "fastify-plugin.scm",
                "fastify-route.scm"
            ),
        ],
        diagnostics: Vec::new(),
    });
    &PACKS
}

/// Evidence from the same walk and parse. Paths use slash-separated bytes.
/// The manifest kind identifies the unit, not a framework dependency.
pub struct RouteSource<'a> {
    pub lang: Lang,
    pub bytes: &'a [u8],
    /// File path including basename, relative to the innermost unit
    /// (repository-relative outside a unit).
    pub unit_path: &'a [u8],
    pub unit_name: Option<&'a str>,
    pub manifest_kind: Option<&'a str>,
    /// Empty when reference extraction is disabled.
    pub imports: &'a [Import],
}

impl RouteSource<'_> {
    pub fn unit_directory(&self) -> &[u8] {
        self.unit_path
            .iter()
            .rposition(|&b| b == b'/')
            .map_or(&[], |i| &self.unit_path[..i])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub method: String,
    pub path: String,
    pub handler: String,
    pub handler_line: u32,
    pub start_line: u32,
    pub end_line: u32,
}

fn literal(s: &str) -> Option<&str> {
    let quote = s.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let text = s.strip_prefix(quote)?.strip_suffix(quote)?;
    (!text.contains('\\') && !text.chars().any(char::is_control)).then_some(text)
}

#[derive(Default)]
struct Bindings<'a> {
    factories: HashSet<&'a str>,
    handlers: HashMap<&'a str, u32>,
    assigned: HashSet<&'a str>,
    replaced: HashSet<(&'a str, &'a str)>,
}

impl<'a> Bindings<'a> {
    fn assignment(&mut self, left: Node<'_>, source: &'a [u8]) {
        let Some(object) = left.child_by_field_name("object") else {
            if let Ok(name) = left.utf8_text(source) {
                self.assigned.insert(name);
            }
            return;
        };
        let Ok(receiver) = object.utf8_text(source) else {
            return;
        };
        let property = left
            .child_by_field_name("property")
            .and_then(|n| n.utf8_text(source).ok())
            .or_else(|| {
                left.child_by_field_name("index")?
                    .utf8_text(source)
                    .ok()
                    .and_then(literal)
            });
        if let Some(property) = property {
            self.replaced.insert((receiver, property));
        } else {
            // A computed write could have replaced any verb.
            self.assigned.insert(receiver);
        }
    }

    fn read(root: Node<'_>, source: &'a [u8], module: &str) -> Self {
        let mut bindings = Self::default();
        for statement in root.named_children(&mut root.walk()) {
            if statement.has_error() {
                continue;
            }
            if statement.kind() == "import_statement"
                && statement
                    .child_by_field_name("source")
                    .and_then(|n| n.utf8_text(source).ok())
                    .and_then(literal)
                    == Some(module)
                && !statement
                    .children(&mut statement.walk())
                    .any(|n| n.kind() == "type")
                && let Some(clause) = statement.named_child(0)
                && clause.kind() == "import_clause"
                && let Some(name) = clause.named_child(0)
                && name.kind() == "identifier"
                && let Ok(name) = name.utf8_text(source)
            {
                bindings.factories.insert(name);
            }
            let decl = statement
                .child_by_field_name("declaration")
                .unwrap_or(statement);
            if decl.kind() == "function_declaration"
                && let Some(name) = decl.child_by_field_name("name")
                && let Ok(name) = name.utf8_text(source)
            {
                bindings
                    .handlers
                    .insert(name, decl.start_position().row as u32 + 1);
            }
        }
        // A later assignment can replace a function binding. Conservatively
        // reject even assignments in a nested scope with the same spelling.
        let mut cursor = root.walk();
        loop {
            let n = cursor.node();
            if matches!(
                n.kind(),
                "assignment_expression" | "augmented_assignment_expression"
            ) && let Some(left) = n.child_by_field_name("left")
            {
                bindings.assignment(left, source);
            }
            if !cursor.goto_first_child() {
                while !cursor.goto_next_sibling() {
                    if !cursor.goto_parent() {
                        return bindings;
                    }
                }
            }
        }
    }
}

// Only the statements supplying evidence must be intact. A syntax error
// in a sibling must not hide the rest of the file (SDD 21).
fn intact(mut n: Node<'_>) -> bool {
    while let Some(parent) = n.parent() {
        if parent.kind() == "program" {
            return !n.has_error();
        }
        n = parent;
    }
    false
}

/// Run the embedded rules on the exact bytes being indexed (also on a
/// parse-cache hit). The standard binder expects @target to name the
/// imported factory, @handler a local function, @method a verb and @path
/// a quoted literal. Fastify binds @target on the route options call.
/// No project file reads.
pub fn routes(catalogue: &Catalogue, input: RouteSource<'_>) -> Vec<Route> {
    let lang = input.lang;
    let source = input.bytes;
    let mut out = Vec::new();
    for adapter in catalogue.adapters.iter().filter(|a| a.language == lang) {
        if adapter.import.is_empty()
            || !source
                .windows(adapter.import.len())
                .any(|s| s == adapter.import.as_bytes())
        {
            continue;
        }
        let mut parser = Parser::new();
        let Some(grammar) = language(lang) else {
            continue;
        };
        if parser.set_language(&grammar).is_err() {
            continue;
        }
        let Some(tree) = parser.parse(source, None) else {
            continue;
        };
        let root = tree.root_node();
        let bindings = Bindings::read(root, source, &adapter.import);
        if bindings.factories.is_empty() {
            continue;
        }
        // Fastify's built-in rules bind the instance through nested plugin
        // scopes. A project rule with the same name keeps the standard binder.
        let fastify = (adapter.origin == Origin::BuiltIn
            && adapter.name == "fastify"
            && matches!(lang, Lang::TypeScript | Lang::JavaScript))
        .then(|| fastify::Context::new(root, source, &bindings));
        for rule in &adapter.rules {
            if rule.declaration != Declaration::HttpRoute {
                continue;
            }
            let mut cursor = QueryCursor::new();
            let mut matches = cursor.matches(&rule.query, root, source);
            while let Some(m) = matches.next() {
                if root.has_error() && !m.captures().iter().all(|c| intact(c.node)) {
                    continue;
                }
                let capture = |key: &str| {
                    let id = rule.query.capture_index_for_name(key)?;
                    let mut nodes = m.nodes_for_capture_index(id);
                    let first = nodes.next()?;
                    nodes.next().is_none().then_some(first)
                };
                if let Some(context) = &fastify {
                    out.extend(context.bind(capture));
                    continue;
                }
                let text = |key| capture(key)?.utf8_text(source).ok();
                if let Some(factory) = text("target")
                    && bindings.factories.contains(factory)
                    && !bindings.assigned.contains(factory)
                    && let Some(handler) = text("handler")
                    && !bindings.assigned.contains(handler)
                    && let Some(&handler_line) = bindings.handlers.get(handler)
                    && let Some(path) = text("path").and_then(literal)
                    && path.starts_with('/')
                    && let Some(method) = text("method")
                    && let Some(receiver) = text("name")
                    && !bindings.assigned.contains(receiver)
                    && !bindings.replaced.contains(&(receiver, method))
                    && let Some(call) = capture("method").and_then(|n| n.parent()?.parent())
                {
                    out.push(Route {
                        method: method.to_ascii_uppercase(),
                        path: path.to_owned(),
                        handler: handler.to_owned(),
                        handler_line,
                        start_line: call.start_position().row as u32 + 1,
                        end_line: call.end_position().row as u32 + 1,
                    });
                }
            }
        }
    }
    out
}
