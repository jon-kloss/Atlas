//! The inspector's Overview answers (#138), built from the in-memory graph
//! of the ready index. Pure functions over a [`Graph`]: no SQLite, no main
//! thread. The one read from disk is a symbol's signature (see
//! [`signature_of`]).

use std::path::Path;
use std::sync::OnceLock;

pub mod containers;

use atlas_api::overview::{
    Badge, FileKind, FileOverview, INLINE_SYMBOLS, LensValue, Overview, SIGNATURE_MAX_CHARS,
    SYMBOL_KIND_NAMES, SymbolOverview, SymbolRow,
};
use atlas_api::{ApiError, ErrorCode, LensId, NodeId, NodeRef};
use atlas_core::{Lang, MetricKey, NodeFlags, NodeKind};
use atlas_graph::Graph;
use atlas_graph::memory::{Ix, SYMBOL_BIT};
use atlas_layout::grid::Bucket;

fn not_found() -> ApiError {
    ApiError::new(
        ErrorCode::NotFound,
        "no such file or symbol in this repository",
    )
}

fn node_ref(g: &Graph, ix: Ix) -> NodeRef {
    let path = g.path(ix);
    NodeRef {
        id: NodeId::from(g.id(ix)),
        kind: g.kind(ix).into(),
        name: g.name(ix).to_owned(),
        // Paths are bytes (SDD 21); the interface gets a lossy form.
        path: (!path.is_empty()).then(|| String::from_utf8_lossy(path).into_owned()),
    }
}

/// The display name of a language; `None` for files Atlas has no name for.
#[must_use]
pub fn language_name(lang: Lang) -> Option<&'static str> {
    Some(match lang {
        Lang::Other => return None,
        Lang::C => "C",
        Lang::Cpp => "C++",
        Lang::Rust => "Rust",
        Lang::Python => "Python",
        Lang::TypeScript => "TypeScript",
        Lang::Tsx => "TSX",
        Lang::JavaScript => "JavaScript",
        Lang::Go => "Go",
        Lang::CSharp => "C#",
        Lang::Java => "Java",
    })
}

fn subkind_name(g: &Graph, ix: Ix) -> String {
    g.subkind(ix)
        .symbol_kind(NodeKind::Symbol)
        .map_or("function", |k| SYMBOL_KIND_NAMES[k.value() as usize])
        .to_owned()
}

/// The symbols of `file` in source order, each method after its class
/// (Rust methods can come before their `impl` type in the file), with
/// depth. Capped at 15 deep.
fn symbol_rows(g: &Graph, file: Ix) -> Vec<SymbolRow> {
    let Some(syms) = g.symbols_of(file) else {
        return Vec::new();
    };
    let mut list: Vec<Ix> = syms.collect();
    list.sort_by_key(|&s| (g.start_line(s), g.end_line(s), g.id(s)));
    let pos: std::collections::HashMap<Ix, usize> =
        list.iter().enumerate().map(|(i, &s)| (s, i)).collect();
    // Children by parent position, in source order; roots are those whose
    // parent is the file (or any symbol not in the list).
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); list.len()];
    let mut roots = Vec::new();
    for (i, &s) in list.iter().enumerate() {
        match g.parent(s).and_then(|p| pos.get(&p)).copied() {
            Some(p) if p != i => kids[p].push(i),
            _ => roots.push(i),
        }
    }
    let mut out = Vec::with_capacity(list.len());
    let mut seen = vec![false; list.len()];
    // Iterative depth-first walk: a pathological parent chain cannot
    // overflow the stack.
    let mut stack: Vec<(usize, u8)> = roots.iter().rev().map(|&i| (i, 0)).collect();
    while let Some((i, depth)) = stack.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        let s = list[i];
        out.push(SymbolRow {
            id: NodeId::from(g.id(s)),
            name: g.name(s).to_owned(),
            subkind: subkind_name(g, s),
            start_line: g.start_line(s),
            end_line: g.end_line(s),
            depth,
        });
        for &k in kids[i].iter().rev() {
            stack.push((k, depth.saturating_add(1).min(15)));
        }
    }
    // A cycle in corrupt parents would leave rows out: add them flat.
    for (i, done) in seen.iter().enumerate() {
        if !done {
            let s = list[i];
            out.push(SymbolRow {
                id: NodeId::from(g.id(s)),
                name: g.name(s).to_owned(),
                subkind: subkind_name(g, s),
                start_line: g.start_line(s),
                end_line: g.end_line(s),
                depth: 0,
            });
        }
    }
    out
}

fn file_ix(g: &Graph, id: atlas_core::NodeId) -> Option<Ix> {
    g.ix(id)
        .filter(|ix| ix & SYMBOL_BIT == 0 && g.kind(*ix) == NodeKind::File)
}

/// All symbol rows of the file `id` (`list_symbols`).
pub fn list_symbols(g: &Graph, id: atlas_core::NodeId) -> Result<Vec<SymbolRow>, ApiError> {
    let ix = file_ix(g, id).ok_or_else(not_found)?;
    Ok(symbol_rows(g, ix))
}

fn file_overview(g: &Graph, ix: Ix) -> FileOverview {
    let flags = g.flags(ix);
    let kind_of_file = g
        .subkind(ix)
        .file_kind(NodeKind::File)
        .map_or(FileKind::Source, FileKind::from);
    let asset = kind_of_file == FileKind::Asset;
    let loc = g.metric(MetricKey::Loc, ix).map(|v| v as u32);
    let bytes = g
        .metric(MetricKey::Bytes, ix)
        .map(|v| v.min(f64::from(u32::MAX)) as u32);
    // Assets have bytes and no lines: never "0 lines".
    let lines = if asset { None } else { loc };
    let bucket = if asset {
        Bucket::from_asset_bytes(u64::from(bytes.unwrap_or(0)))
    } else {
        Bucket::from_lines(loc.unwrap_or(0))
    };
    let mut badges = Vec::new();
    for (flag, badge) in [
        (NodeFlags::PARSE_ERRORS, Badge::ParseProblem),
        (NodeFlags::STRUCTURE_ONLY, Badge::StructureOnly),
        (NodeFlags::VERY_LARGE, Badge::VeryLarge),
        (NodeFlags::NOT_PARSED, Badge::NotParsedTooLarge),
    ] {
        if flags.contains(flag) {
            badges.push(badge);
        }
    }
    let size_value = if asset {
        bytes.map(f64::from)
    } else {
        loc.map(f64::from)
    };
    let mut lens_values: Vec<LensValue> = size_value
        .map(|value| LensValue {
            lens: LensId::Size,
            value,
            class: None,
        })
        .into_iter()
        .collect();
    // The graph lenses, once the connections are measured: reach is
    // written for every parsed file then, fan-in and fan-out also for a
    // file too large to parse.
    let measured = [
        atlas_core::MetricKey::Reach,
        atlas_core::MetricKey::FanIn,
        atlas_core::MetricKey::FanOut,
    ]
    .into_iter()
    .any(|k| g.metric(k, ix).is_some());
    if measured {
        for lens in crate::repo::lenses::LENSES {
            let def = crate::repo::scene_lens(lens).def();
            if !def.uses_connections {
                continue;
            }
            let scene = crate::repo::scene_lens(lens);
            let class = match def.colour {
                atlas_scene::ColourDef::Classes { classes, .. } => {
                    atlas_scene::from_graph::file_class(g, ix, scene)
                        .and_then(|k| classes.get(usize::from(k)))
                        .map(|c| c.name.to_owned())
                }
                _ => None,
            };
            lens_values.push(LensValue {
                lens,
                value: f64::from(atlas_scene::from_graph::file_value(g, ix, scene)),
                class,
            });
        }
    }
    let mut symbols = symbol_rows(g, ix);
    let symbols_total = u32::try_from(symbols.len()).unwrap_or(u32::MAX);
    symbols.truncate(INLINE_SYMBOLS);
    FileOverview {
        node: node_ref(g, ix),
        kind_of_file,
        language: language_name(g.lang(ix)).map(str::to_owned),
        lines,
        bytes,
        plot_cells: bucket.side() as u8,
        badges,
        lens_values,
        symbols,
        symbols_total,
    }
}

fn symbol_overview(g: &Graph, root: &Path, ix: Ix) -> Result<SymbolOverview, ApiError> {
    let file = g.file(ix).or_else(|| {
        // A symbol's `file` column; fall back to the nearest file above.
        let mut cur = ix;
        for _ in 0..64 {
            cur = g.parent(cur)?;
            if g.kind(cur) == NodeKind::File {
                return Some(cur);
            }
        }
        None
    });
    let file = file.ok_or_else(not_found)?;
    let parent = g
        .parent(ix)
        .filter(|&p| p & SYMBOL_BIT != 0)
        .map(|p| node_ref(g, p));
    let (start_line, end_line) = (g.start_line(ix), g.end_line(ix));
    let signature = signature_of(g, root, file, ix);
    Ok(SymbolOverview {
        node: node_ref(g, ix),
        subkind: subkind_name(g, ix),
        signature,
        file: node_ref(g, file),
        parent,
        start_line,
        end_line,
    })
}

/// The overview of the file or symbol `id`. `notFound` for any other node
/// in M1; modules, districts and regions are answered by
/// [`containers::container_overview`].
pub fn overview(g: &Graph, root: &Path, id: atlas_core::NodeId) -> Result<Overview, ApiError> {
    let ix = g.ix(id).ok_or_else(not_found)?;
    if ix & SYMBOL_BIT != 0 {
        return symbol_overview(g, root, ix).map(Overview::Symbol);
    }
    match g.kind(ix) {
        NodeKind::File => Ok(Overview::File(file_overview(g, ix))),
        _ => Err(not_found()),
    }
}

// ---- signatures ------------------------------------------------------

/// Largest file read for a signature.
const SIGNATURE_FILE_LIMIT: u64 = 4 << 20;

fn queries() -> Option<&'static atlas_parse::Queries> {
    static Q: OnceLock<Option<atlas_parse::Queries>> = OnceLock::new();
    Q.get_or_init(|| atlas_parse::Queries::new().ok()).as_ref()
}

/// The source text of the symbol's definition up to its body, from the
/// parser's signature range (SDD 18.4 has no signature column). The file is
/// read from disk and parsed again; the symbol is matched by name, kind and
/// start line, and `None` is the answer when the file changed since the index
/// or cannot be read. Whitespace is collapsed; at most
/// [`SIGNATURE_MAX_CHARS`] characters.
fn signature_of(g: &Graph, root: &Path, file: Ix, sym: Ix) -> Option<String> {
    let lang = g.lang(file);
    let kind = g.subkind(sym).symbol_kind(NodeKind::Symbol)?;
    // The same checks as the code panel: nothing outside the root.
    let resolved = crate::files::resolve::resolve_entry(crate::api::FileEntry {
        path: super::nodes::join(root, g.path(file)),
        root: root.to_path_buf(),
        name: g.name(file).to_owned(),
        asset: false,
    })
    .ok()?;
    if std::fs::metadata(&resolved.path).ok()?.len() > SIGNATURE_FILE_LIMIT {
        return None;
    }
    let bytes = std::fs::read(&resolved.path).ok()?;
    let mut ctx = atlas_parse::ThreadCtx::new(queries()?);
    let parsed = atlas_parse::extract_file(&mut ctx, lang, &bytes);
    let (name, start) = (g.name(sym), g.start_line(sym));
    let s = parsed
        .symbols
        .iter()
        .find(|s| s.name == name && s.kind == kind && s.start_line == start)?;
    let (a, b) = (s.sig.0 as usize, s.sig.1 as usize);
    let text = String::from_utf8_lossy(bytes.get(a..b)?);
    Some(clean_signature(&text))
}

/// Collapses runs of whitespace to one space and cuts at
/// [`SIGNATURE_MAX_CHARS`] characters (with an ellipsis).
fn clean_signature(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= SIGNATURE_MAX_CHARS {
        return joined;
    }
    let mut cut: String = joined.chars().take(SIGNATURE_MAX_CHARS - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests;
