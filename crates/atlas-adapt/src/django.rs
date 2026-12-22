//! Static Django URL configurations. Collect one Module per Python file
//! from the indexed bytes and parse (references enabled). Recompute mounts
//! from the current unit's facts, including when only a prefix changed.
//! No filesystem search, imports, settings evaluation or regex execution.

use std::collections::{BTreeMap, BTreeSet};

use atlas_core::{BindingKind, Confidence, EdgeKind, ImportForm, Lang, SymbolKind};
use atlas_parse::FileParse;
use atlas_parse::lang::language;
use tree_sitter::{Node, Parser, Query, QueryCursor, QueryMatch, StreamingIterator};

use crate::{Adapter, Declaration, Origin};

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
#[derive(Default)]
struct Names(BTreeMap<String, Option<(String, u32)>>);

impl Names {
    fn add(&mut self, local: &str, target: Option<String>, line: u32) {
        self.0
            .entry(local.to_owned())
            .and_modify(|v| *v = None)
            .or_insert_with(|| target.map(|t| (t, line)));
    }

    fn resolve(&self, expr: &str, at: u32) -> Option<String> {
        let base = expr.split('.').next()?;
        let (target, line) = self.0.get(base)?.as_ref()?;
        (dotted(expr) && *line < at).then(|| format!("{target}{}", &expr[base.len()..]))
    }

    fn read(file: &str, parsed: &FileParse, top: &BTreeSet<u32>) -> Option<Self> {
        let mut names = Self::default();
        for i in parsed.refs.imports.iter().filter(|i| i.scope.is_none()) {
            if i.form == ImportForm::Glob {
                return None;
            }
            let base = import_base(file, &i.module, i.level).filter(|_| top.contains(&i.line));
            if i.form == ImportForm::Namespace && i.names.is_empty() {
                let first = i.module.split('.').next()?;
                names.add(first, base.map(|_| first.to_owned()), i.line);
            }
            for item in &i.names {
                let local = item.alias.as_deref().unwrap_or(&item.name);
                let target = base.as_ref().map(|base| {
                    if i.form == ImportForm::Namespace {
                        base.clone()
                    } else {
                        format!("{base}.{}", item.name)
                    }
                });
                names.add(local, target, i.line);
            }
        }
        for b in &parsed.refs.bindings {
            if b.scope.is_none() && matches!(b.kind, BindingKind::Local | BindingKind::Constructed)
            {
                names.add(&b.name, None, b.line);
            }
        }
        for s in parsed.symbols.iter().filter(|s| s.parent.is_none()) {
            let module = file.strip_suffix(".py")?;
            let module = module.strip_suffix("/__init__").unwrap_or(module);
            let target = top
                .contains(&s.start_line)
                .then(|| format!("{}.{}", module.replace('/', "."), s.name));
            names.add(&s.name, target, s.start_line);
        }
        Some(names)
    }
}

/// Only a single, unconditional top-level assignment can supply the root
/// or pattern sequence. Reject additional uses such as += and .append().
fn assignment<'t>(root: Node<'t>, src: &[u8], key: &[u8]) -> Option<Node<'t>> {
    let mut cursor = root.walk();
    let mut found = None;
    loop {
        let node = cursor.node();
        if node.kind() == "identifier" && &src[node.byte_range()] == key {
            let parent = node.parent()?;
            if found.is_some()
                || parent.kind() != "assignment"
                || parent.child_by_field_name("left") != Some(node)
                || parent.parent()?.parent()? != root
            {
                return None;
            }
            found = Some(parent.child_by_field_name("right")?);
        }
        if !cursor.goto_first_child() {
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return found;
                }
            }
        }
    }
}

impl Module {
    pub fn read(adapter: &Adapter, file: &str, src: &[u8], parsed: &FileParse) -> Option<Self> {
        if adapter.origin != Origin::BuiltIn
            || adapter.name != "django"
            || !adapter.detects(Lang::Python, "django.urls")
            || !file.ends_with(".py")
            || parsed.problem.is_some()
        {
            return None;
        }
        let mut parser = Parser::new();
        parser.set_language(&language(Lang::Python)?).ok()?;
        let tree = parser.parse(src, None)?;
        let root = tree.root_node();
        if root.has_error() {
            return None;
        }
        let top = root
            .named_children(&mut root.walk())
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
        let names = Names::read(file, parsed, &top)?;
        let mut facts = Self::default();
        for s in parsed.symbols.iter().filter(|s| s.parent.is_none()) {
            if matches!(s.kind, SymbolKind::Class | SymbolKind::Function)
                && matches!(names.0.get(&s.name), Some(Some(_)))
            {
                facts
                    .definitions
                    .insert(s.name.clone(), (s.kind, (s.start_line, s.end_line)));
            }
        }
        if let Some(value) = assignment(root, src, b"ROOT_URLCONF")
            && value.kind() == "string"
            && let Some(module) = literal(value.utf8_text(src).ok()?).filter(|m| dotted(m))
        {
            facts.root = Some((module.to_owned(), lines(value)));
        }
        if let Some(list) = assignment(root, src, b"urlpatterns")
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
                        .extend(patterns(&rule.query, list, src, &names));
                }
            }
        }
        Some(facts)
    }
}

fn patterns(query: &Query, list: Node<'_>, src: &[u8], names: &Names) -> Vec<Pattern> {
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
    names: &Names,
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
    };
    walk.visit(name, "/");
    walk.views
}

struct Walk<'a> {
    files: &'a BTreeMap<String, Module>,
    via: Vec<Site<'a>>,
    views: Vec<MountedView<'a>>,
    remaining: usize,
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
            let path = format!("{prefix}{}", p.fragment);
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
