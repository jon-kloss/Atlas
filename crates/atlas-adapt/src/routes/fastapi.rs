//! Module-local FastAPI registrations. An include copies the routes already
//! declared on that router. Never emit an unmounted suffix as an app route.

use std::collections::HashMap;
use std::ops::Range;

use atlas_core::{ImportForm, Lang};
use tree_sitter::{Node, QueryCursor, StreamingIterator};

use super::{Route, literal};
use crate::{Adapter, Declaration};

// Byte spans in the declaring file, from the decorator out to the app.
// Preserve separate calls even if their literal prefixes happen to match.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Site {
    Prefix(Range<usize>),
    Include(Range<usize>),
}

#[derive(Clone)]
pub(super) struct Registration {
    pub(super) route: Route,
    sites: Vec<Site>,
}

#[derive(Default)]
struct Prefix {
    text: String,
    site: Option<Range<usize>>,
}

enum Binding {
    Module,
    Factory(&'static str),
    App,
    Router {
        prefix: Prefix,
        registered: Vec<Registration>,
    },
}

type Names = HashMap<String, Binding>;

fn field<'a>(node: Node<'_>, key: &str, src: &'a [u8]) -> Option<&'a str> {
    node.child_by_field_name(key)?.utf8_text(src).ok()
}

fn factory(name: &str) -> Option<Binding> {
    match name {
        "FastAPI" => Some(Binding::Factory("FastAPI")),
        "APIRouter" => Some(Binding::Factory("APIRouter")),
        _ => None,
    }
}

fn imports(node: Node<'_>, src: &[u8], adapter: &Adapter, names: &mut Names) {
    let mut records = Vec::new();
    (atlas_parse::lang::spec(Lang::Python).unwrap().imports)(node, src, &mut records);
    for record in records {
        let import = record.import;
        let matched = import.level == 0 && adapter.detects(Lang::Python, &import.module);
        match import.form {
            ImportForm::Glob => names.clear(),
            ImportForm::Namespace => {
                let local = import.names.first().and_then(|n| n.alias.as_deref());
                let name = local.unwrap_or_else(|| import.module.split('.').next().unwrap());
                names.remove(name);
                if matched {
                    names.insert(name.to_owned(), Binding::Module);
                }
            }
            ImportForm::Named => {
                for item in import.names {
                    let name = item.alias.as_ref().unwrap_or(&item.name);
                    names.remove(name);
                    if matched && let Some(binding) = factory(&item.name) {
                        names.insert(name.clone(), binding);
                    }
                }
            }
            _ => {}
        }
    }
}

enum Operation {
    Constructor,
    Include,
    Decorator,
}

// FastAPI's path and router arguments can be positional or named. Prefix
// is keyword-only. An unpacked argument could supply either dynamically.
fn arguments<'t>(
    call: Node<'t>,
    src: &[u8],
    operation: Operation,
) -> Option<(Option<Node<'t>>, Prefix)> {
    let first = match operation {
        Operation::Constructor => None,
        Operation::Include => Some("router"),
        Operation::Decorator => Some("path"),
    };
    let args = call.child_by_field_name("arguments")?;
    if args.kind() != "argument_list" {
        return None;
    }
    let mut value = None;
    let mut prefix = None;
    for arg in args.named_children(&mut args.walk()) {
        match arg.kind() {
            "comment" => continue,
            "list_splat" | "dictionary_splat" => return None,
            "keyword_argument" => {
                let key = field(arg, "name", src)?;
                let node = arg.child_by_field_name("value")?;
                if Some(key) == first {
                    if value.replace(node).is_some() {
                        return None;
                    }
                } else if key == "prefix" {
                    if matches!(operation, Operation::Decorator)
                        || prefix.is_some()
                        || node.kind() != "string"
                    {
                        return None;
                    }
                    let text = literal(node.utf8_text(src).ok()?)?;
                    if !text.is_empty() && (!text.starts_with('/') || text.ends_with('/')) {
                        return None;
                    }
                    prefix = Some(Prefix {
                        text: text.to_owned(),
                        site: Some(node.byte_range()),
                    });
                }
            }
            _ if first.is_none() || value.is_some() => return None,
            _ => value = Some(arg),
        }
    }
    Some((value, prefix.unwrap_or_default()))
}

fn constructor(call: Node<'_>, src: &[u8], names: &Names) -> Option<Binding> {
    let function = call.child_by_field_name("function")?;
    let kind = match function.kind() {
        "identifier" => match names.get(function.utf8_text(src).ok()?)? {
            Binding::Factory(kind) => *kind,
            _ => return None,
        },
        "attribute" => {
            let module = field(function, "object", src)?;
            if !matches!(names.get(module), Some(Binding::Module)) {
                return None;
            }
            field(function, "attribute", src)?
        }
        _ => return None,
    };
    let (_, prefix) = arguments(call, src, Operation::Constructor)?;
    match kind {
        "FastAPI" if prefix.text.is_empty() => Some(Binding::App),
        "APIRouter" => Some(Binding::Router {
            prefix,
            registered: Vec::new(),
        }),
        _ => None,
    }
}

#[derive(Default)]
struct Module {
    names: Names,
    entries: Vec<Registration>,
    expanded_bytes: usize,
}

impl Module {
    // A pair of includes at every level can double the output repeatedly.
    // Bound the cumulative allocation, including paths amplified by prefixes.
    const MAX_EXPANSION: usize = 8 * 1024 * 1024;
    // Fixed overhead keeps the admission decision identical on all targets.
    const ROUTE_OVERHEAD: usize = 96;

    fn register(&mut self, receiver: &str, mount: &str, mut entry: Registration) {
        let route = &mut entry.route;
        let (prefix, destination) = match self.names.get_mut(receiver) {
            Some(Binding::App) if !mount.is_empty() || !route.path.is_empty() => {
                ("", &mut self.entries)
            }
            Some(Binding::Router { prefix, registered }) => {
                if let Some(site) = &prefix.site {
                    entry.sites.push(Site::Prefix(site.clone()));
                }
                (prefix.text.as_str(), registered)
            }
            _ => return,
        };
        let size = Self::ROUTE_OVERHEAD
            + 24 * entry.sites.len()
            + route.method.len()
            + route.handler.len()
            + route.path.len()
            + prefix.len()
            + mount.len();
        self.expanded_bytes = self.expanded_bytes.saturating_add(size);
        if self.expanded_bytes <= Self::MAX_EXPANSION {
            route.path = format!("{prefix}{mount}{}", route.path);
            destination.push(entry);
        }
    }

    fn include(&mut self, call: Node<'_>, src: &[u8]) -> Option<()> {
        let function = call.child_by_field_name("function")?;
        if field(function, "attribute", src)? != "include_router" {
            return None;
        }
        let owner = field(function, "object", src)?;
        let (child, prefix) = arguments(call, src, Operation::Include)?;
        let name = child?.utf8_text(src).ok()?;
        if owner == name
            || self.expanded_bytes > Self::MAX_EXPANSION
            || !matches!(
                self.names.get(owner)?,
                Binding::App | Binding::Router { .. }
            )
        {
            return None;
        }
        let Binding::Router { registered, .. } = self.names.get(name)? else {
            return None;
        };
        for mut entry in registered.clone() {
            if let Some(site) = &prefix.site {
                entry.sites.push(Site::Prefix(site.clone()));
            }
            entry.sites.push(Site::Include(call.byte_range()));
            self.register(owner, &prefix.text, entry);
        }
        Some(())
    }

    // Assignment targets can be nested patterns. A write to app.get
    // invalidates the receiver, but app.state.db does not replace app.
    // For damaged syntax, discard names mentioned by the uncertain subtree
    // without treating a function's local statements as module assignments.
    fn invalidate(&mut self, target: Node<'_>, src: &[u8]) {
        let mut pending = vec![target];
        while let Some(node) = pending.pop() {
            match node.kind() {
                "function_definition" | "class_definition" => {
                    if let Some(name) = field(node, "name", src) {
                        self.names.remove(name);
                    }
                }
                "identifier" => {
                    if let Ok(name) = node.utf8_text(src) {
                        self.names.remove(name);
                    }
                }
                "attribute" => {
                    if let Some(owner) = field(node, "object", src) {
                        self.names.remove(owner);
                    }
                }
                "subscript" => {}
                _ => pending.extend(node.named_children(&mut node.walk())),
            }
        }
    }

    fn invalidate_named_expressions(&mut self, stmt: Node<'_>, src: &[u8]) {
        if !src[stmt.byte_range()].windows(2).any(|s| s == b":=") {
            return;
        }
        let mut pending = vec![stmt];
        while let Some(node) = pending.pop() {
            if node.kind() == "named_expression"
                && let Some(name) = field(node, "name", src)
            {
                self.names.remove(name);
            }
            if !matches!(node.kind(), "block" | "lambda") {
                pending.extend(node.named_children(&mut node.walk()));
            }
        }
    }

    fn expression(&mut self, expr: Node<'_>, src: &[u8]) {
        if expr.kind() == "call" {
            self.include(expr, src);
            return;
        }
        let mut assignment = expr;
        while matches!(assignment.kind(), "assignment" | "augmented_assignment") {
            let Some(left) = assignment.child_by_field_name("left") else {
                break;
            };
            self.invalidate(left, src);
            let Some(right) = assignment.child_by_field_name("right") else {
                break;
            };
            if assignment == expr
                && expr.kind() == "assignment"
                && left.kind() == "identifier"
                && let Ok(name) = left.utf8_text(src)
                && let Some(binding) = constructor(right, src, &self.names)
            {
                self.names.insert(name.to_owned(), binding);
            }
            assignment = right;
        }
    }

    fn decorators(&mut self, def: Node<'_>, src: &[u8], adapter: &Adapter) {
        let mut cursor = QueryCursor::new();
        cursor.set_max_start_depth(Some(0));
        for rule in &adapter.rules {
            if rule.declaration != Declaration::HttpRoute {
                continue;
            }
            let mut matches = cursor.matches(&rule.query, def, src);
            while let Some(m) = matches.next() {
                let capture = |key: &str| {
                    let id = rule.query.capture_index_for_name(key)?;
                    m.nodes_for_capture_index(id).next()
                };
                let text = |key| capture(key)?.utf8_text(src).ok();
                if let Some(target) = capture("target")
                    && target.parent() == Some(def)
                    && let Some(call) = target.named_child(0)
                    && let Some((Some(path), _)) = arguments(call, src, Operation::Decorator)
                    && Some(path) == capture("path")
                    && let Some(path) = text("path").and_then(literal)
                    && (path.is_empty() || path.starts_with('/'))
                    && let Some(receiver) = text("name")
                    && let Some(method) = text("method")
                    && let Some(handler) = text("handler")
                {
                    let route = Route {
                        method: method.to_ascii_uppercase(),
                        path: path.to_owned(),
                        handler: handler.to_owned(),
                        handler_line: def.start_position().row as u32 + 1,
                        start_line: target.start_position().row as u32 + 1,
                        end_line: call.end_position().row as u32 + 1,
                    };
                    let sites = Vec::new();
                    self.register(receiver, "", Registration { route, sites });
                }
            }
        }
    }
}

pub(super) fn bind(adapter: &Adapter, root: Node<'_>, src: &[u8]) -> Vec<Registration> {
    let mut module = Module::default();
    for stmt in root.named_children(&mut root.walk()) {
        if stmt.has_error() {
            module.invalidate(stmt, src);
            continue;
        }
        module.invalidate_named_expressions(stmt, src);
        match stmt.kind() {
            "import_statement" | "import_from_statement" => {
                imports(stmt, src, adapter, &mut module.names);
            }
            "expression_statement" => {
                if let Some(expr) = stmt.named_child(0) {
                    module.expression(expr, src);
                }
            }
            "decorated_definition" | "function_definition" | "class_definition" => {
                if stmt.kind() == "decorated_definition" {
                    module.decorators(stmt, src, adapter);
                }
                let def = stmt.child_by_field_name("definition").unwrap_or(stmt);
                if let Some(name) = field(def, "name", src) {
                    module.names.remove(name);
                }
            }
            "comment" => {}
            // An unsupported control-flow statement may rebind a known name.
            _ => module.names.clear(),
        }
    }
    module.entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounted_routes_retain_their_own_include_chain() {
        let src = r#"from fastapi import FastAPI, APIRouter
app = FastAPI()
root = APIRouter(prefix="/v1")
child = APIRouter(prefix="/teams")
@child.get("/all")
def list_teams(): pass
root.include_router(child, prefix="/staff")
app.include_router(root)
app.include_router(child, prefix="/public")
"#;
        let adapter = crate::builtins()
            .adapters
            .iter()
            .find(|a| a.name == "fastapi")
            .unwrap();
        let mut parser = tree_sitter::Parser::new();
        let grammar = atlas_parse::language(Lang::Python).unwrap();
        parser.set_language(&grammar).unwrap();
        let tree = parser.parse(src, None).unwrap();
        let entries = bind(adapter, tree.root_node(), src.as_bytes());
        let [nested, public] = entries.as_slice() else {
            panic!("expected both mounts");
        };
        let span = |text: &str| {
            let start = src.find(text).unwrap();
            start..start + text.len()
        };
        assert_eq!(nested.route.path, "/v1/staff/teams/all");
        assert_eq!(public.route.path, "/public/teams/all");
        assert_eq!(nested.route.start_line, 5);
        assert_eq!(public.route.start_line, 5);
        assert_eq!(
            nested.sites,
            [
                Site::Prefix(span("\"/teams\"")),
                Site::Prefix(span("\"/staff\"")),
                Site::Include(span("root.include_router(child, prefix=\"/staff\")")),
                Site::Prefix(span("\"/v1\"")),
                Site::Include(span("app.include_router(root)")),
            ]
        );
        assert_eq!(
            public.sites,
            [
                Site::Prefix(span("\"/teams\"")),
                Site::Prefix(span("\"/public\"")),
                Site::Include(span("app.include_router(child, prefix=\"/public\")")),
            ]
        );
    }

    #[test]
    fn expansion_budget_counts_the_mounted_path_at_the_boundary() {
        let route = Route {
            method: "GET".into(),
            path: "/x".into(),
            handler: "read".into(),
            handler_line: 1,
            start_line: 1,
            end_line: 1,
        };
        let size = Module::ROUTE_OVERHEAD + "GET/v1/xread".len();
        let mut module = Module {
            expanded_bytes: Module::MAX_EXPANSION - size,
            ..Module::default()
        };
        module.names.insert("app".into(), Binding::App);
        let entry = Registration {
            route,
            sites: Vec::new(),
        };
        module.register("app", "/v1", entry.clone());
        assert_eq!(module.expanded_bytes, Module::MAX_EXPANSION);
        module.register("app", "/v1", entry);
        assert_eq!(module.entries.len(), 1);
    }
}
