//! File-local Flask evidence. A decorator alone cannot distinguish a
//! blueprint from an application, or even from another framework's router.
//! Resolve direct imports and constructors, then actual mounts, in this
//! module only. Never join blueprint names across files by spelling.
//! The rule, Blueprint name/import name and registered blueprint must be
//! positional. Their keyword equivalents and application factories are
//! outside this subset. Aliases are evidence for writes only.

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
    // Python triple quotes are outside the shared single-quoted or
    // double-quoted literal contract.
    if raw.starts_with("'''") || raw.starts_with("\"\"\"") {
        return None;
    }
    super::literal(raw)
}

fn arguments(call: Node<'_>) -> Option<Node<'_>> {
    let args = call.child_by_field_name("arguments")?;
    (args.kind() == "argument_list").then_some(args)
}

// Splats could supply any option. Never confuse unknown with absent.
fn keywords<'t, 's>(
    args: Node<'t>,
    source: &'s [u8],
    positional: usize,
) -> Option<HashMap<&'s str, Node<'t>>> {
    let mut values = HashMap::new();
    let mut count = 0;
    for arg in args.named_children(&mut args.walk()) {
        match arg.kind() {
            "comment" => continue,
            "list_splat" | "dictionary_splat" => return None,
            "keyword_argument" => {
                let name = field(arg, "name", source)?;
                let value = arg.child_by_field_name("value")?;
                if values.insert(name, value).is_some() {
                    return None;
                }
            }
            _ => count += 1,
        }
    }
    (count == positional).then_some(values)
}

#[derive(Clone, Copy)]
enum Prefix<'s> {
    Unknown,
    Absent,
    Literal(&'s str),
}

impl<'s> Prefix<'s> {
    fn read(value: Option<Node<'_>>, source: &'s [u8], fallback: Self) -> Self {
        match value {
            Some(node) if node.kind() != "none" => {
                literal(node, source).map_or(Self::Unknown, Self::Literal)
            }
            _ => fallback,
        }
    }

    // Flask joins even an explicitly empty prefix to a nonempty rule.
    fn join(self, path: &str) -> Option<String> {
        let rule = match self {
            Self::Unknown => return None,
            Self::Absent => path.to_owned(),
            Self::Literal(prefix) if path.is_empty() => prefix.to_owned(),
            Self::Literal(prefix) => format!(
                "{}/{}",
                prefix.trim_end_matches('/'),
                path.trim_start_matches('/')
            ),
        };
        rule.starts_with('/').then_some(rule)
    }
}

struct Methods {
    verbs: BTreeSet<String>,
    reads_view_methods: bool,
    reads_view_options: bool,
}

fn methods(verb: &str, args: Node<'_>, source: &[u8]) -> Option<Methods> {
    let options = keywords(args, source, 1)?;
    // Keep direct HTTP registrations only. Redirects and build-only rules
    // cannot dispatch the handler.
    for key in ["build_only", "websocket", "alias"] {
        if options.get(key).is_some_and(|n| n.kind() != "false") {
            return None;
        }
    }
    if options
        .get("redirect_to")
        .is_some_and(|n| n.kind() != "none")
    {
        return None;
    }
    let Some(values) = options.get("methods") else {
        let method = if verb == "route" { "GET" } else { verb };
        return Some(Methods {
            verbs: BTreeSet::from([method.to_ascii_uppercase()]),
            reads_view_methods: verb == "route",
            reads_view_options: false,
        });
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
    // Flask handles automatic OPTIONS before invoking the view. When
    // explicitly listed, OPTIONS defaults to the view unless overridden.
    let automatic = options.get("provide_automatic_options").map(|n| n.kind());
    if !matches!(automatic, None | Some("false" | "none")) {
        result.remove("OPTIONS");
    }
    Some(Methods {
        verbs: result,
        reads_view_methods: false,
        reads_view_options: matches!(automatic, None | Some("none")),
    })
}

enum Binding<'s> {
    Module,
    Factory(&'s str),
    Alias(&'s str),
    View,
    App,
    Blueprint {
        prefix: Prefix<'s>,
        mounts: Vec<(usize, Prefix<'s>)>,
    },
    Other,
}

// Class suites execute immediately, but their bindings are local. A name
// here either aliases a known receiver or shadows a module name.
struct Class<'s> {
    depth: u32,
    locals: HashMap<&'s str, Option<&'s str>>,
}

#[derive(Default)]
struct Module<'s> {
    names: HashMap<&'s str, (usize, Binding<'s>)>,
    // A direct module del ends the binding, not the lifetime of already
    // registered rules. Retain the earlier interval for decorator lookup.
    deleted: HashMap<&'s str, (usize, usize, Binding<'s>)>,
    replaced: HashMap<(&'s str, &'s str), usize>,
    classes: Vec<Class<'s>>,
}

impl<'s> Module<'s> {
    fn bind(&mut self, name: &'s str, at: usize, value: Binding<'s>) {
        if let Some(class) = self.classes.last_mut() {
            let alias = match value {
                Binding::Alias(receiver) => Some(receiver),
                _ => None,
            };
            class.locals.insert(name, alias);
            return;
        }
        self.names
            .entry(name)
            .and_modify(|v| v.1 = Binding::Other)
            .or_insert((at, value));
    }

    // Flatten a direct alias as we encounter it. No recursive name lookup.
    fn receiver(&self, name: &'s str) -> Option<&'s str> {
        if let Some(local) = self.classes.last().and_then(|class| class.locals.get(name)) {
            return *local;
        }
        match &self.names.get(name)?.1 {
            Binding::Alias(receiver) => Some(*receiver),
            Binding::App | Binding::Blueprint { .. } | Binding::Module | Binding::View => {
                Some(name)
            }
            _ => None,
        }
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
                let options = keywords(args, source, 2)?;
                let prefix =
                    Prefix::read(options.get("url_prefix").copied(), source, Prefix::Absent);
                Some(Binding::Blueprint {
                    prefix,
                    mounts: Vec::new(),
                })
            }
            _ => None,
        }
    }

    fn intact(&self, receiver: &str, at: usize, delegates: &[&str]) -> bool {
        delegates.iter().all(|&key| {
            self.replaced
                .get(&(receiver, key))
                .is_none_or(|&write| write > at)
        })
    }

    fn register(&mut self, call: Node<'_>, source: &'s [u8]) -> Option<()> {
        let function = call.child_by_field_name("function")?;
        let object = field(function, "object", source)?;
        if field(function, "attribute", source)? != "register_blueprint"
            || !self.intact(
                object,
                call.start_byte(),
                &["register_blueprint", "add_url_rule"],
            )
            || !matches!(self.names.get(object), Some((_, Binding::App)))
        {
            return None;
        }
        let args = arguments(call)?;
        let first = args
            .named_children(&mut args.walk())
            .find(|n| n.kind() != "comment")?;
        let name = first.utf8_text(source).ok()?;
        if !self.intact(name, call.start_byte(), &["register", "make_setup_state"]) {
            return None;
        }
        let (_, Binding::Blueprint { prefix, mounts }) = self.names.get_mut(name)? else {
            return None;
        };
        let options = keywords(args, source, 1)?;
        let effective = Prefix::read(options.get("url_prefix").copied(), source, *prefix);
        mounts.push((call.start_byte(), effective));
        Some(())
    }

    fn delete(&mut self, name: &'s str, at: usize) {
        if let Some(class) = self.classes.last_mut() {
            // Unbound class names fall back to the module again.
            class.locals.remove(name);
        } else if let Some((start, binding @ (Binding::Blueprint { .. } | Binding::App))) =
            self.names.insert(name, (at, Binding::Other))
        {
            self.deleted.insert(name, (start, at, binding));
        }
    }

    fn invalidate(&mut self, target: Node<'_>, source: &'s [u8]) -> Option<()> {
        let mut targets = vec![target];
        while let Some(node) = targets.pop() {
            match node.kind() {
                "identifier" => {
                    let name = node.utf8_text(source).ok()?;
                    if target.kind() == "delete_statement" {
                        self.delete(name, node.start_byte());
                    } else {
                        self.bind(name, node.start_byte(), Binding::Other);
                    }
                }
                "attribute" => {
                    let Some(object) = self.receiver(field(node, "object", source)?) else {
                        continue;
                    };
                    let attr = field(node, "attribute", source)?;
                    if attr == "url_prefix"
                        && let Some((_, Binding::Blueprint { prefix, .. })) =
                            self.names.get_mut(object)
                    {
                        *prefix = Prefix::Unknown;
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

    fn assignment(&mut self, node: Node<'_>, source: &'s [u8], direct: bool) -> Option<()> {
        let left = node.child_by_field_name("left")?;
        if node.kind() != "assignment" {
            return self.invalidate(left, source);
        }
        let Some(right) = node.child_by_field_name("right") else {
            // A bare annotation neither binds a name nor changes an attribute.
            return Some(());
        };
        match (left.kind(), right.kind()) {
            ("identifier", "identifier")
                if let Some(receiver) = self.receiver(right.utf8_text(source).ok()?) =>
            {
                let name = left.utf8_text(source).ok()?;
                let alias = Binding::Alias(receiver);
                if direct && name != receiver {
                    // A new unconditional assignment replaces any prior alias.
                    self.names.insert(name, (node.start_byte(), alias));
                } else {
                    self.bind(name, node.start_byte(), alias);
                }
            }
            ("attribute", _)
                if direct
                    && field(left, "attribute", source)? == "url_prefix"
                    && let Some((_, Binding::Blueprint { prefix, .. })) =
                        self.names.get_mut(field(left, "object", source)?) =>
            {
                *prefix = Prefix::read(Some(right), source, Prefix::Absent);
            }
            ("identifier", "call")
                if direct && let Some(value) = self.constructor(right, source) =>
            {
                self.bind(left.utf8_text(source).ok()?, node.start_byte(), value);
            }
            _ => self.invalidate(left, source)?,
        }
        Some(())
    }

    fn read(root: Node<'_>, source: &'s [u8], module: &str) -> Option<Self> {
        let mut scope = Self::default();
        // Only unconditional module statements establish receivers. A write
        // in a conditional block or class can invalidate one. Skip function bodies.
        let mut cursor = root.walk();
        loop {
            let node = cursor.node();
            while scope
                .classes
                .last()
                .is_some_and(|c| cursor.depth() <= c.depth)
            {
                scope.classes.pop();
            }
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
                    scope.assignment(node, source, direct)?;
                }
                "function_definition" => {
                    scope.bind(
                        field(node, "name", source)?,
                        node.start_byte(),
                        Binding::View,
                    );
                    descend = false;
                }
                "class_definition" => {
                    scope.invalidate(node.child_by_field_name("name")?, source)?;
                    scope.classes.push(Class {
                        depth: cursor.depth(),
                        locals: HashMap::new(),
                    });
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

    fn paths(&self, receiver: &str, at: usize, path: &str) -> Vec<(usize, String)> {
        let binding = match self.deleted.get(receiver) {
            Some((start, end, binding)) if *start < at && at < *end => binding,
            _ => match self.names.get(receiver) {
                Some((start, binding)) if *start < at => binding,
                _ => return Vec::new(),
            },
        };
        if !self.intact(receiver, at, &["route", "add_url_rule"]) {
            return Vec::new();
        }
        match binding {
            Binding::App if path.starts_with('/') => vec![(at, path.to_owned())],
            Binding::Blueprint { mounts, .. } if self.intact(receiver, at, &["record"]) => mounts
                .iter()
                .filter(|(registration, _)| *registration > at)
                .filter_map(|&(registration, prefix)| Some((registration, prefix.join(path)?)))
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
                && (verb == "route"
                    || scope.intact(receiver, decorator.start_byte(), &[verb, "_method_route"]))
                && let Some(methods) = methods(verb, args, source)
            {
                for (at, path) in scope.paths(receiver, decorator.start_byte(), path) {
                    // Blueprint view attributes are read at mount time. A
                    // direct write weakens only the affected inference.
                    let changed = |key| {
                        scope
                            .replaced
                            .get(&(handler, key))
                            .is_some_and(|&pos| pos < at)
                    };
                    if methods.reads_view_methods && changed("methods") {
                        continue;
                    }
                    for method in &methods.verbs {
                        if method == "OPTIONS"
                            && methods.reads_view_options
                            && changed("provide_automatic_options")
                        {
                            continue;
                        }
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
