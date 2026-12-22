//! File conventions for a single package with a verified Next dependency.
//! Paths are relative to that package. No config, route manifest or other
//! generated output is evaluated to infer registrations.

use std::collections::{HashMap, HashSet};

use atlas_core::EntryKind;
use atlas_parse::lang::language;
use tree_sitter::{Parser, QueryCursor, StreamingIterator};

use super::{Bindings, Route, RouteSource};
use crate::{Catalogue, Declaration, Origin};

#[derive(Debug, PartialEq, Eq)]
pub struct FileRoute {
    file: String,
    pub path: String,
    page: bool,
}

/// Resolve collisions before binding handlers. Route groups are invisible
/// in URLs and parameter names do not distinguish two dynamic routes.
pub fn files<'a>(paths: &[&'a str]) -> HashMap<&'a str, FileRoute> {
    let root_app = paths.iter().any(|p| p.starts_with("app/"));
    let root_pages = paths.iter().any(|p| p.starts_with("pages/"));
    let mut unique = HashMap::new();
    for &file in paths {
        if (root_app && file.starts_with("src/app/"))
            || (root_pages && file.starts_with("src/pages/"))
        {
            continue;
        }
        if let Some(route) = file_route(file) {
            let key = route
                .path
                .split('/')
                .map(|s| match s {
                    s if s.starts_with("[[...") => "[[...]]",
                    s if s.starts_with("[...") => "[...]",
                    s if s.starts_with('[') => "[]",
                    s => s,
                })
                .collect::<Vec<_>>()
                .join("/");
            unique
                .entry(key)
                .and_modify(|entry| *entry = None)
                .or_insert(Some((file, route)));
        }
    }
    unique.into_values().flatten().collect()
}

fn file_route(file: &str) -> Option<FileRoute> {
    let (router, rest) = file.strip_prefix("src/").unwrap_or(file).split_once('/')?;
    let (stem, ext) = rest.rsplit_once('.')?;
    if !matches!(ext, "js" | "jsx" | "ts" | "tsx") || rest.ends_with(".d.ts") {
        return None;
    }
    let mut parts: Vec<_> = stem.split('/').collect();
    let page = match router {
        "app" => {
            let leaf = parts.pop()?;
            if !matches!(leaf, "page" | "route")
                || parts
                    .iter()
                    .any(|s| s.starts_with(['_', '@']) || s.starts_with("(."))
            {
                return None;
            }
            parts.retain(|s| !(s.starts_with('(') && s.ends_with(')') && s.len() > 2));
            leaf == "page"
        }
        "pages" => {
            // A Pages API default export does not establish a method.
            if stem.starts_with("api/") || matches!(stem, "api" | "_app" | "_document" | "_error") {
                return None;
            }
            if parts.last() == Some(&"index") {
                parts.pop();
            }
            true
        }
        _ => return None,
    };

    let mut params = HashSet::new();
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty()
            || part.starts_with('.')
            || part.chars().any(char::is_control)
            || part.contains(['(', ')', '?', '#', '\\'])
        {
            return None;
        }
        if let Some(inner) = part.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let catch = inner
                .strip_prefix("[...")
                .and_then(|s| s.strip_suffix(']'))
                .or_else(|| inner.strip_prefix("..."));
            let name = catch.unwrap_or(inner);
            if (catch.is_some() && i + 1 != parts.len())
                || name.is_empty()
                || name.starts_with('.')
                || name.contains(['[', ']'])
                || !params.insert(name)
            {
                return None;
            }
        } else if part.contains(['[', ']']) {
            return None;
        }
    }
    Some(FileRoute {
        file: file.to_owned(),
        path: format!("/{}", parts.join("/")),
        page,
    })
}

impl FileRoute {
    /// Read direct exports from the active built-in pack. No import in
    /// the page itself is needed. The caller checked the owning package.
    pub fn bind(&self, catalogue: &Catalogue, input: &RouteSource<'_>) -> Vec<(Route, EntryKind)> {
        if input.manifest_kind != Some("package.json") || input.unit_path != self.file.as_bytes() {
            return Vec::new();
        }
        let Some(adapter) = catalogue.adapters.iter().find(|a| {
            a.origin == Origin::BuiltIn && a.name == "nextjs" && a.detects(input.lang, "next")
        }) else {
            return Vec::new();
        };
        let [rule] = &adapter.rules[..] else {
            return Vec::new();
        };
        let Some(grammar) = language(input.lang) else {
            return Vec::new();
        };
        let mut parser = Parser::new();
        if rule.declaration != Declaration::HttpRoute || parser.set_language(&grammar).is_err() {
            return Vec::new();
        }
        let source = input.bytes;
        let Some(tree) = parser.parse(source, None) else {
            return Vec::new();
        };
        let root = tree.root_node();
        let bindings = Bindings::read(root, source, &adapter.import);
        let query = &rule.query;
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(query, root, source);
        let mut routes = Vec::new();
        let mut seen = HashSet::new();
        let mut ambiguous = HashSet::new();
        while let Some(m) = matches.next() {
            let capture = |name| {
                let index = query.capture_index_for_name(name)?;
                m.nodes_for_capture_index(index).next()
            };
            let (Some(statement), Some(definition), Some(token), Some(handler)) = (
                capture("path"),
                capture("name"),
                capture("method"),
                capture("handler"),
            ) else {
                continue;
            };
            if statement.has_error() {
                continue;
            }
            let default = statement
                .children(&mut statement.walk())
                .any(|n| n.kind() == "default");
            if default != self.page || default != (token.kind() == "default") {
                continue;
            }
            let Ok(handler) = handler.utf8_text(source) else {
                continue;
            };
            let (method, kind) = if default {
                ("GET", EntryKind::HttpRouteInferredMethod)
            } else {
                // The query requires a verb from the allow-list and
                // captures the same identifier as the handler.
                (handler, EntryKind::HttpRouteExportedMethod)
            };
            if !seen.insert(method) {
                ambiguous.insert(method);
            }
            if bindings.assigned.contains(handler) {
                continue;
            }
            let route = Route {
                method: method.to_owned(),
                path: self.path.clone(),
                handler: handler.to_owned(),
                handler_line: definition.start_position().row as u32 + 1,
                start_line: statement.start_position().row as u32 + 1,
                end_line: statement.end_position().row as u32 + 1,
            };
            routes.push((route, kind));
        }
        routes.retain(|(r, _)| !ambiguous.contains(r.method.as_str()));
        routes
    }
}
