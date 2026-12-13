//! Text for the terminal. Anything that came from the repository or the user's
//! path is untrusted: control characters are replaced before printing.

use std::io::{IsTerminal, Write};
use std::path::Path;

use atlas_index::{HistoryEvent, HistorySummary, IndexEvent, IndexSummary, Stage};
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

/// What the command reports besides the pipeline's own summary.
pub struct Report<'a> {
    pub summary: &'a IndexSummary,
    pub root: &'a Path,
    pub index: &'a Path,
    pub index_bytes: u64,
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
    o += &format!(
        "files:       {} ({} source bytes)\nunits:       {}\nmodules:     {}\nsymbols:     {}\n",
        s.files, s.source_bytes, s.units, s.modules, s.symbols
    );
    o += &format!(
        "parsed:      {} (not parsed {}, with syntax errors {}, unreadable {})\n",
        s.files_parsed, s.files_not_parsed, s.files_with_errors, s.read_errors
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
