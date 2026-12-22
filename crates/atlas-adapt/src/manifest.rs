use atlas_core::Lang;
use atlas_parse::lang::language;
use atlas_walk::project as files;
use serde::Deserialize;
use tree_sitter::CaptureQuantifier::{One, OneOrMore};
use tree_sitter::{Language, Query};

use crate::{Adapter, Declaration, Origin, Rule};

pub(super) fn valid_name(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    adapter: Header,
    #[serde(default)]
    entry_point: Vec<Entry>,
    #[serde(default)]
    edge: Vec<Edge>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    name: String,
    language: Lang,
    detect: Detection,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Detection {
    import: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    kind: String,
    query: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edge {
    kind: String,
    query: String,
    r#match: String,
}

pub(super) fn load(origin: Origin, root: &files::Directory, file: &str) -> Result<Adapter, String> {
    let text = files::manifest(root, file)?;
    parse(origin, file, &text, |path| files::query(root, path))
}

pub(super) fn parse(
    origin: Origin,
    file: &str,
    text: &str,
    read: impl Fn(&str) -> Result<String, String>,
) -> Result<Adapter, String> {
    let manifest: Manifest = toml::from_str(text).map_err(|e: toml::de::Error| {
        let reason = match e.message() {
            s if s.starts_with("unknown field") => "unsupported manifest field",
            // Serde supplies the missing key from the static schema.
            s if s.starts_with("missing field") => s,
            s if s.starts_with("unknown variant") => "unknown adapter language",
            _ => "invalid adapter TOML",
        };
        let offset = e.span().map_or(0, |span| span.start);
        format!("{reason} at byte {offset}")
    })?;
    let header = manifest.adapter;
    let import = header.detect.import;
    for (field, value) in [("adapter.name", &header.name), ("detect.import", &import)] {
        if !valid_name(value) {
            return Err(format!("expected a nonblank, unpadded {field}"));
        }
    }
    let grammar = language(header.language).ok_or("no compiled grammar for adapter.language")?;
    let mut rules = Vec::new();
    for (i, entry) in manifest.entry_point.into_iter().enumerate() {
        if entry.kind != "http_route" {
            return Err(format!("entry_point[{i}] expected kind = 'http_route'"));
        }
        let rule = compile(&read, &grammar, Declaration::HttpRoute, entry.query)
            .map_err(|e| format!("entry_point[{i}] {e}"))?;
        rules.push(rule);
    }
    for (i, edge) in manifest.edge.into_iter().enumerate() {
        if edge.kind != "sends" || edge.r#match != "http_route" {
            return Err(format!(
                "edge[{i}] expected kind = 'sends' and match = 'http_route'"
            ));
        }
        let rule = compile(&read, &grammar, Declaration::SendsToHttpRoute, edge.query)
            .map_err(|e| format!("edge[{i}] {e}"))?;
        rules.push(rule);
    }
    if rules.is_empty() {
        return Err("expected at least one [[entry_point]] or [[edge]]".into());
    }
    Ok(Adapter {
        origin,
        manifest: file.to_owned(),
        name: header.name,
        language: header.language,
        import,
        rules,
    })
}

fn compile(
    read: &impl Fn(&str) -> Result<String, String>,
    grammar: &Language,
    declaration: Declaration,
    file: String,
) -> Result<Rule, String> {
    let source = read(&file)?;
    let label = file.escape_default();
    if source.contains('\0') {
        return Err(format!("{label} unexpected NUL in query"));
    }
    let query = Query::new(grammar, &source).map_err(|e| {
        let (line, column) = (e.row + 1, e.column + 1);
        format!("{label}:{line}:{column} invalid query ({:?})", e.kind)
    })?;
    validate(&query, declaration).map_err(|e| format!("{label} {e}"))?;
    Ok(Rule {
        declaration,
        file,
        query,
        source,
    })
}

fn validate(query: &Query, declaration: Declaration) -> Result<(), String> {
    const ALLOWED: &[&str] = &["handler", "method", "path", "name", "resource", "target"];
    if query.pattern_count() == 0 {
        return Err("expected at least one query pattern".into());
    }
    for name in query.capture_names() {
        if !ALLOWED.contains(name) {
            return Err(format!("unsupported capture @{}", name.escape_default()));
        }
    }
    let required: &[&str] = match declaration {
        Declaration::HttpRoute => &["method", "path", "handler"],
        Declaration::SendsToHttpRoute => &["method", "path"],
    };
    // A capture present in a different pattern (or in just one branch
    // of an alternative) does not supply a value for every match.
    for pattern in 0..query.pattern_count() {
        if !query.general_predicates(pattern).is_empty()
            || !query.property_settings(pattern).is_empty()
            || !query.property_predicates(pattern).is_empty()
        {
            return Err(format!("pattern {pattern} unsupported predicate/directive"));
        }
        for name in required {
            let count = query
                .capture_index_for_name(name)
                .map(|id| query.capture_quantifiers(pattern)[id as usize]);
            if !matches!(count, Some(One | OneOrMore)) {
                return Err(format!("pattern {pattern} requires @{name} in every match"));
            }
        }
    }
    Ok(())
}
