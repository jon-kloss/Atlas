//! `atlas query <tool>`: read-only questions about an existing index with
//! links, answered as one JSON object on stdout (SDD 18.7, story #312).
//!
//! It never indexes. Exit codes: 0 done, 1 no index or no links (or the
//! index cannot be read), 2 usage (a target that is not in the index, a
//! path outside the repository, a bad folder).
//!
//! Shapes (open question Q27, an assumption; they are meant to match what
//! the MCP tools return later): every path is repository-relative; lists
//! are sorted; a path that is not UTF-8 is written with `\xNN` escapes as
//! the dump does. Blast radius answers at file grain (open question Q17).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use atlas_core::{Confidence, MetricKey, NodeId, NodeKind, RepoPath};
use atlas_graph::location::{cache_root_from_env, index_path, repo_dir};
use atlas_graph::memory::{Graph, Ix, Load};
use atlas_graph::query::cycles::{file_cycles, module_cycles};
use atlas_graph::query::path::{DEFAULT_MAX_PATHS, MAX_PATHS, paths_between, step_confidence};
use atlas_graph::query::{EdgeFilter, Scratch, blast::blast_radius, district_of};
use atlas_graph::schema::{SCHEMA_VERSION, meta_key};
use atlas_graph::{NodeRow, Store};
use atlas_index::measure;
use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::output::{clean, clean_path};

const FAILED: u8 = 1;
const USAGE: u8 = 2;

/// Shown with every `unused` answer until entry points exist (SDD 6.5, M3).
const PROVISIONAL_NOTE: &str = "Provisional until entry points and adapters exist (M3): main \
    functions, test runners, framework handlers and scripts can look unused. Files with an \
    exported symbol, entry-named files (lib.rs, main.rs, build.rs, src/bin, __init__.py, \
    __main__.py) and test files are never listed.";

#[derive(Args, Debug)]
pub struct QueryArgs {
    #[command(subcommand)]
    pub tool: Tool,
}

#[derive(Args, Debug)]
pub struct Common {
    /// The repository folder (default: the current folder)
    pub folder: Option<PathBuf>,
    /// Cache folder root instead of the OS cache folder
    #[arg(long, value_name = "DIR", env = "ATLAS_CACHE_DIR")]
    pub cache_dir: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
pub enum Tool {
    /// What depends on a file or folder: `<path>[#symbol]`, to a depth
    BlastRadius {
        /// Repository-relative path of a file or folder; `#symbol` names a
        /// symbol of the file and is answered for the file
        target: String,
        /// Layers of dependants to follow
        #[arg(long, default_value_t = 2, value_parser = crate::cli::at_least_one::<u32>)]
        depth: u32,
        /// Also follow Possible edges
        #[arg(long)]
        include_possible: bool,
        #[command(flatten)]
        common: Common,
    },
    /// Shortest dependency paths between two files
    ///
    /// Tries FROM to TO, then TO to FROM, and says which way it found.
    /// A symbol (`path#symbol`) stands for its file, as in the app; two ends
    /// in one file are answered from a direct symbol edge between them. A
    /// folder is not supported: give files. Each path carries the
    /// confidence of every link and its weakest link.
    Path {
        /// Repository-relative file, `path` or `path#symbol`
        from: String,
        /// Repository-relative file, `path` or `path#symbol`
        to: String,
        /// Most paths to list (0 means the default, 20; at most 200)
        #[arg(long, default_value_t = DEFAULT_MAX_PATHS)]
        max: usize,
        /// Also follow Possible edges
        #[arg(long)]
        possible: bool,
        #[command(flatten)]
        common: Common,
    },
    /// Dependency cycles, largest first
    Cycles {
        /// Cycles between modules instead of files
        #[arg(long)]
        modules: bool,
        #[command(flatten)]
        common: Common,
    },
    /// Files and symbols nothing depends on (provisional)
    ///
    /// The answer always carries `unused_symbols` and
    /// `possibly_unused_symbols`: how many symbols look unused, and how many
    /// only Possible edges point at, counted whatever the flags. The
    /// `symbols` list is there only with `--symbols`.
    Unused {
        /// Also list symbols (without it, only their counts are given)
        #[arg(long)]
        symbols: bool,
        /// Also list possibly unused code (only Possible edges point at it):
        /// files, and symbols too with `--symbols`
        #[arg(long)]
        include_possible: bool,
        #[command(flatten)]
        common: Common,
    },
    /// The ten files with the highest reach
    Landmarks {
        #[command(flatten)]
        common: Common,
    },
}

struct Fail(u8, String);

impl Fail {
    fn failed(msg: impl Into<String>) -> Fail {
        Fail(FAILED, msg.into())
    }
    fn usage(msg: impl Into<String>) -> Fail {
        Fail(USAGE, msg.into())
    }
}

pub fn run(args: &QueryArgs) -> ExitCode {
    match answer(&args.tool) {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(Fail(code, msg)) => {
            eprintln!("atlas: query: {}", clean(&msg));
            ExitCode::from(code)
        }
    }
}

fn common(t: &Tool) -> &Common {
    match t {
        Tool::BlastRadius { common, .. }
        | Tool::Path { common, .. }
        | Tool::Cycles { common, .. }
        | Tool::Unused { common, .. }
        | Tool::Landmarks { common } => common,
    }
}

/// The opened index: its repository root and the read-only store.
struct Index {
    root: PathBuf,
    store: Store,
}

fn open(c: &Common) -> Result<Index, Fail> {
    let given = c.folder.clone().unwrap_or_else(|| PathBuf::from("."));
    let root = match std::fs::metadata(&given) {
        Ok(m) if m.is_dir() => std::fs::canonicalize(&given)
            .map_err(|e| Fail::usage(format!("{}: {e}", clean_path(&given))))?,
        Ok(_) => return Err(Fail::usage(format!("{}: not a folder", clean_path(&given)))),
        Err(e) => return Err(Fail::usage(format!("{}: {e}", clean_path(&given)))),
    };
    let cache = c
        .cache_dir
        .clone()
        .map(Ok)
        .unwrap_or_else(cache_root_from_env)
        .map_err(|e| Fail::failed(e.to_string()))?;
    let file = index_path(&repo_dir(&cache, &root));
    let hint = format!("run `atlas index --links {}` first", clean_path(&given));
    if !file.is_file() {
        return Err(Fail::failed(format!(
            "no index for {}; {hint}",
            clean_path(&root)
        )));
    }
    let store = Store::open_read_only(&file)
        .map_err(|e| Fail::failed(format!("the index cannot be read: {e}")))?;
    let version = store
        .meta(meta_key::SCHEMA_VERSION)
        .map_err(|e| Fail::failed(format!("the index cannot be read: {e}")))?;
    if version.as_deref() != Some(SCHEMA_VERSION.to_string().as_str()) {
        return Err(Fail::failed(format!(
            "the index was written with another schema version; {hint}"
        )));
    }
    let measured = store
        .meta(measure::MEASURED_FOR)
        .map_err(|e| Fail::failed(e.to_string()))?
        .unwrap_or_default();
    if measured.is_empty() {
        return Err(Fail::failed(format!("the index has no links; {hint}")));
    }
    if !measure::is_current(&store).unwrap_or(false) {
        eprintln!("atlas: query: warning: the stored metrics are older than the links; {hint}");
    }
    Ok(Index { root, store })
}

/// A path as JSON text: UTF-8 as is, anything else escaped.
fn text(path: &[u8]) -> String {
    match std::str::from_utf8(path) {
        Ok(s) if !s.chars().any(char::is_control) => s.to_string(),
        _ => path.escape_ascii().to_string(),
    }
}

fn answer(tool: &Tool) -> Result<Value, Fail> {
    let idx = open(common(tool))?;
    match tool {
        Tool::BlastRadius {
            target,
            depth,
            include_possible,
            ..
        } => blast(&idx, target, *depth, *include_possible),
        Tool::Path {
            from,
            to,
            max,
            possible,
            ..
        } => paths(&idx, from, to, *max, *possible),
        Tool::Cycles { modules, .. } => cycles(&idx, *modules),
        Tool::Unused {
            symbols,
            include_possible,
            ..
        } => unused(&idx, *symbols, *include_possible),
        Tool::Landmarks { .. } => landmarks(&idx),
    }
}

fn graph(idx: &Index) -> Result<Graph, Fail> {
    Graph::load(&idx.store, Load::Structure).map_err(|e| Fail::failed(e.to_string()))
}

/// Structure nodes by path, live files, modules and units.
fn by_path(g: &Graph) -> HashMap<Vec<u8>, Ix> {
    let mut m = HashMap::new();
    for n in 0..g.structure_len() as Ix {
        if g.is_live(n) && !g.path(n).is_empty() {
            m.entry(g.path(n).to_vec()).or_insert(n);
        }
    }
    m
}

/// Turn a user's path into the repository-relative bytes the index uses.
fn relative(idx: &Index, given: &str) -> Result<Vec<u8>, Fail> {
    let p = Path::new(given);
    let rel: PathBuf = if p.is_absolute() {
        // Try the path as typed, then with its folder resolved (a symlinked
        // /tmp), against the canonical root.
        let resolved = p
            .parent()
            .and_then(|d| std::fs::canonicalize(d).ok())
            .zip(p.file_name())
            .map(|(d, n)| d.join(n));
        let for_strip = match &resolved {
            Some(r) if r.strip_prefix(&idx.root).is_ok() => r.as_path(),
            _ => p,
        };
        for_strip
            .strip_prefix(&idx.root)
            .map_err(|_| {
                Fail::usage(format!(
                    "{}: outside the repository {}",
                    clean(given),
                    clean_path(&idx.root)
                ))
            })?
            .to_path_buf()
    } else {
        p.to_path_buf()
    };
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            std::path::Component::Normal(s) => parts.push(s.to_owned()),
            std::path::Component::CurDir => {}
            _ => {
                return Err(Fail::usage(format!(
                    "{}: not a path inside the repository",
                    clean(given)
                )));
            }
        }
    }
    let rel: PathBuf = parts.iter().collect();
    RepoPath::from_rel_os(&rel)
        .map(|r| r.as_bytes().to_vec())
        .map_err(|e| Fail::usage(format!("{}: {e}", clean(given))))
}

fn find(idx: &Index, g: &Graph, paths: &HashMap<Vec<u8>, Ix>, given: &str) -> Result<Ix, Fail> {
    let rel = relative(idx, given)?;
    paths
        .get(&rel)
        .copied()
        .ok_or_else(|| {
            Fail::usage(format!(
                "{}: not in the index (a path is relative to the repository, like src/lib.rs)",
                clean(given)
            ))
        })
        .inspect(|&n| debug_assert!(g.is_live(n)))
}

fn filter(include_possible: bool) -> EdgeFilter {
    let f = EdgeFilter::dependencies();
    if include_possible {
        f.including_possible()
    } else {
        f
    }
}

fn blast(idx: &Index, target: &str, depth: u32, possible: bool) -> Result<Value, Fail> {
    let g = graph(idx)?;
    let paths = by_path(&g);
    // A whole-target path wins (a folder named `C#`); else split at the
    // last `#`.
    let whole = relative(idx, target)
        .ok()
        .is_some_and(|r| paths.contains_key(&r));
    let (path, symbol) = match target.rsplit_once('#') {
        Some((p, s)) if !s.is_empty() && !whole => (p, Some(s)),
        _ => (target, None),
    };
    let start = find(idx, &g, &paths, path)?;
    if let Some(name) = symbol {
        if g.kind(start) != NodeKind::File {
            return Err(Fail::usage(format!(
                "{}: a symbol needs a file",
                clean(path)
            )));
        }
        let syms = idx
            .store
            .symbols_of(g.id(start))
            .map_err(|e| Fail::failed(e.to_string()))?;
        let same: Vec<_> = syms.iter().filter(|s| s.name == name).collect();
        let shown = clean(path);
        if same.is_empty() {
            let mut names: Vec<String> = syms.iter().map(|s| clean(&s.name)).collect();
            names.sort();
            names.dedup();
            let hint = if names.is_empty() {
                "the file has no symbols; type the file path alone".to_string()
            } else {
                let more = names.len().saturating_sub(5);
                names.truncate(5);
                let tail = if more > 0 {
                    format!(", and {more} more")
                } else {
                    String::new()
                };
                format!(
                    "symbols in this file include {}{tail}; type {shown}#<one of them>",
                    names.join(", ")
                )
            };
            return Err(Fail::usage(format!(
                "{shown}: no symbol named {} in the file ({hint})",
                clean(name)
            )));
        }
        if same.len() > 1 {
            // The answer is for the whole file whichever one is meant, so it
            // is still given; the note goes to stderr.
            let mut at: Vec<u32> = same.iter().map(|s| s.start_line).collect();
            at.sort_unstable();
            let lines: Vec<String> = at.iter().map(u32::to_string).collect();
            eprintln!(
                "atlas: note: {} symbols are named {} in {shown} (lines {}); the answer is for the whole file",
                same.len(),
                clean(name),
                lines.join(", ")
            );
        }
    }
    let mut scratch = Scratch::new();
    let b = blast_radius(&g, &[start], depth, &filter(possible), &mut scratch);
    let mut files: Vec<(u8, Vec<u8>)> = b
        .nodes
        .iter()
        .map(|&(n, d)| (d, g.path(n).to_vec()))
        .collect();
    files.sort();
    let mut districts: Vec<(u32, Vec<u8>)> = b
        .per_district
        .iter()
        .map(|&(d, c)| (c, g.path(district_of(&g, d)).to_vec()))
        .collect();
    districts.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut out = json!({
        "target": text(g.path(start)),
        "grain": "file",
        "depth": depth,
        "count": b.nodes.len(),
        "per_district": districts
            .iter()
            .map(|(c, d)| json!({ "district": text(d), "count": c }))
            .collect::<Vec<_>>(),
        "files": files
            .iter()
            .map(|(d, p)| json!({ "path": text(p), "depth": d }))
            .collect::<Vec<_>>(),
    });
    if let (Some(name), Some(m)) = (symbol, out.as_object_mut()) {
        m.insert("symbol".into(), json!(name));
    }
    Ok(out)
}

/// One end of a path query: its file, and the symbol when one was named.
struct End {
    file: Ix,
    symbol: Option<NodeRow>,
}

/// Split `path#symbol` as `blast` does (a whole-target path wins), and
/// find the file and symbol. Folders and other non-files are refused.
fn end(idx: &Index, g: &Graph, map: &HashMap<Vec<u8>, Ix>, given: &str) -> Result<End, Fail> {
    let whole = relative(idx, given)
        .ok()
        .is_some_and(|r| map.contains_key(&r));
    let (path, name) = match given.rsplit_once('#') {
        Some((p, s)) if !s.is_empty() && !whole => (p, Some(s)),
        _ => (given, None),
    };
    let file = find(idx, g, map, path)?;
    if g.kind(file) != NodeKind::File {
        return Err(Fail::usage(format!(
            "{}: a folder is not supported by `path`; give files (or path#symbol)",
            clean(path)
        )));
    }
    let Some(name) = name else {
        return Ok(End { file, symbol: None });
    };
    let syms = idx
        .store
        .symbols_of(g.id(file))
        .map_err(|e| Fail::failed(e.to_string()))?;
    let mut same: Vec<NodeRow> = syms.into_iter().filter(|s| s.name == name).collect();
    same.sort_by_key(|s| (s.start_line, s.id.as_i64()));
    if same.is_empty() {
        return Err(Fail::usage(format!(
            "{}: no symbol named {} in the file",
            clean(path),
            clean(name)
        )));
    }
    if same.len() > 1 {
        eprintln!(
            "atlas: note: {} symbols are named {} in {}; the first one is used",
            same.len(),
            clean(name),
            clean(path)
        );
    }
    Ok(End {
        file,
        symbol: Some(same.swap_remove(0)),
    })
}

fn confidence_name(c: Confidence) -> String {
    format!("{c:?}").to_lowercase()
}

fn paths(idx: &Index, from: &str, to: &str, max: usize, possible: bool) -> Result<Value, Fail> {
    let g = graph(idx)?;
    let map = by_path(&g);
    let a = end(idx, &g, &map, from)?;
    let b = end(idx, &g, &map, to)?;
    // As the app: 0 is the default, and the count is capped.
    let max = if max == 0 {
        DEFAULT_MAX_PATHS
    } else {
        max.min(MAX_PATHS)
    };
    let f = filter(possible);
    let name = |e: &End| {
        let p = text(g.path(e.file));
        match &e.symbol {
            Some(s) => format!("{p}#{}", s.name),
            None => p,
        }
    };
    if a.file == b.file {
        let same = match (&a.symbol, &b.symbol) {
            (None, None) => true,
            (Some(x), Some(y)) => x.id == y.id,
            _ => {
                return Err(Fail::usage(
                    "both ends are in one file: name a symbol on both ends or on neither",
                ));
            }
        };
        if same {
            return Err(Fail::usage("both ends are the same node"));
        }
        // One file: a direct edge between the two nodes, either way.
        let id = |e: &End| e.symbol.as_ref().map_or(g.id(e.file), |s| s.id);
        let linked = |x: &End, y: &End| -> Result<Option<Confidence>, Fail> {
            Ok(idx
                .store
                .edges_from(id(x))
                .map_err(|e| Fail::failed(e.to_string()))?
                .iter()
                .filter(|e| e.dst == id(y) && f.accepts(e.kind, e.confidence))
                .map(|e| e.confidence)
                .max())
        };
        let (direction, ends, link) = if let Some(c) = linked(&a, &b)? {
            ("from_to", vec![name(&a), name(&b)], Some(c))
        } else if let Some(c) = linked(&b, &a)? {
            ("to_from", vec![name(&b), name(&a)], Some(c))
        } else {
            ("none", vec![], None)
        };
        let one = link.map(confidence_name);
        return Ok(json!({
            "direction": direction,
            "include_possible": possible,
            "grain": "symbol",
            "paths": if ends.is_empty() { vec![] } else { vec![ends] },
            "links": if one.is_some() { vec![vec![one.clone()]] } else { vec![] },
            "weakest": if one.is_some() { vec![one] } else { vec![] },
        }));
    }
    let mut scratch = Scratch::new();
    let mut direction = "from_to";
    let mut found = paths_between(&g, a.file, b.file, &f, max, &mut scratch);
    if found.is_empty() {
        found = paths_between(&g, b.file, a.file, &f, max, &mut scratch);
        direction = if found.is_empty() { "none" } else { "to_from" };
    }
    // Each step is an edge in the direction found.
    let links: Vec<Vec<Confidence>> = found
        .iter()
        .map(|p| {
            p.windows(2)
                .map(|w| step_confidence(&g, &f, w[0], w[1]))
                .collect()
        })
        .collect();
    Ok(json!({
        "direction": direction,
        "include_possible": possible,
        "grain": "file",
        "paths": found
            .iter()
            .map(|p| p.iter().map(|&n| text(g.path(n))).collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        "links": links
            .iter()
            .map(|l| l.iter().map(|&c| confidence_name(c)).collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        "weakest": links
            .iter()
            .map(|l| l.iter().copied().min().map(confidence_name))
            .collect::<Vec<_>>(),
    }))
}

fn cycles(idx: &Index, modules: bool) -> Result<Value, Fail> {
    let g = graph(idx)?;
    let f = filter(false);
    let found = if modules {
        module_cycles(&g, &f)
    } else {
        let comps = atlas_graph::query::scc::components(&g, &f);
        file_cycles(&g, &comps)
    };
    let list: Vec<Value> = found
        .iter()
        .map(|c| {
            let mut members: Vec<&[u8]> = c.members.iter().map(|&n| g.path(n)).collect();
            members.sort();
            json!({
                "size": c.size(),
                "members": members.iter().map(|p| text(p)).collect::<Vec<_>>(),
                "loop": c.loop_path.iter().map(|&n| text(g.path(n))).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({ "cycles": list }))
}

fn level(v: f64) -> Option<&'static str> {
    match v as u8 {
        2 => Some("unused"),
        1 => Some("possibly_unused"),
        _ => None,
    }
}

fn unused(idx: &Index, symbols: bool, possible: bool) -> Result<Value, Fail> {
    let db = |e: atlas_core::AtlasError| Fail::failed(e.to_string());
    let loc: HashMap<NodeId, f64> = idx
        .store
        .metrics(MetricKey::Loc)
        .map_err(db)?
        .into_iter()
        .collect();
    // The `Unused` metric is on files and symbols only: anything that is not
    // a file is a symbol, counted without looking its row up.
    let mut files_ids = std::collections::HashSet::new();
    idx.store
        .for_each_node(&[NodeKind::File], |n| {
            files_ids.insert(n.id);
        })
        .map_err(db)?;
    let mut files: Vec<(Vec<u8>, &str, u64)> = Vec::new();
    let mut syms: Vec<(Vec<u8>, String, u32, &str)> = Vec::new();
    let (mut unused_count, mut possible_count) = (0u64, 0u64);
    for (id, v) in idx.store.metrics(MetricKey::Unused).map_err(db)? {
        let Some(l) = level(v) else { continue };
        let is_file = files_ids.contains(&id);
        if !is_file {
            if l == "unused" {
                unused_count += 1;
            } else {
                possible_count += 1;
            }
        }
        if l == "possibly_unused" && !possible {
            continue;
        }
        if !symbols && !is_file {
            continue;
        }
        let Some(n) = idx.store.node(id).map_err(db)? else {
            continue;
        };
        match n.kind {
            NodeKind::File => files.push((
                n.path.as_bytes().to_vec(),
                l,
                loc.get(&id).copied().unwrap_or(0.0) as u64,
            )),
            NodeKind::Symbol if symbols => {
                syms.push((n.path.as_bytes().to_vec(), n.name, n.start_line, l));
            }
            _ => {}
        }
    }
    files.sort();
    syms.sort();
    let mut out = json!({
        "provisional": true,
        "note": PROVISIONAL_NOTE,
        "files": files
            .iter()
            .map(|(p, l, n)| json!({ "path": text(p), "level": l, "lines": n }))
            .collect::<Vec<_>>(),
        "unused_symbols": unused_count,
        "possibly_unused_symbols": possible_count,
    });
    // Symbols the index could not store (id collision) are not counted above.
    let not_stored = crate::index::symbols_not_stored(&idx.store).unwrap_or(0);
    if not_stored > 0 {
        out["symbols_not_stored"] = json!(not_stored);
        out["capped"] = json!(true);
        out["capped_note"] = json!(format!(
            "{not_stored} symbols were found but not stored (more than 65,535 with one name and kind in one file share an id), so the symbol counts are lower bounds"
        ));
    }
    // Without `--symbols` the list is left out rather than empty, so it
    // cannot be read as "no unused symbols" (#481).
    if symbols {
        out["symbols"] = syms
            .iter()
            .map(|(p, name, line, l)| {
                json!({
                    "path": text(p), "name": name, "line": line, "level": l
                })
            })
            .collect();
    }
    Ok(out)
}

fn landmarks(idx: &Index) -> Result<Value, Fail> {
    let db = |e: atlas_core::AtlasError| Fail::failed(e.to_string());
    let reach: HashMap<NodeId, f64> = idx
        .store
        .metrics(MetricKey::Reach)
        .map_err(db)?
        .into_iter()
        .collect();
    let mut out = Vec::new();
    for id in measure::stored_landmarks(&idx.store).map_err(db)? {
        if let Some(n) = idx.store.node(id).map_err(db)? {
            out.push(json!({
                "path": text(n.path.as_bytes()),
                "reach": reach.get(&id).copied().unwrap_or(0.0) as u64,
            }));
        }
    }
    Ok(json!({ "landmarks": out }))
}
