//! File conventions for a single package with a verified Next dependency.
//! Paths are relative to that package. No config, route manifest or other
//! generated output is evaluated to infer registrations.

use std::collections::{HashMap, HashSet};

use tree_sitter::{Node, Query, QueryCursor, StreamingIterator};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum Method<'a> {
    Export(&'a str),
    PageGet,
}

pub(super) struct Export<'tree, 'src> {
    pub method: Method<'src>,
    pub handler: &'src str,
    pub definition: Node<'tree>,
    pub statement: Node<'tree>,
}

pub(super) struct FileRoute {
    pub path: String,
    page: bool,
}

/// Resolve collisions before binding handlers. Route groups are invisible
/// in URLs and parameter names do not distinguish two dynamic routes.
pub(super) fn files<'a>(paths: &[&'a str]) -> HashMap<&'a str, FileRoute> {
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
    let file = file.strip_prefix("src/").unwrap_or(file);
    let (router, rest) = file.split_once('/')?;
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
        path: format!("/{}", parts.join("/")),
        page,
    })
}

impl FileRoute {
    pub(super) fn exports<'tree, 'src>(
        &self,
        query: &Query,
        root: Node<'tree>,
        source: &'src [u8],
    ) -> Vec<Export<'tree, 'src>> {
        if root.has_error() {
            return Vec::new();
        }
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(query, root, source);
        let mut exports = Vec::new();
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
            let default = statement
                .children(&mut statement.walk())
                .any(|n| n.kind() == "default");
            if default != self.page || default != (token.kind() == "default") {
                continue;
            }
            let (Ok(method), Ok(handler)) = (token.utf8_text(source), handler.utf8_text(source))
            else {
                continue;
            };
            let method = if default {
                Method::PageGet
            } else {
                Method::Export(method)
            };
            if !seen.insert(method) {
                ambiguous.insert(method);
            }
            exports.push(Export {
                method,
                handler,
                definition,
                statement,
            });
        }
        exports.retain(|e| !ambiguous.contains(&e.method));
        exports
    }
}
