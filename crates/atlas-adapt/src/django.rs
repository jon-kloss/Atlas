//! Static Django URL configurations. Collect one Module per Python file
//! from the indexed bytes and parse (references enabled). Recompute mounts
//! from the current unit's facts, including when only a prefix changed.
//! No filesystem search, imports, settings evaluation or regex execution.

use std::collections::{BTreeMap, BTreeSet};

use atlas_core::{BindingKind, Confidence, EdgeKind, ImportForm, Lang, SymbolKind};
use atlas_parse::lang::language;
use atlas_parse::{FileParse, ParseProblem};
use tree_sitter::{Node, Parser, Query, QueryCursor, QueryMatch, StreamingIterator};

use crate::{Adapter, Declaration, Origin};

// Bound amplification of repeated aliases in a file and repeated path
// prefixes across a unit independently, before materializing each string.
const EXPANSION_BYTES: usize = 8 << 20;

struct Expansion(usize);

impl Expansion {
    fn join(&mut self, parts: &[&str]) -> Option<String> {
        self.0 = parts
            .iter()
            .try_fold(self.0, |left, p| left.checked_sub(p.len()))?;
        Some(parts.concat())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Site<'a> {
    pub file: &'a str,
    pub start_line: u32,
    pub end_line: u32,
}

/// Pack evidence for the handler → Entry relationship. A path() capture
/// alone never supplies a verb for HTTP request matching.
#[derive(Debug, PartialEq, Eq)]
pub struct MountedView<'a> {
    pub method: Option<&'a str>,
    pub path: String,
    pub declaration: Site<'a>,
    pub via: Vec<Site<'a>>,
    pub handler: &'a str,
    pub kind: SymbolKind,
    pub definition: Site<'a>,
    pub edge: EdgeKind,
    pub confidence: Confidence,
}

#[derive(Default)]
pub struct Module {
    root: Option<(String, Lines)>,
    patterns: Vec<Pattern>,
    definitions: BTreeMap<String, (SymbolKind, Lines)>,
}

type Lines = (u32, u32);

struct Pattern {
    fragment: String,
    lines: Lines,
    target: Target,
}

enum Target {
    Include(String),
    View(String, SymbolKind),
}

fn lines(node: Node<'_>) -> Lines {
    let start = node.start_position().row as u32 + 1;
    let end = node.end_position().row as u32 + 1;
    (start, end)
}

fn literal(s: &str) -> Option<&str> {
    let quote = s.chars().next()?;
    let text = s.strip_prefix(quote)?.strip_suffix(quote)?;
    (matches!(quote, '\'' | '"')
        && !text.contains([quote, '\\'])
        && !text.chars().any(char::is_control))
    .then_some(text)
}

fn identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
        && chars.all(|c| c == '_' || c.is_alphanumeric())
}

fn dotted(name: &str) -> bool {
    name.split('.').all(identifier)
}

/// Keep the template as written, including converter names. Do not
/// interpret custom converter code, malformed parameters or regex syntax.
fn fragment(text: &str) -> Option<String> {
    let raw = literal(text)?;
    let mut rest = raw;
    while let Some((prefix, tail)) = rest.split_once('<') {
        let (param, suffix) = tail.split_once('>')?;
        let (converter, name) = param.split_once(':').unwrap_or(("str", param));
        if prefix.contains('>') || !identifier(converter) || !identifier(name) {
            return None;
        }
        rest = suffix;
    }
    (!rest.contains('>') && !raw.starts_with('/')).then(|| raw.to_owned())
}

fn import_base(file: &str, module: &str, level: u8) -> Option<String> {
    if level == 0 {
        return Some(module.to_owned());
    }
    let mut package = file;
    for _ in 0..level {
        package = package.rsplit_once('/')?.0;
    }
    let mut base = package.replace('/', ".");
    if !module.is_empty() {
        base.push('.');
        base.push_str(module);
    }
    Some(base)
}

// Missing or multiply bound names cannot identify a view or a factory.
struct Names {
    bindings: BTreeMap<String, Option<Binding>>,
    changed: BTreeSet<String>,
    expansion: Expansion,
}

struct Binding {
    spelling: String,
    qualified: String,
    line: u32,
    namespace: bool,
}

impl Names {
    fn add(&mut self, local: &str, target: Option<String>, line: u32, namespace: bool) {
        let first = local.split('.').next().unwrap_or(local);
        self.bindings
            .entry(first.to_owned())
            .and_modify(|v| *v = None)
            .or_insert_with(|| {
                target.map(|qualified| Binding {
                    spelling: local.to_owned(),
                    qualified,
                    line,
                    namespace,
                })
            });
    }

    fn unique_definition(&self, local: &str) -> bool {
        matches!(self.bindings.get(local), Some(Some(_))) && !self.changed.contains(local)
    }

    fn resolve(&mut self, expr: &str, at: u32) -> Option<String> {
        let base = expr.split('.').next()?;
        let binding = self.bindings.get(base)?.as_ref()?;
        if binding.line >= at
            || self.changed.contains(base)
            || self.changed.contains(&binding.spelling)
            || self.changed.contains(expr)
        {
            return None;
        }
        // An import of audit.other is not evidence for audit.views.
        let suffix = expr.strip_prefix(&binding.spelling)?;
        if (suffix.is_empty() && binding.namespace)
            || (!suffix.is_empty() && !identifier(suffix.strip_prefix('.')?))
        {
            return None;
        }
        self.expansion.join(&[&binding.qualified, suffix])
    }

    fn read(
        file: &str,
        parsed: &FileParse,
        top: &BTreeSet<u32>,
        expansion: Expansion,
    ) -> Option<Self> {
        let mut names = Self {
            bindings: BTreeMap::new(),
            changed: BTreeSet::new(),
            expansion,
        };
        for i in parsed.refs.imports.iter().filter(|i| i.scope.is_none()) {
            if i.form == ImportForm::Glob {
                return None;
            }
            let base = import_base(file, &i.module, i.level).filter(|_| top.contains(&i.line));
            if i.form == ImportForm::Namespace && i.names.is_empty() {
                names.add(&i.module, base, i.line, true);
                continue;
            }
            for item in &i.names {
                let local = item.alias.as_deref().unwrap_or(&item.name);
                let target = base.as_ref().and_then(|base| {
                    if i.form == ImportForm::Namespace {
                        names.expansion.join(&[base])
                    } else {
                        names.expansion.join(&[base, ".", &item.name])
                    }
                });
                names.add(local, target, i.line, i.form == ImportForm::Namespace);
            }
        }
        for b in &parsed.refs.bindings {
            if b.scope.is_none() && matches!(b.kind, BindingKind::Local | BindingKind::Constructed)
            {
                names.add(&b.name, None, b.line, false);
            }
        }
        let module = file.strip_suffix(".py")?;
        let module = module
            .strip_suffix("/__init__")
            .unwrap_or(module)
            .replace('/', ".");
        for s in parsed.symbols.iter().filter(|s| s.parent.is_none()) {
            let target = top
                .get(&s.start_line)
                .and_then(|_| names.expansion.join(&[&module, ".", &s.name]));
            names.add(&s.name, target, s.start_line, false);
        }
        Some(names)
    }
}

/// Keep a single unconditional assignment. Any additional use (including
/// append, += or a conditional override) invalidates this evidence.
#[derive(Default)]
struct Assignments<'t> {
    root: Option<Node<'t>>,
    patterns: Option<Node<'t>>,
}

fn assignments<'t>(root: Node<'t>, src: &[u8], names: &mut Names) -> Assignments<'t> {
    let mut cursor = root.walk();
    let mut found = Assignments::default();
    let mut seen = BTreeSet::new();
    loop {
        let node = cursor.node();
        if node.kind() == "identifier" {
            let key = &src[node.byte_range()];
            let slot = match key {
                b"ROOT_URLCONF" => Some(&mut found.root),
                b"urlpatterns" => Some(&mut found.patterns),
                _ => None,
            };
            if let Some(slot) = slot {
                *slot = node
                    .parent()
                    .filter(|parent| {
                        seen.insert(key)
                            && parent.kind() == "assignment"
                            && !parent.has_error()
                            && parent.child_by_field_name("left") == Some(node)
                            && parent.parent().and_then(|p| p.parent()) == Some(root)
                    })
                    .and_then(|p| p.child_by_field_name("right"));
            }
        }
        // The Python binding table deliberately skips attribute writes
        // and del. Reject affected references, including qualified ones.
        if matches!(node.kind(), "identifier" | "attribute")
            && written(node)
            && let Ok(text) = node.utf8_text(src)
        {
            names.changed.insert(text.split_whitespace().collect());
        }
        // Local variables in a view are not module bindings.
        if matches!(
            node.kind(),
            "function_definition" | "class_definition" | "lambda"
        ) || !cursor.goto_first_child()
        {
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return found;
                }
            }
        }
    }
}

fn written(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "assignment" | "augmented_assignment" => {
                return parent.child_by_field_name("left") == Some(node);
            }
            "delete_statement" => return true,
            "expression_list"
            | "pattern_list"
            | "tuple_pattern"
            | "list_pattern"
            | "parenthesized_expression" => node = parent,
            _ => break,
        }
    }
    false
}

impl Module {
    pub fn read(adapter: &Adapter, file: &str, src: &[u8], parsed: &FileParse) -> Option<Self> {
        Self::read_with_budget(adapter, file, src, parsed, EXPANSION_BYTES)
    }

    pub(crate) fn read_with_budget(
        adapter: &Adapter,
        file: &str,
        src: &[u8],
        parsed: &FileParse,
        bytes: usize,
    ) -> Option<Self> {
        if adapter.origin != Origin::BuiltIn
            || adapter.name != "django"
            || !adapter.detects(Lang::Python, "django.urls")
            || !file.ends_with(".py")
            || !matches!(
                parsed.problem,
                None | Some(ParseProblem::SyntaxErrors { .. })
            )
        {
            return None;
        }
        let mut parser = Parser::new();
        parser.set_language(&language(Lang::Python)?).ok()?;
        let tree = parser.parse(src, None)?;
        let root = tree.root_node();
        let top = root
            .named_children(&mut root.walk())
            .filter(|n| !n.has_error())
            .filter(|n| {
                matches!(
                    n.kind(),
                    "import_statement"
                        | "import_from_statement"
                        | "function_definition"
                        | "class_definition"
                        | "decorated_definition"
                )
            })
            .map(|n| lines(n).0)
            .collect();
        let mut names = Names::read(file, parsed, &top, Expansion(bytes))?;
        let assigned = assignments(root, src, &mut names);
        let mut facts = Self::default();
        for s in parsed.symbols.iter().filter(|s| s.parent.is_none()) {
            if matches!(s.kind, SymbolKind::Class | SymbolKind::Function)
                && names.unique_definition(&s.name)
            {
                facts
                    .definitions
                    .insert(s.name.clone(), (s.kind, (s.start_line, s.end_line)));
            }
        }
        if let Some(value) = assigned.root
            && value.kind() == "string"
            && let Some(module) = literal(value.utf8_text(src).ok()?).filter(|m| dotted(m))
        {
            facts.root = Some((module.to_owned(), lines(value)));
        }
        if let Some(list) = assigned.patterns
            && parsed
                .refs
                .imports
                .iter()
                .any(|i| i.level == 0 && adapter.detects(Lang::Python, &i.module))
            && matches!(list.kind(), "list" | "tuple")
            && list
                .named_children(&mut list.walk())
                .all(|item| matches!(item.kind(), "call" | "comment"))
        {
            for rule in &adapter.rules {
                if rule.declaration == Declaration::HttpRoute {
                    facts
                        .patterns
                        .extend(patterns(&rule.query, list, src, &mut names));
                }
            }
        }
        Some(facts)
    }
}

fn patterns(query: &Query, list: Node<'_>, src: &[u8], names: &mut Names) -> Vec<Pattern> {
    let mut out = Vec::new();
    let mut cursor = QueryCursor::new();
    cursor.set_max_start_depth(Some(1));
    let mut matches = cursor.matches(query, list, src);
    while let Some(m) = matches.next() {
        if let Some(pattern) = pattern(query, m, list, src, names) {
            out.push(pattern);
        }
    }
    out
}

fn pattern<'t>(
    query: &Query,
    m: &QueryMatch<'_, 't>,
    list: Node<'t>,
    src: &[u8],
    names: &mut Names,
) -> Option<Pattern> {
    let capture = |key: &str| {
        let index = query.capture_index_for_name(key)?;
        m.nodes_for_capture_index(index).next()
    };
    let text = |key| capture(key)?.utf8_text(src).ok();
    let call = capture("target")?;
    let lines = lines(call);
    if call.parent()? != list || names.resolve(text("method")?, lines.0)? != "django.urls.path" {
        return None;
    }
    let handler = names.resolve(text("handler")?, lines.0)?;
    let target = if let Some(resource) = text("resource") {
        if handler != "django.urls.include" {
            return None;
        }
        Target::Include(literal(resource).filter(|m| dotted(m))?.to_owned())
    } else if text("name") == Some("as_view") {
        if names
            .changed
            .contains(&format!("{}.as_view", text("handler")?))
        {
            return None;
        }
        Target::View(handler, SymbolKind::Class)
    } else {
        Target::View(handler, SymbolKind::Function)
    };
    Some(Pattern {
        fragment: fragment(text("path")?)?,
        lines,
        target,
    })
}

fn lookup<'a>(files: &'a BTreeMap<String, Module>, module: &str) -> Option<(&'a str, &'a Module)> {
    let path = module.replace('.', "/");
    let file = files.get_key_value(&format!("{path}.py"));
    let package = files.get_key_value(&format!("{path}/__init__.py"));
    let (key, facts) = file.xor(package)?;
    Some((key, facts))
}

fn site(file: &str, (start_line, end_line): Lines) -> Site<'_> {
    Site {
        file,
        start_line,
        end_line,
    }
}

/// Supply only current files from one unit, keyed by slash-separated
/// unit-relative paths. Without one evidenced root there is no mount.
pub fn mounts(files: &BTreeMap<String, Module>) -> Vec<MountedView<'_>> {
    mounts_with_budget(files, EXPANSION_BYTES)
}

pub(crate) fn mounts_with_budget(
    files: &BTreeMap<String, Module>,
    bytes: usize,
) -> Vec<MountedView<'_>> {
    let mut settings = files.iter().filter_map(|(file, facts)| {
        let (name, lines) = facts.root.as_ref()?;
        Some((name, site(file, *lines)))
    });
    let Some((name, root)) = settings.next() else {
        return Vec::new();
    };
    if settings.next().is_some() {
        return Vec::new();
    }
    let mut walk = Walk {
        files,
        via: vec![root],
        views: Vec::new(),
        remaining: 65_536,
        expansion: Expansion(bytes),
    };
    walk.visit(name, "/");
    walk.views
}

struct Walk<'a> {
    files: &'a BTreeMap<String, Module>,
    via: Vec<Site<'a>>,
    views: Vec<MountedView<'a>>,
    remaining: usize,
    expansion: Expansion,
}

impl<'a> Walk<'a> {
    fn visit(&mut self, name: &str, prefix: &str) {
        let Some((file, facts)) = lookup(self.files, name) else {
            return;
        };
        // Bound both deep and exponentially branching include chains.
        // The same file mounted at a different prefix is still valid.
        if self.via.len() > 20 || self.via.iter().skip(1).any(|s| s.file == file) {
            return;
        }
        for p in &facts.patterns {
            if self.remaining == 0 {
                return;
            }
            self.remaining -= 1;
            let Some(path) = self.expansion.join(&[prefix, &p.fragment]) else {
                continue;
            };
            let declaration = site(file, p.lines);
            match &p.target {
                Target::Include(child) => {
                    self.via.push(declaration);
                    self.visit(child, &path);
                    self.via.pop();
                }
                Target::View(target, expected) => {
                    if let Some((module, handler)) = target.rsplit_once('.')
                        && let Some((source, views)) = lookup(self.files, module)
                        && let Some(&(kind, lines)) = views.definitions.get(handler)
                        && kind == *expected
                    {
                        self.views.push(MountedView {
                            method: None,
                            path,
                            declaration,
                            via: self.via.clone(),
                            handler,
                            kind,
                            definition: site(source, lines),
                            edge: EdgeKind::Receives,
                            confidence: Confidence::Likely,
                        });
                    }
                }
            }
        }
    }
}
