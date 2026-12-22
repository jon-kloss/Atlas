//! `atlas doctor`: one report of what Atlas can see on this machine (SDD 18.7):
//! graphics adapters, index health, grammar versions, editors and the window
//! layout. A section that cannot be filled says "not available: <reason>".
//! The output goes into bug reports: no user name, no host name, and the home
//! folder is shown as `~`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use atlas_graph::location::{cache_root_from_env, index_path, repo_dir};
use atlas_graph::schema::{SCHEMA_VERSION, meta_key};
use atlas_graph::session::{IndexState, Session};
use serde_json::{Value, json};

use crate::cli::DoctorArgs;
use crate::output::{clean, clean_path};

/// The file the app writes in the cache root with its layout decision.
pub const LAYOUT_FILE: &str = "layout.json";

/// One section of the report.
pub struct Section {
    pub json: Value,
    pub lines: Vec<String>,
}

impl Section {
    fn unavailable(reason: &str) -> Self {
        let reason = redact(&clean(reason));
        Section {
            json: json!({ "available": false, "reason": reason }),
            lines: vec![format!("not available: {reason}")],
        }
    }
}

/// Shows the home folder as `~` in any text.
fn redact(text: &str) -> String {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .map(|h| h.trim_end_matches(['/', '\\']).to_owned())
        .filter(|h| h.len() > 1);
    match home {
        Some(h) => text.replace(&h, "~"),
        None => text.to_owned(),
    }
}

fn tidy(p: &Path) -> String {
    redact(&clean_path(p))
}

// ---- 1. GPU -------------------------------------------------------------

#[cfg(feature = "gpu")]
fn gpu() -> Section {
    let found = std::panic::catch_unwind(atlas_render::adapters::describe_adapters);
    let adapters = match found {
        Ok(a) => a,
        Err(_) => return Section::unavailable("listing adapters failed"),
    };
    if adapters.is_empty() {
        return Section {
            json: json!({
                "available": true,
                "adapters": [],
                "low_power": true,
                "note": LOW_POWER_NOTE,
            }),
            lines: vec![
                "no graphics adapter found".into(),
                format!("low-power mode: on ({LOW_POWER_NOTE})"),
            ],
        };
    }
    let mut lines = Vec::new();
    let mut list = Vec::new();
    for a in &adapters {
        let driver = if a.driver.is_empty() {
            "driver unknown".to_owned()
        } else {
            a.driver.clone()
        };
        lines.push(format!(
            "{} ({}, {}, {}){}",
            clean(&a.name),
            a.backend,
            a.device_type,
            clean(&driver),
            if a.weak { " [weak]" } else { "" }
        ));
        list.push(json!({
            "name": clean(&a.name),
            "backend": a.backend,
            "device_type": a.device_type,
            "driver": clean(&a.driver),
            "weak": a.weak,
        }));
    }
    // Atlas picks the best adapter; low-power mode follows when all are weak.
    let low_power = adapters.iter().all(|a| a.weak);
    lines.push(format!(
        "low-power mode would be on: {}",
        if low_power {
            "yes (every adapter is weak)"
        } else {
            "no"
        }
    ));
    Section {
        json: json!({ "available": true, "adapters": list, "low_power": low_power }),
        lines,
    }
}

#[cfg(not(feature = "gpu"))]
fn gpu() -> Section {
    Section::unavailable("this build of atlas has no graphics adapter listing (feature gpu)")
}

#[cfg(feature = "gpu")]
const LOW_POWER_NOTE: &str = "2D, no bloom, 30 frames per second, with a notice (SDD 17.3)";

// ---- 2. Index -----------------------------------------------------------

fn bytes_text(b: u64) -> String {
    format!("{b} bytes")
}

fn index(path: &Path, cache: Option<&Path>) -> Section {
    let root = match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => match std::fs::canonicalize(path) {
            Ok(r) => r,
            Err(e) => return Section::unavailable(&format!("{}: {e}", clean_path(path))),
        },
        Ok(_) => return Section::unavailable(&format!("{} is not a folder", clean_path(path))),
        Err(e) => return Section::unavailable(&format!("{}: {e}", clean_path(path))),
    };
    let cache = match cache
        .map(Path::to_path_buf)
        .map(Ok)
        .unwrap_or_else(cache_root_from_env)
    {
        Ok(c) => c,
        Err(e) => return Section::unavailable(&e.to_string()),
    };
    let dir = repo_dir(&cache, &root);
    let file = index_path(&dir);
    let shown = tidy(&dir);
    if !dir.is_dir() {
        return Section {
            json: json!({
                "available": true, "state": "missing", "cache_folder": shown,
                "note": "this folder has not been indexed",
            }),
            lines: vec![
                format!("cache folder: {shown}"),
                "state: missing (this folder has not been indexed)".into(),
            ],
        };
    }
    let (index_state, current_store, writer_active) = match Session::inspect(&dir) {
        Ok(s) => s,
        Err(e) => return Section::unavailable(&format!("opening the index: {e}")),
    };
    let (state, detail): (&str, Option<String>) = match &index_state {
        IndexState::Current => ("current", None),
        IndexState::Missing => ("missing", None),
        IndexState::WrongVersion { found } => (
            "wrong-version",
            Some(match found {
                Some(v) => format!("schema version {v}, this Atlas reads {SCHEMA_VERSION}"),
                None => format!("no schema version, this Atlas reads {SCHEMA_VERSION}"),
            }),
        ),
        IndexState::Damaged(m) => ("damaged", Some(redact(&clean(m)))),
    };
    let mut j = json!({
        "available": true,
        "state": state,
        "writer_active": writer_active,
        "cache_folder": shown,
    });
    let mut lines = vec![format!("cache folder: {shown}")];
    let mut head = format!("state: {state}");
    if let Some(d) = &detail {
        head.push_str(&format!(" ({d})"));
        j["detail"] = json!(d);
    }
    if writer_active {
        head.push_str("; another Atlas process is writing it");
    }
    lines.push(head);

    let size = std::fs::metadata(&file).map_or(0, |m| m.len());
    j["index_bytes"] = json!(size);
    if size > 0 {
        lines.push(format!("size on disk: {}", bytes_text(size)));
    }
    if let Some(store) = current_store.as_ref() {
        let read = |key: &str| store.meta(key).ok().flatten();
        let schema = read(meta_key::SCHEMA_VERSION);
        let written_by = read(meta_key::ATLAS_VERSION);
        let commit = read(meta_key::LAST_INDEXED_COMMIT);
        j["schema_version"] = json!(schema);
        j["written_by"] = json!(written_by);
        j["last_indexed_commit"] = json!(commit);
        lines.push(format!(
            "schema version: {}",
            schema.as_deref().unwrap_or("none")
        ));
        lines.push(format!(
            "written by Atlas: {}",
            written_by.as_deref().map_or("unknown".into(), clean)
        ));
        lines.push(format!(
            "last indexed commit: {}",
            commit.as_deref().map_or("none".into(), clean)
        ));
        if index_state == IndexState::Current {
            match store.counts() {
                Ok(c) => {
                    j["files"] = json!(c.files);
                    j["symbols"] = json!(c.symbols);
                    j["nodes"] = json!(c.nodes);
                    lines.push(format!(
                        "files: {}, symbols: {}, nodes: {}",
                        c.files, c.symbols, c.nodes
                    ));
                }
                Err(e) => lines.push(format!("counts: not available: {}", clean(&e.to_string()))),
            }
            match store.metrics(atlas_core::MetricKey::Bytes) {
                Ok(v) => {
                    let source: u64 = v.iter().map(|(_, b)| *b as u64).sum();
                    j["source_bytes"] = json!(source);
                    let cache = crate::index::parse_cache_bytes(store).min(size);
                    let without = size - cache;
                    j["parse_cache_bytes"] = json!(cache);
                    j["index_bytes_without_parse_cache"] = json!(without);
                    lines.push(format!(
                        "index size: {} without the parse cache, parse cache {} (decision 0041: the cache does not count)",
                        bytes_text(without),
                        bytes_text(cache)
                    ));
                    if source > 0 {
                        let share = without as f64 / source as f64 * 100.0;
                        let all = size as f64 / source as f64 * 100.0;
                        j["index_share_of_source_percent"] = json!((share * 10.0).round() / 10.0);
                        j["index_share_with_parse_cache_percent"] =
                            json!((all * 10.0).round() / 10.0);
                        let budget = if source >= BUDGET_FROM_SOURCE {
                            format!(
                                "SDD 19 budget: 15% from {} of source",
                                bytes_text(BUDGET_FROM_SOURCE)
                            )
                        } else {
                            format!(
                                "under {} of source the budget is {} of index",
                                bytes_text(BUDGET_FROM_SOURCE),
                                bytes_text(BUDGET_SMALL_CEILING)
                            )
                        };
                        let ok = if source >= BUDGET_FROM_SOURCE {
                            share <= 15.0
                        } else {
                            without <= BUDGET_SMALL_CEILING
                        };
                        j["within_budget"] = json!(ok);
                        lines.push(format!(
                            "source bytes: {source}; index without the parse cache is {share:.1}% of the source ({budget}; {}); with it {all:.1}%",
                            if ok { "within" } else { "over" }
                        ));
                    }
                }
                Err(e) => lines.push(format!(
                    "source size: not available: {}",
                    clean(&e.to_string())
                )),
            }
            match store.parse_problems() {
                Ok(p) => {
                    // Not the same as `atlas index`'s "with syntax errors":
                    // a problem is any file not parsed cleanly (SDD 17.3).
                    let mut by: std::collections::BTreeMap<&'static str, u64> = Default::default();
                    for row in &p {
                        *by.entry(problem_label(row.problem)).or_default() += 1;
                    }
                    j["parse_problems"] = json!(p.len());
                    j["parse_problems_by_kind"] = json!(by);
                    j["files_with_syntax_errors"] =
                        json!(by.get("syntax errors").copied().unwrap_or(0));
                    let detail = by
                        .iter()
                        .map(|(k, n)| format!("{k} {n}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    lines.push(format!(
                        "files with parse problems (any kind, not only syntax errors): {}{}",
                        p.len(),
                        if detail.is_empty() {
                            String::new()
                        } else {
                            format!(" ({detail})")
                        }
                    ));
                }
                Err(e) => lines.push(format!(
                    "parse problems: not available: {}",
                    clean(&e.to_string())
                )),
            }
        }
    }
    Section { json: j, lines }
}

/// SDD 19 and decision 0041: the 15% applies from 100 MB of source; below
/// that the index has a 100 MB ceiling.
const BUDGET_FROM_SOURCE: u64 = 100_000_000;
const BUDGET_SMALL_CEILING: u64 = 100_000_000;

fn problem_label(k: atlas_core::ProblemKind) -> &'static str {
    use atlas_core::ProblemKind::*;
    match k {
        SyntaxErrors => "syntax errors",
        TimedOut => "timed out",
        TooDeep => "too deep",
        Unreadable => "unreadable",
        TooLarge => "too large",
        NoGrammar => "no grammar",
    }
}

// ---- 3. Grammars --------------------------------------------------------

/// Languages with a compiled-in grammar, and the crate each comes from.
const LANGUAGES: &[(atlas_core::Lang, &str, &str)] = &[
    (
        atlas_core::Lang::TypeScript,
        "TypeScript",
        "tree-sitter-typescript",
    ),
    (atlas_core::Lang::Tsx, "TSX", "tree-sitter-typescript"),
    (
        atlas_core::Lang::JavaScript,
        "JavaScript",
        "tree-sitter-javascript",
    ),
    (atlas_core::Lang::Python, "Python", "tree-sitter-python"),
    (atlas_core::Lang::Rust, "Rust", "tree-sitter-rust"),
    (atlas_core::Lang::C, "C", "tree-sitter-c"),
];

fn crate_version(name: &str) -> Option<&'static str> {
    atlas_parse::GRAMMAR_VERSIONS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| *v)
}

fn grammars() -> Section {
    let mut list = Vec::new();
    let mut lines = Vec::new();
    let engine = crate_version("tree-sitter").unwrap_or("unknown");
    lines.push(format!("tree-sitter {engine}"));
    for (lang, label, krate) in LANGUAGES {
        let version = crate_version(krate).unwrap_or("unknown");
        let abi = atlas_parse::language(*lang).map(|l| l.abi_version());
        lines.push(format!(
            "{label}: {krate} {version}, ABI {}",
            abi.map_or("unknown".into(), |a| a.to_string())
        ));
        list.push(json!({
            "language": label, "crate": krate, "version": version, "abi": abi,
        }));
    }
    Section {
        json: json!({ "available": true, "tree_sitter": engine, "grammars": list }),
        lines,
    }
}

// ---- 4. Editors ---------------------------------------------------------

/// How an editor was found, from its detection rule.
fn detect_editor(
    rule: &atlas_bridge::Detect,
    path_var: Option<&std::ffi::OsStr>,
) -> (&'static str, String) {
    use atlas_bridge::Detect;
    match rule {
        Detect::OnPath(name) => {
            let found = path_var.is_some_and(|p| {
                std::env::split_paths(p).any(|d| {
                    [name.clone(), format!("{name}.exe"), format!("{name}.cmd")]
                        .iter()
                        .any(|f| crate::open::is_executable(&d.join(f)))
                })
            });
            (
                if found { "found" } else { "not found" },
                format!("`{}` on PATH", clean(name)),
            )
        }
        Detect::MacApp(name) => {
            let app = format!("{}.app", name.trim_end_matches(".app"));
            let mut places = vec![PathBuf::from("/Applications").join(&app)];
            if let Some(h) = std::env::var_os("HOME") {
                places.push(PathBuf::from(h).join("Applications").join(&app));
            }
            let found = cfg!(target_os = "macos") && places.iter().any(|p| p.is_dir());
            (
                if found { "found" } else { "not found" },
                format!("app {}", clean(&app)),
            )
        }
        Detect::UrlScheme(s) => (
            "unknown",
            format!(
                "URL scheme {}:// (cannot be checked from the terminal)",
                clean(s)
            ),
        ),
    }
}

fn editors() -> Section {
    let path_var = std::env::var_os("PATH");
    let mut list = Vec::new();
    let mut lines = Vec::new();
    for row in atlas_bridge::builtin_rows() {
        let (result, how) = match &row.detect {
            Some(rule) => detect_editor(rule, path_var.as_deref()),
            None => ("unknown", "no detection rule".to_owned()),
        };
        let status = format!("{:?}", row.status).to_ascii_lowercase();
        lines.push(format!(
            "{} ({}): {result} [{how}; row {status}]",
            row.name, row.id
        ));
        list.push(json!({
            "id": row.id, "name": row.name, "detected": result,
            "rule": how, "row_status": status,
        }));
    }
    Section {
        json: json!({ "available": true, "editors": list }),
        lines,
    }
}

// ---- 5. Layout ----------------------------------------------------------

fn layout(cache: Option<&Path>) -> Section {
    let cache = match cache
        .map(Path::to_path_buf)
        .map(Ok)
        .unwrap_or_else(cache_root_from_env)
    {
        Ok(c) => c,
        Err(e) => return Section::unavailable(&e.to_string()),
    };
    layout_from(&cache.join(LAYOUT_FILE))
}

pub fn layout_from(file: &Path) -> Section {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Section::unavailable("the app has not run on this machine");
        }
        Err(e) => return Section::unavailable(&format!("{}: {e}", tidy(file))),
    };
    let v: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return Section::unavailable(&format!("{} is not valid: {e}", tidy(file))),
    };
    let get = |k: &str| v.get(k).and_then(Value::as_str).map(clean);
    let Some(mode) = get("layout") else {
        return Section::unavailable(&format!("{} has no layout", tidy(file)));
    };
    let reason = get("reason").unwrap_or_else(|| "unknown".into());
    let detail = get("detail").unwrap_or_default();
    let mut line = format!("{mode} (reason: {reason}");
    if !detail.is_empty() {
        line.push_str(&format!(": {detail}"));
    }
    line.push(')');
    let mut lines = vec![line];
    if let Some(by) = get("atlas_version") {
        lines.push(format!("decided by Atlas {by} at its last start"));
    }
    Section {
        json: json!({
            "available": true, "layout": mode, "reason": reason, "detail": detail,
            "atlas_version": get("atlas_version"),
        }),
        lines,
    }
}

fn framework_adapters(path: &Path) -> Section {
    // Resolve the user-selected root just as the index does. The loader
    // still opens each project-supplied child without following links.
    let Ok(root) = path.canonicalize() else {
        return Section::unavailable("cannot resolve repository root");
    };
    let catalogue = atlas_adapt::builtin_catalogue().with_project(&root);
    let warnings = catalogue.project_http_warnings();
    let mut lines = Vec::new();
    let mut enabled = Vec::new();
    let mut diagnostics = Vec::new();
    let origin = |source| match source {
        atlas_adapt::Origin::BuiltIn => "built-in",
        atlas_adapt::Origin::Project => "project",
    };
    for adapter in catalogue.adapters {
        let source = origin(adapter.origin);
        let file = adapter.manifest.escape_default().to_string();
        lines.push(format!("{source} {file} enabled"));
        enabled.push(json!({ "origin": source, "file": file }));
    }
    if enabled.is_empty() {
        lines.push("no enabled adapters".into());
    }
    for issue in catalogue.diagnostics.into_iter().chain(warnings) {
        let source = origin(issue.origin);
        lines.push(format!("{source} {}: {}", issue.file, issue.message));
        diagnostics.push(json!({
            "origin": source, "file": issue.file, "message": issue.message,
        }));
    }
    Section {
        json: json!({ "available": true, "enabled": enabled, "diagnostics": diagnostics }),
        lines,
    }
}

// ---- the report ---------------------------------------------------------

pub fn run(args: &DoctorArgs) -> ExitCode {
    let path = args.path.clone().unwrap_or_else(|| PathBuf::from("."));
    let cache = args.cache_dir.as_deref();
    let sections = [
        ("gpu", gpu()),
        ("index", index(&path, cache)),
        ("grammars", grammars()),
        ("editors", editors()),
        ("layout", layout(cache)),
        ("framework_adapters", framework_adapters(&path)),
    ];
    let mut out = String::new();
    if args.json {
        let mut obj = serde_json::Map::new();
        obj.insert("atlas_version".into(), json!(atlas_core::VERSION));
        obj.insert("os".into(), json!(std::env::consts::OS));
        for (name, s) in sections {
            obj.insert(name.into(), s.json);
        }
        out.push_str(&Value::Object(obj).to_string());
        out.push('\n');
    } else {
        out.push_str(&format!(
            "atlas doctor (Atlas {}, {})\n",
            atlas_core::VERSION,
            std::env::consts::OS
        ));
        let titles = [
            "Graphics",
            "Index",
            "Grammars",
            "Editors",
            "Window layout",
            "Framework adapters",
        ];
        for ((_, s), title) in sections.iter().zip(titles) {
            out.push_str(&format!("\n{title}\n"));
            for l in &s.lines {
                out.push_str(&format!("  {l}\n"));
            }
        }
    }
    // A closed pipe (`| head`) is not an error worth a panic.
    let _ = std::io::stdout().write_all(out.as_bytes());
    ExitCode::SUCCESS
}
