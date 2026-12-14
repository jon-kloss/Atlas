//! `accuracy`: compare the import and call edges Atlas stored for a
//! repository with a SCIP index of the same commit (SDD 18.3; the M2 gate
//! measurement, SDD 23.1, 23.3). Precision and recall per language for
//! edges marked Resolved or better against the tier 1 targets, the same at
//! Likely or better and at any confidence for information, the "not
//! comparable" buckets and the mapping rate.
//!
//! The rules (ground truth, population, refusals) are in
//! `atlas_resolve::scip`. This suite loads the inputs: the index file, the
//! store (`--store`, or a fresh cold index of `--repo`, with links, in a temporary
//! folder), the file text and each file's import lines (re-extracted with
//! atlas-parse). Exit code 0 whenever the run completes, whatever the
//! ratios (decision 0011); an error for an unreadable index, a root
//! mismatch, a stale index or a mapping rate under the floor.
//!
//! The report holds no absolute path (only the repository folder's name)
//! and no timing, so two runs on the same inputs differ only in the start
//! time. Timings and peak memory go to standard output.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use anyhow::{Context as _, Result, anyhow, bail};
use atlas_core::{EdgeKind, NodeKind};
use atlas_graph::Store;
use atlas_index::{IndexOptions, LinkOptions, index_cold, index_links};
use atlas_parse::{Queries, ThreadCtx, extract_file};
use atlas_resolve::scip::{
    self, AtlasEdge, AtlasFile, AtlasRepo, AtlasSymbol, Comparison, LEVELS, LangGroup, ScipIndex,
    ScipMap, check_mapping, check_names, check_root, check_stale, compare, derive, import_spans,
    map_index,
};
use serde_json::{Value, json};

use crate::{Budget, Comparison as Cmp, Context, Measurement, Report, Suite};

pub struct Accuracy;

/// Tier 1 targets of SDD 18.3, for edges marked Resolved or better.
pub const IMPORTS_PRECISION: f64 = 0.99;
pub const IMPORTS_RECALL: f64 = 0.99;
pub const CALLS_PRECISION: f64 = 0.90;
pub const CALLS_RECALL: f64 = 0.80;

const SOURCE: &str = "SDD 18.3";

fn target(kind: EdgeKind, precision: bool) -> f64 {
    match (kind, precision) {
        (EdgeKind::Imports, true) => IMPORTS_PRECISION,
        (EdgeKind::Imports, false) => IMPORTS_RECALL,
        (_, true) => CALLS_PRECISION,
        (_, false) => CALLS_RECALL,
    }
}

fn kind_label(k: EdgeKind) -> &'static str {
    if k == EdgeKind::Imports {
        "imports"
    } else {
        "calls"
    }
}

/// The repository folder's own name: the only part of a path a report
/// holds.
fn repo_name(repo: &Path) -> String {
    std::fs::canonicalize(repo)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "repository".to_string())
}

/// A report file variant from the repository name and language: lower case,
/// other characters as `-`, at most 32 characters (the report name rule).
pub fn variant_name(repo: &str, lang: Option<&str>) -> String {
    let full = match lang {
        Some(l) => format!("{repo}-{l}"),
        None => repo.to_string(),
    };
    let mut v: String = full
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '-'
            }
        })
        .collect();
    v.truncate(32);
    let v = v.trim_matches('-').to_string();
    if v.is_empty() {
        "repository".to_string()
    } else {
        v
    }
}

/// HEAD of `repo` when `repo` is the top of its own git repository; a
/// folder inside another repository has no commit of its own.
fn git_head(repo: &Path) -> Option<String> {
    let top = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let top = PathBuf::from(String::from_utf8(top.stdout).ok()?.trim());
    if std::fs::canonicalize(&top).ok()? != std::fs::canonicalize(repo).ok()? {
        return None;
    }
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (s.len() == 40).then_some(s)
}

/// Peak resident memory of this process in bytes (Linux only).
fn peak_rss() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

fn lang_filter(o: &crate::Options) -> Result<Option<LangGroup>> {
    match o.lang.as_deref() {
        None => Ok(None),
        Some(s) => LangGroup::parse(s)
            .map(Some)
            .ok_or_else(|| anyhow!("--lang must be rust, python or typescript, got {s:?}")),
    }
}

/// Files and symbols of the store.
pub fn load_repo(store: &Store) -> Result<AtlasRepo> {
    let mut files: Vec<AtlasFile> = Vec::new();
    let mut syms: HashMap<atlas_core::NodeId, Vec<AtlasSymbol>> = HashMap::new();
    store
        .for_each_node(&[NodeKind::File, NodeKind::Symbol], |n| match n.kind {
            NodeKind::File => files.push(AtlasFile {
                id: n.id,
                path: String::from_utf8_lossy(n.path.as_bytes()).into_owned(),
                lang: n.lang,
                symbols: Vec::new(),
                import_spans: None,
                skip: false,
            }),
            _ => {
                if let Some(f) = n.file {
                    syms.entry(f).or_default().push(AtlasSymbol {
                        id: n.id,
                        kind: n.subkind.symbol_kind(n.kind),
                        // Stored names are qualified (`Shape::area`).
                        name: n.lang.short_name(&n.name).to_string(),
                        start_line: n.start_line,
                        end_line: n.end_line,
                    });
                }
            }
        })
        .map_err(|e| anyhow!("cannot read the store: {e}"))?;
    for f in &mut files {
        if let Some(mut s) = syms.remove(&f.id) {
            s.sort_by_key(|s| (s.start_line, s.end_line, s.id));
            f.symbols = s;
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path).then(a.id.cmp(&b.id)));
    Ok(AtlasRepo { files })
}

/// BLAKE3 and size of a file, read in pieces.
fn file_hash(path: &Path) -> Result<(String, u64)> {
    let mut f = std::fs::File::open(path).context("cannot read the SCIP index")?;
    let mut h = blake3::Hasher::new();
    let n = std::io::copy(&mut f, &mut h).context("cannot read the SCIP index")?;
    Ok((h.finalize().to_hex().to_string(), n))
}

/// Import and call edges of the store, each with the line of its first site.
pub fn load_edges(store: &Store) -> Result<Vec<AtlasEdge>> {
    let mut lines: HashMap<(atlas_core::NodeId, atlas_core::NodeId, EdgeKind), u32> =
        HashMap::new();
    store
        .for_each_site(|s| {
            if matches!(s.kind, EdgeKind::Imports | EdgeKind::Calls) {
                let l = lines.entry((s.src, s.dst, s.kind)).or_insert(s.line);
                *l = (*l).min(s.line);
            }
        })
        .map_err(|e| anyhow!("cannot read edge sites: {e}"))?;
    let mut out = Vec::new();
    store
        .for_each_edge(|e| {
            if matches!(e.kind, EdgeKind::Imports | EdgeKind::Calls) {
                out.push(AtlasEdge {
                    src: e.src,
                    dst: e.dst,
                    kind: e.kind,
                    confidence: e.confidence,
                    line: lines.get(&(e.src, e.dst, e.kind)).copied(),
                });
            }
        })
        .map_err(|e| anyhow!("cannot read edges: {e}"))?;
    Ok(out)
}

/// Reads the text of every file the index covers (in scope) and fills its
/// import spans from atlas-parse's import records. A language with no
/// import record in any of its files gets none (not extracted yet).
/// Returns the texts by path.
pub fn fill_imports(
    root: &Path,
    repo: &mut AtlasRepo,
    index: &ScipIndex,
    only: Option<LangGroup>,
) -> Result<HashMap<String, Vec<u8>>> {
    let docs: HashSet<&str> = index.docs.iter().map(|d| d.path.as_str()).collect();
    let queries = Queries::new().map_err(|e| anyhow!("cannot compile the queries: {e:?}"))?;
    let mut ctx = ThreadCtx::new(&queries);
    ctx.refs = true;
    let mut texts = HashMap::new();
    let mut has_imports: HashSet<LangGroup> = HashSet::new();
    for f in &mut repo.files {
        let Some(g) = f.group() else { continue };
        if only.is_some_and(|o| o != g) || !docs.contains(f.path.as_str()) {
            continue;
        }
        let path = root.join(&f.path);
        let Ok(bytes) = std::fs::read(&path) else {
            f.skip = true;
            continue;
        };
        let parsed = extract_file(&mut ctx, f.lang, &bytes);
        let o = &parsed.outcome;
        if !o.parsed || o.timed_out || o.too_deep {
            // Import lines unknown: leave the file out rather than score
            // its import references as calls.
            f.skip = true;
            continue;
        }
        let lines: Vec<u32> = parsed.refs.imports.iter().map(|i| i.line).collect();
        if !lines.is_empty() {
            has_imports.insert(g);
        }
        f.import_spans = Some(import_spans(&bytes, &lines));
        texts.insert(f.path.clone(), bytes);
    }
    for f in &mut repo.files {
        if f.group().is_some_and(|g| !has_imports.contains(&g)) {
            f.import_spans = None;
        }
    }
    Ok(texts)
}

fn ratio(v: Option<f64>) -> Value {
    match v {
        Some(r) => json!(r),
        None => json!("no edges"),
    }
}

fn mapping_params(map: &ScipMap, only: Option<LangGroup>) -> Value {
    let mut out = serde_json::Map::new();
    for (g, s) in &map.groups {
        if only.is_some_and(|o| o != *g) {
            continue;
        }
        let defs: serde_json::Map<String, Value> = s
            .definitions
            .iter()
            .map(|(k, (t, m))| (k.to_string(), json!({ "total": t, "mapped": m })))
            .collect();
        let without: serde_json::Map<String, Value> = s
            .atlas_without_definition
            .iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect();
        out.insert(
            g.label().to_string(),
            json!({
                "documents": s.docs,
                "documents_matched": s.docs_matched,
                "scip_definitions": defs,
                "atlas_symbols": s.atlas_symbols,
                "atlas_symbols_without_scip_definition": without,
            }),
        );
    }
    Value::Object(out)
}

fn score_params(c: &Comparison) -> Value {
    let mut out = serde_json::Map::new();
    for (&(g, kind), s) in &c.scores {
        let mut levels = serde_json::Map::new();
        for (i, (_, name)) in LEVELS.iter().enumerate() {
            levels.insert(
                name.to_string(),
                json!({
                    "atlas_edges": s.atlas[i],
                    "true_positives": s.tp[i],
                    "precision": ratio(s.precision(i)),
                    "recall": s.recall(i).map_or(json!("no truth"), |r| json!(r)),
                }),
            );
        }
        out.insert(
            format!("{}.{}", g.label(), kind_label(kind)),
            json!({
                "truth_edges": s.truth,
                "truth_not_comparable": s.truth_not_comparable,
                "atlas_not_comparable": s.atlas_not_comparable,
                "levels": levels,
            }),
        );
    }
    Value::Object(out)
}

fn measurements(c: &Comparison, map: &ScipMap, report: &mut Report) {
    for (g, s) in &map.groups {
        if !c.scores.keys().any(|(cg, _)| cg == g) {
            continue;
        }
        if s.docs > 0 {
            report.measurements.push(Measurement::new(
                &format!("{}.mapping.documents_matched_rate", g.label()),
                "ratio",
                s.docs_matched as f64 / s.docs as f64,
                None,
                None,
            ));
        }
        if let Some(r) = s.callable_rate() {
            report.measurements.push(Measurement::new(
                &format!("{}.mapping.callable_rate", g.label()),
                "ratio",
                r,
                None,
                None,
            ));
        }
    }
    for (&(g, kind), s) in &c.scores {
        let id = |m: &str| format!("{}.{}.{m}", g.label(), kind_label(kind));
        for (i, (_, level)) in LEVELS.iter().enumerate() {
            let budget = |precision: bool| {
                (i == 0).then(|| Budget {
                    limit: target(kind, precision),
                    comparison: Cmp::Ge,
                    source: SOURCE.to_string(),
                })
            };
            match s.precision(i) {
                Some(p) => report.measurements.push(Measurement::new(
                    &id(&format!("precision_{level}")),
                    "ratio",
                    p,
                    budget(true),
                    None,
                )),
                None => report.notes.push(format!(
                    "{}: precision_{level}: no edges",
                    id("").trim_end_matches('.')
                )),
            }
            match s.recall(i) {
                Some(r) => report.measurements.push(Measurement::new(
                    &id(&format!("recall_{level}")),
                    "ratio",
                    r,
                    budget(false),
                    None,
                )),
                None => report.notes.push(format!(
                    "{}: recall_{level}: no truth edges",
                    id("").trim_end_matches('.')
                )),
            }
        }
        for (name, v) in [
            ("truth_edges", s.truth),
            ("truth_not_comparable", s.truth_not_comparable),
            ("atlas_not_comparable", s.atlas_not_comparable),
        ] {
            report
                .measurements
                .push(Measurement::new(&id(name), "count", v as f64, None, None));
        }
    }
}

/// The miss list: the first `n` false positives and false negatives per
/// language and kind, sorted by path and line.
pub fn misses_text(c: &Comparison, n: usize, repo: &str, commit: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# Accuracy misses: {repo} at {commit}, edges at Resolved or better, first {n} of each"
    );
    let _ = writeln!(
        out,
        "# FP: Atlas edge not in the SCIP truth. FN: truth edge Atlas lacks (its Atlas confidence, if lower, in brackets)."
    );
    for ((g, kind), list) in &c.misses {
        let fp: Vec<_> = list.iter().filter(|m| m.false_positive).collect();
        let fneg: Vec<_> = list.iter().filter(|m| !m.false_positive).collect();
        let _ = writeln!(
            out,
            "\n## {} {}: {} false positives, {} false negatives",
            g.label(),
            kind_label(*kind),
            fp.len(),
            fneg.len()
        );
        for (tag, part) in [("FP", fp), ("FN", fneg)] {
            for m in part.into_iter().take(n) {
                let conf = m
                    .confidence
                    .map(|c| format!(" [{}]", format!("{c:?}").to_lowercase()))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "{tag} {}:{}  {} -> {}{conf}",
                    m.path, m.line, m.src, m.dst
                );
            }
        }
    }
    out
}

/// A cold index of `repo` with links, into a store in a temporary folder.
fn cold_store(repo: &Path, threads: usize) -> Result<(tempfile::TempDir, PathBuf)> {
    let dir = tempfile::tempdir().context("cannot create a temporary folder")?;
    let path = dir.path().join("index.sqlite");
    let mut store =
        Store::create(&path).map_err(|e| anyhow!("cannot create the index store: {e}"))?;
    // The resolve stage reads references from the parse cache, so they are
    // extracted, and the stage runs after the index like `atlas index --links`.
    // No SCIP file is given to it: the index under test must stand alone.
    let opts = IndexOptions {
        threads,
        refs: true,
        ..IndexOptions::new(repo)
    };
    let cancel = AtomicBool::new(false);
    index_cold(&opts, &mut store, &|_| {}, &cancel)
        .map_err(|e| anyhow!("cold index failed: {e}"))?;
    let lopts = LinkOptions {
        threads,
        ..LinkOptions::new()
    };
    index_links(&lopts, &mut store, &|_| {}, &cancel)
        .map_err(|e| anyhow!("resolve stage failed: {e}"))?;
    Ok((dir, path))
}

impl Suite for Accuracy {
    fn name(&self) -> &'static str {
        "accuracy"
    }

    fn file_variant(&self, ctx: &Context) -> Option<String> {
        let repo = ctx.options.repo.as_deref().map(repo_name)?;
        Some(variant_name(&repo, ctx.options.lang.as_deref()))
    }

    fn run(&self, ctx: &Context) -> Result<Report> {
        let o = &ctx.options;
        let Some(repo) = o.repo.as_deref() else {
            bail!("accuracy needs --repo <folder>");
        };
        if !repo.is_dir() {
            bail!("--repo is not a folder");
        }
        let Some(scip_path) = o.scip.as_deref() else {
            bail!("accuracy needs --scip <index file>");
        };
        let only = lang_filter(o)?;
        let started = Instant::now();

        let t = Instant::now();
        let limit = o.scip_max_bytes.unwrap_or(scip::DEFAULT_MAX_BYTES);
        let index = ScipIndex::read(scip_path, limit).map_err(|e| match e {
            scip::ReadError::TooLarge { .. } => anyhow!("{e} (raise it with --scip-max-bytes)"),
            e => anyhow!("{e}"),
        })?;
        let (scip_hash, scip_bytes) = file_hash(scip_path)?;
        let read_s = t.elapsed().as_secs_f64();

        let t = Instant::now();
        let (_tmp, store_path, store_source) = match &o.store {
            Some(p) => (None, p.clone(), "given"),
            None => {
                let (d, p) = cold_store(repo, o.threads)?;
                (Some(d), p, "cold index")
            }
        };
        let store = Store::open_read_only(&store_path)
            .map_err(|e| anyhow!("cannot open the store: {e}"))?;
        let mut atlas = load_repo(&store)?;
        let edges = load_edges(&store)?;
        drop(store);
        let store_s = t.elapsed().as_secs_f64();

        let t = Instant::now();
        let texts = fill_imports(repo, &mut atlas, &index, only)?;
        let map = map_index(&index, &atlas);
        check_root(&map, only).map_err(|e| anyhow!("{e}"))?;
        let names = check_names(&index, |di| {
            let d = &index.docs[di];
            if only.is_some_and(|g| LangGroup::of_path(&d.path) != Some(g)) {
                return None;
            }
            texts.get(&d.path).map(Vec::as_slice)
        });
        check_stale(names).map_err(|e| anyhow!("{e}"))?;
        check_mapping(&map, only).map_err(|e| anyhow!("{e}"))?;
        let truth = derive(&index, &map, &atlas, only);
        let cmp = compare(&atlas, &map, &truth, &edges);
        let compare_s = t.elapsed().as_secs_f64();

        let name = repo_name(repo);
        let commit = git_head(repo).unwrap_or_else(|| "unknown".to_string());
        let mut report = ctx.new_report(self.name());
        let imports_available: serde_json::Map<String, Value> = truth
            .iter()
            .map(|(g, t)| (g.label().to_string(), json!(t.imports_available)))
            .collect();
        report.params = json!({
            "repository": name,
            "repository_commit": commit,
            "scip_blake3": scip_hash,
            "scip_bytes": scip_bytes,
            "scip_tool": index.meta.tool_name,
            "scip_tool_version": index.meta.tool_version,
            "scip_documents": index.docs.len(),
            "scip_occurrences": index.occurrences(),
            "language": only.map_or("all", |g| g.label()),
            "store": store_source,
            "atlas_import_and_call_edges": edges.len(),
            "documents_unmatched": map.docs_unmatched.len(),
            "files_left_out": atlas.files.iter().filter(|f| f.skip).count(),
            "name_check": { "checked": names.checked, "matched": names.matched },
            "import_lines_available": imports_available,
            "mapping": mapping_params(&map, only),
            "scores": score_params(&cmp),
            "rules": "truth per open question Q6 default (a); population per Q8 default: both ends in the repository and mapped on both sides; targets for Resolved or better (SDD 18.3)",
        });
        measurements(&cmp, &map, &mut report);
        for g in truth.keys() {
            let none = cmp
                .scores
                .iter()
                .filter(|((sg, _), _)| sg == g)
                .all(|(_, s)| s.atlas[2] == 0 && s.atlas_not_comparable == 0);
            if none {
                report.notes.push(format!(
                    "no edges in store for {}: the store holds no import or call edges from its files, so its recall is 0 and precision has no edges",
                    g.label()
                ));
                println!("accuracy: no edges in store for {}: recall is 0", g.label());
            }
        }
        if let Some(r) = names.rate() {
            report.measurements.push(Measurement::new(
                "index.name_check_rate",
                "ratio",
                r,
                None,
                None,
            ));
        }
        for (g, s) in &map.groups {
            if only.is_none_or(|o| o == *g) {
                println!(
                    "accuracy: {}: {} of {} documents match a file, {} of {} function and method definitions map to a symbol",
                    g.label(),
                    s.docs_matched,
                    s.docs,
                    s.definitions.get("method").map_or(0, |d| d.1),
                    s.definitions.get("method").map_or(0, |d| d.0),
                );
            }
        }
        if !imports_available.values().all(|v| v == &json!(true)) {
            report.notes.push(
                "import truth is not available for a language whose files have no import records in Atlas yet; its imports are not scored".to_string(),
            );
        }

        if let Some(n) = o.misses {
            let out = o.out_dir.clone().unwrap_or_else(|| PathBuf::from("."));
            let variant = self.file_variant(ctx).unwrap_or_default();
            let path = out.join(format!(
                "{}-{}-{variant}-misses.txt",
                ctx.host_label,
                self.name()
            ));
            std::fs::write(&path, misses_text(&cmp, n, &name, &commit))
                .with_context(|| format!("cannot write {}", path.display()))?;
            println!("wrote {}", path.display());
        }

        let groups: Vec<&str> = truth.keys().map(|g| g.label()).collect();
        println!(
            "accuracy: read index {read_s:.2} s ({scip_bytes} bytes, {} documents), store {store_s:.2} s ({store_source}), compare {compare_s:.2} s, total {:.2} s, peak memory {} MB, languages {}",
            index.docs.len(),
            started.elapsed().as_secs_f64(),
            peak_rss().map_or("unknown".to_string(), |b| (b / (1 << 20)).to_string()),
            groups.join(",")
        );
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_names_follow_the_report_rule() {
        assert_eq!(variant_name("Django", None), "django");
        assert_eq!(variant_name("my repo.v2", Some("rust")), "my-repo-v2-rust");
        assert_eq!(variant_name("___", None), "repository");
        let long = variant_name(&"x".repeat(40), Some("python"));
        assert_eq!(long.len(), 32);
    }
}
