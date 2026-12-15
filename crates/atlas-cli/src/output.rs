//! Text for the terminal. Anything that came from the repository or the user's
//! path is untrusted: control characters are replaced before printing.

use std::io::{IsTerminal, Write};
use std::path::Path;

use atlas_index::{
    HistoryEvent, HistorySummary, IndexEvent, IndexSummary, LinkEvent, LinkPass, LinkSummary, Stage,
};
use serde_json::{Value, json};

/// Replace control characters (escape sequences, newlines) with `?`.
pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || is_format(c) {
                '?'
            } else {
                c
            }
        })
        .collect()
}

/// Bidi controls, zero-width characters and line separators.
fn is_format(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

pub fn clean_path(p: &Path) -> String {
    clean(&p.to_string_lossy())
}

fn stage_name(s: Stage) -> &'static str {
    match s {
        Stage::Walk => "walk",
        Stage::Write => "write",
        Stage::History => "history",
        Stage::Parse => "parse",
    }
}

/// Progress lines on stderr. In place only when stderr is a terminal.
pub struct Progress {
    quiet: bool,
    tty: bool,
    open_line: bool,
}

impl Progress {
    pub fn new(quiet: bool) -> Self {
        Progress {
            quiet,
            tty: std::io::stderr().is_terminal(),
            open_line: false,
        }
    }

    pub fn note(&mut self, msg: &str) {
        if self.quiet {
            return;
        }
        self.end_line();
        eprintln!("{}", clean(msg));
    }

    fn end_line(&mut self) {
        if self.open_line {
            eprintln!();
            self.open_line = false;
        }
    }

    pub fn history_event(&mut self, e: &HistoryEvent) {
        if self.quiet || !self.tty {
            return;
        }
        match e {
            HistoryEvent::Progress { commits } => {
                eprint!("\r\x1b[2Khistory: {commits} commits");
            }
            HistoryEvent::BlameProgress { done, total } => {
                eprint!("\r\x1b[2Kblame: {done} / {total} files");
            }
            HistoryEvent::Finished(_) | HistoryEvent::Failed(_) => {
                self.end_line();
                return;
            }
            HistoryEvent::Started => return,
        }
        let _ = std::io::stderr().flush();
        self.open_line = true;
    }

    pub fn event(&mut self, e: &IndexEvent) {
        if self.quiet {
            return;
        }
        match e {
            IndexEvent::StageStarted(s) => {
                self.end_line();
                if !self.tty {
                    eprintln!("{}: started", stage_name(*s));
                }
            }
            IndexEvent::Progress { stage, done, total } => {
                if self.tty {
                    let t = total.map_or(String::new(), |t| format!(" / {t}"));
                    eprint!("\r\x1b[2K{}: {done}{t}", stage_name(*stage));
                    let _ = std::io::stderr().flush();
                    self.open_line = true;
                }
            }
            IndexEvent::FilesReady { files, units } => {
                self.end_line();
                eprintln!("files ready: {files} files, {units} units");
            }
            IndexEvent::OrderReady { complete } => {
                self.end_line();
                eprintln!(
                    "history: {}",
                    if *complete { "complete" } else { "incomplete" }
                );
            }
            IndexEvent::SymbolsReady { files, symbols } => {
                if self.tty {
                    eprint!("\r\x1b[2Kparse: {files} files, {symbols} symbols");
                    let _ = std::io::stderr().flush();
                    self.open_line = true;
                }
            }
            IndexEvent::Finished(_) | IndexEvent::Failed(_) => self.end_line(),
            // Only a watching session sends these; the command does not watch.
            IndexEvent::Updating { .. } | IndexEvent::Changed(_) | IndexEvent::Updated => {}
        }
    }
}

impl Progress {
    pub fn link_event(&mut self, e: &LinkEvent) {
        if self.quiet {
            return;
        }
        match e {
            LinkEvent::Started { .. } => {
                self.end_line();
                if !self.tty {
                    eprintln!("links: started");
                }
            }
            LinkEvent::Progress { pass, done, total } => {
                if self.tty {
                    let name = match pass {
                        LinkPass::Read => "links read",
                        LinkPass::Resolve => "links resolve",
                    };
                    eprint!("\r\x1b[2K{name}: {done} / {total}");
                    let _ = std::io::stderr().flush();
                    self.open_line = true;
                }
            }
            LinkEvent::Finished(_) | LinkEvent::Failed(_) => self.end_line(),
        }
    }
}

/// What the command reports besides the pipeline's own summary.
pub struct Report<'a> {
    pub summary: &'a IndexSummary,
    /// The resolve stage's summary, with `--links`.
    /// With the bytes of each link table and index.
    pub links: Option<(&'a LinkSummary, &'a [(String, u64)])>,
    pub root: &'a Path,
    pub index: &'a Path,
    pub index_bytes: u64,
    /// Pages of the parse cache inside the index (decision 0041: reported
    /// apart, not counted toward the budget); `None` when not read.
    pub parse_cache_bytes: Option<u64>,
    /// Symbols found but not stored (id collision past 65,535 repeats).
    pub symbols_not_stored: Option<u64>,
    pub rebuilt: bool,
    pub rebuild_reason: Option<&'a str>,
    /// Set when `--history` ran.
    pub git_history: Option<&'a HistorySummary>,
}

fn history_json(h: &HistorySummary) -> Value {
    json!({
        "run": format!("{:?}", h.run),
        "commits": h.commits,
        "rows": h.rows,
        "authors": h.authors,
        "pairs": h.pairs,
        "blamed_files": h.blamed_files,
        "complete": h.complete,
        "oldest_time": h.oldest_time,
        "ms": { "walk": h.walk_ms, "write": h.write_ms, "blame": h.blame_ms },
    })
}

pub fn to_json(r: &Report) -> Value {
    let s = r.summary;
    let mut out = json!({
        "root": r.root.to_string_lossy(),
        "index": r.index.to_string_lossy(),
        "index_bytes": r.index_bytes,
        "parse_cache_bytes": r.parse_cache_bytes,
        "index_bytes_without_parse_cache": r
            .parse_cache_bytes
            .map(|c| r.index_bytes.saturating_sub(c)),
        "symbols_not_stored": r.symbols_not_stored,
        "rebuilt": r.rebuilt,
        "rebuild_reason": r.rebuild_reason,
        "files": s.files,
        "units": s.units,
        "modules": s.modules,
        "symbols": s.symbols,
        "files_parsed": s.files_parsed,
        "cache_hits": s.cache_hits,
        "cache_misses": s.cache_misses,
        "files_not_parsed": s.files_not_parsed,
        "files_with_errors": s.files_with_errors,
        "problem_files": s.problem_files,
        "read_errors": s.read_errors,
        "walk_errors": s.walk_errors,
        "config_problems": s.config_problems,
        "source_bytes": s.source_bytes,
        "added": s.added,
        "moved": s.moved,
        "removed": s.removed,
        "history": s.history,
        "history_error": s.history_error,
        "very_large": s.very_large,
        "threads": s.threads,
        "links": r.links.map(|(l, b)| links_json(l, b, s.source_bytes)),
        "ms": {
            "walk": s.walk_ms,
            "files_ready": s.files_ready_ms,
            "history": s.history_ms,
            "parse": s.parse_ms,
            "total": s.total_ms,
        },
    });
    if let (Some(h), Some(map)) = (r.git_history, out.as_object_mut()) {
        map.insert("git_history".into(), history_json(h));
    }
    out
}

fn links_json(l: &LinkSummary, bytes: &[(String, u64)], source_bytes: u64) -> Value {
    let total: u64 = bytes.iter().map(|(_, b)| b).sum();
    let table_bytes: serde_json::Map<String, Value> =
        bytes.iter().map(|(n, b)| (n.clone(), json!(b))).collect();
    let c = |i: usize| l.by_confidence[i];
    json!({
        "files": l.files,
        "files_resolved": l.files_resolved,
        "stale": l.stale,
        "unmatched": l.unmatched,
        "manifests": l.manifests,
        "table_bytes": table_bytes,
        "table_bytes_total": total,
        "table_bytes_pct_of_source": if source_bytes == 0 {
            0.0
        } else {
            total as f64 / source_bytes as f64 * 100.0
        },
        "files_written": l.files_written,
        "deleted_files": l.deleted_files,
        "references": l.references,
        "imports": l.imports,
        "edges": l.edges,
        "sites": l.sites,
        "ref_names": l.ref_names,
        "by_confidence": {
            "possible": c(0),
            "likely": c(1),
            "resolved": c(2),
            "exact": c(3),
        },
        "scip": l.scip.as_ref().map(|c| json!({
            "blake3": c.blake3,
            "tool": c.tool,
            "tool_version": c.tool_version,
            "documents": c.documents,
            "used": c.used,
            "empty": c.empty,
            "stale": c.stale,
            "unusable": c.unusable,
            "unmatched": c.unmatched,
            "exact_edges": c.exact_edges,
            "by_kind": {
                "imports": c.by_kind[0],
                "calls": c.by_kind[1],
                "uses_type": c.by_kind[2],
                "inherits": c.by_kind[3],
            },
            "not_stored": c.not_stored,
            "inherits_from_index": c.inherits_from_index,
            "ms": { "read": c.read_ms, "import": c.import_ms },
        })),
        "unresolved": l.unresolved,
        "resolved_or_better_pct": l.resolved_or_better_pct(),
        "cache_hits": l.cache_hits,
        "cache_misses": l.cache_misses,
        "threads": l.threads,
        "ms": {
            "read": l.read_ms,
            "resolve": l.resolve_ms,
            "write": l.write_ms,
            "total": l.total_ms,
        },
        "measure": l.measure.as_ref().map(|m| json!({
            "files": m.files,
            "cycles": m.cycles,
            "hubs": m.hubs,
            "unused_files": m.unused_files,
            "possibly_unused_files": m.possibly_unused_files,
            "unused_symbols": m.unused_symbols,
            "possibly_unused_symbols": m.possibly_unused_symbols,
            "threads": m.threads,
            "peak_kb": m.peak_kb,
            "ms": {
                "load": m.load_ms,
                "reach": m.reach_ms,
                "cycles": m.cycles_ms,
                "unused": m.unused_ms,
                "write": m.write_ms,
            },
        })),
    })
}

pub fn to_text(r: &Report) -> String {
    let s = r.summary;
    let mut o = String::new();
    if let Some(why) = r.rebuild_reason {
        o += &format!("rebuilt: {}\n", clean(why));
    }
    o += &format!("root:        {}\n", clean_path(r.root));
    o += &format!(
        "index:       {} ({} bytes)\n",
        clean_path(r.index),
        r.index_bytes
    );
    if let Some(c) = r.parse_cache_bytes {
        o += &format!(
            "index size:  {} bytes without the parse cache, parse cache {} bytes\n",
            r.index_bytes.saturating_sub(c),
            c
        );
    }
    o += &format!(
        "files:       {} ({} source bytes)\nunits:       {}\nmodules:     {}\nsymbols:     {}\n",
        s.files, s.source_bytes, s.units, s.modules, s.symbols
    );
    o += &format!(
        "parsed:      {} (not parsed {}, with syntax errors {}, unreadable {})\n",
        s.files_parsed, s.files_not_parsed, s.files_with_errors, s.read_errors
    );
    if let Some(n) = r.symbols_not_stored.filter(|&n| n > 0) {
        o += &format!(
            "symbols:     {n} found but not stored: more than 65,535 with one name and kind in one file share an id, so the stored counts are capped\n"
        );
    }
    o += &format!(
        "problems:    {} files with a parse problem of any kind (syntax errors {}, the rest not parsed cleanly)\n",
        s.problem_files, s.files_with_errors
    );
    o += &format!(
        "parse cache: {} hits, {} parsed again\n",
        s.cache_hits, s.cache_misses
    );
    o += &format!(
        "identity:    {} added, {} moved, {} removed\n",
        s.added, s.moved, s.removed
    );
    if s.walk_errors > 0 || s.config_problems > 0 {
        o += &format!(
            "problems:    {} walk, {} config\n",
            s.walk_errors, s.config_problems
        );
    }
    let hist = match (s.history, s.history_ms) {
        (Some(true), Some(ms)) => format!("{:.2}", ms / 1e3),
        (Some(false), Some(ms)) => format!("{:.2} (incomplete)", ms / 1e3),
        _ => "none".into(),
    };
    o += &format!(
        "seconds:     walk {:.2}, files ready {:.2}, history {}, parse {:.2}, total {:.2}\n",
        s.walk_ms / 1e3,
        s.files_ready_ms / 1e3,
        hist,
        s.parse_ms / 1e3,
        s.total_ms / 1e3
    );
    if let Some((l, _)) = r.links {
        o += &format!(
            "links:       {} edges, {} sites, {:.1}% resolved or better, {} unresolved, {} stale files ({:.2} s)\n",
            l.edges,
            l.sites,
            l.resolved_or_better_pct(),
            l.unresolved,
            l.stale,
            l.total_ms / 1e3
        );
        if let Some(c) = &l.scip {
            o += &format!(
                "scip:        {} of {} documents gave exact edges ({} exact {})\n",
                c.used,
                c.documents,
                c.exact_edges,
                if c.exact_edges == 1 { "edge" } else { "edges" }
            );
            for (n, what) in [
                (
                    c.empty,
                    "read but gave no exact edge (nothing in them matched a symbol)",
                ),
                (
                    c.stale,
                    "skipped because the file changed after the index was made",
                ),
                (c.unusable, "skipped because Atlas could not read the file"),
                (c.unmatched, "skipped because Atlas has no file for them"),
            ] {
                if n > 0 {
                    o += &format!("             {n} {what}\n");
                }
            }
        }
    }
    if let Some(m) = r.links.and_then(|(l, _)| l.measure.as_ref()) {
        o += &format!(
            "measure:     {} cycles, {} hubs, {} unused files, {} unused symbols \
             (load {:.2} s, reach {:.2} s, cycles {:.2} s, unused {:.2} s, write {:.2} s)\n",
            m.cycles,
            m.hubs,
            m.unused_files,
            m.unused_symbols,
            m.load_ms / 1e3,
            m.reach_ms / 1e3,
            m.cycles_ms / 1e3,
            m.unused_ms / 1e3,
            m.write_ms / 1e3
        );
    }
    if let Some(e) = &s.history_error {
        o += &format!("history:     failed ({})\n", clean(e));
    }
    if let Some(h) = r.git_history {
        if h.run == atlas_index::HistoryRun::NoGit {
            o += "git history: none (no git history to read)\n";
        } else if h.run == atlas_index::HistoryRun::UpToDate {
            o += &format!(
                "git history: up to date ({} rows, {} authors, {} changes-with pairs, {} files blamed)\n",
                h.rows, h.authors, h.pairs, h.blamed_files
            );
        } else {
            o += &format!(
                "git history: {} commits, {} rows, {} authors, {} changes-with pairs, {} files blamed{} ({:.2}s walk, {:.2}s write, {:.2}s blame)\n",
                h.commits,
                h.rows,
                h.authors,
                h.pairs,
                h.blamed_files,
                if h.complete {
                    ""
                } else {
                    ", incomplete (shallow or partial)"
                },
                h.walk_ms / 1e3,
                h.write_ms / 1e3,
                h.blame_ms / 1e3,
            );
        }
    }
    if s.very_large {
        o += "note: very large repository\n";
    }
    o
}
