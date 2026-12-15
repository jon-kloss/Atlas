//! `atlas index`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use atlas_graph::Store;
use atlas_graph::location::{cache_root_from_env, index_path, repo_dir};
use atlas_graph::session::{IndexState, Role, Session};
use atlas_index::{
    BlameMode, HistoryOptions, HistorySummary, IndexOptions, IndexSummary, LinkOptions,
    LinkSummary, dump_graph, index_cold, index_history, index_links,
};

use crate::cli::IndexArgs;
use crate::output::{Progress, Report, clean, clean_path, to_json, to_text};

const FAILED: u8 = 1;
const USAGE: u8 = 2;
const BUSY: u8 = 3;
const GOLDEN_MISMATCH: u8 = 5;

fn usage(msg: &str) -> ExitCode {
    eprintln!("atlas: {}", clean(msg));
    ExitCode::from(USAGE)
}

fn failed(msg: &str) -> ExitCode {
    eprintln!("atlas: index failed: {}", clean(msg));
    ExitCode::from(FAILED)
}

/// Size of the index file and its sidecars.
pub(crate) fn index_bytes(index: &Path) -> u64 {
    ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| {
            let mut name = index.as_os_str().to_owned();
            name.push(suffix);
            std::fs::metadata(name).map_or(0, |m| m.len())
        })
        .sum()
}

pub fn run(args: &IndexArgs) -> ExitCode {
    let given = args.path.clone().unwrap_or_else(|| PathBuf::from("."));
    let root = match std::fs::metadata(&given) {
        Ok(m) if m.is_dir() => match std::fs::canonicalize(&given) {
            Ok(p) => p,
            Err(e) => return usage(&format!("{}: {e}", clean_path(&given))),
        },
        Ok(_) => return usage(&format!("{}: not a folder", clean_path(&given))),
        Err(e) => return usage(&format!("{}: {e}", clean_path(&given))),
    };
    let threads = match atlas_parse::resolve_threads(args.threads.unwrap_or(0)) {
        Ok(n) => n,
        Err(e) => return usage(&e),
    };
    let cache = match args
        .cache_dir
        .clone()
        .map(Ok)
        .unwrap_or_else(cache_root_from_env)
    {
        Ok(c) => c,
        Err(e) => return failed(&e.to_string()),
    };
    let dir = repo_dir(&cache, &root);
    let index = index_path(&dir);
    let mut session = match Session::open(&dir) {
        Ok(s) => s,
        Err(e) => return failed(&e.to_string()),
    };
    if session.role == Role::Reader {
        eprintln!("atlas: another Atlas process is writing this index; nothing was changed");
        return ExitCode::from(BUSY);
    }

    let progress = RefCell::new(Progress::new(args.quiet));
    let events = |e: atlas_index::IndexEvent| progress.borrow_mut().event(&e);
    let cancel = AtomicBool::new(false);
    let opts = IndexOptions {
        threads,
        text: true,
        // The resolve stage reads references from the parse cache.
        refs: args.links,
        ..IndexOptions::new(&root)
    };

    let reason: Option<String> = match &session.state {
        _ if args.rebuild => Some("--rebuild given".into()),
        IndexState::Current => None,
        IndexState::Missing => None,
        IndexState::WrongVersion { found } => Some(match found {
            Some(v) => format!("index was written with schema version {v}"),
            None => "index has no schema version".into(),
        }),
        IndexState::Damaged(m) => Some(format!("index is damaged ({m})")),
    };
    // A missing index is built through the building file too.
    let rebuild = reason.is_some() || session.state == IndexState::Missing;
    if let Some(why) = &reason {
        progress.borrow_mut().note(&format!("rebuilding: {why}"));
    }

    let result: Result<IndexSummary, String> = if rebuild {
        match session.begin_rebuild() {
            Err(e) => Err(e.to_string()),
            Ok(mut built) => match index_cold(&opts, &mut built, &events, &cancel) {
                Ok(s) => session
                    .finish_rebuild(built)
                    .map(|()| s)
                    .map_err(|e| e.to_string()),
                Err(e) => {
                    drop(built);
                    session.abandon_rebuild();
                    Err(e.to_string())
                }
            },
        }
    } else {
        match session.current_mut() {
            Some(store) => index_cold(&opts, store, &events, &cancel).map_err(|e| e.to_string()),
            None => Err("the index could not be opened".into()),
        }
    };
    let summary = match result {
        Ok(s) => s,
        Err(e) => return failed(&e),
    };
    let links: Option<(LinkSummary, Vec<(String, u64)>)> = if args.links {
        let Some(store) = session.current_mut() else {
            return failed("the index could not be opened for the resolve stage");
        };
        let lopts = LinkOptions {
            threads,
            scip: args.scip.clone(),
            ..LinkOptions::new()
        };
        let events = |e: atlas_index::LinkEvent| progress.borrow_mut().link_event(&e);
        match index_links(&lopts, store, &events, &cancel) {
            Ok(l) => Some((l, link_table_bytes(store))),
            // A SCIP refusal starts with what is wrong, with no internal
            // prefixes, and says what to do.
            Err(atlas_core::AtlasError::Invalid(m))
                if args.scip.is_some() && m.contains("SCIP") =>
            {
                let todo = if m.starts_with("cannot read") {
                    "Check the path and that the file is a SCIP index, or run without --scip."
                } else {
                    "Make the SCIP index again from this folder as it is now, or run without --scip."
                };
                eprintln!("atlas: {}. {todo}", clean(m.trim_end_matches('.')));
                return ExitCode::from(FAILED);
            }
            Err(e) => return failed(&format!("resolve: {e}")),
        }
    } else {
        // Links of an earlier `--links` run would describe files as they
        // were then: drop them so the store and the dump never mix runs.
        let Some(store) = session.current_mut() else {
            return failed("the index could not be opened");
        };
        if let Err(e) = atlas_index::clear_links(store) {
            return failed(&format!("clear links: {e}"));
        }
        None
    };

    let git_history: Option<HistorySummary> = if args.history {
        let Some(store) = session.current_mut() else {
            return failed("the index could not be opened for the history");
        };
        let hopts = HistoryOptions {
            threads,
            blame: if args.blame {
                BlameMode::All
            } else {
                BlameMode::Off
            },
        };
        let hevents = |e: atlas_index::HistoryEvent| progress.borrow_mut().history_event(&e);
        match index_history(&root, &hopts, store, &hevents, &cancel) {
            Ok(h) => Some(h),
            Err(e) => return failed(&format!("history: {e}")),
        }
    } else {
        None
    };

    if let Some(path) = &args.dump {
        let Some(store) = session.current() else {
            return failed("the index could not be opened for the dump");
        };
        if let Err(e) = write_dump(store, path) {
            return failed(&format!("dump {}: {e}", clean_path(path)));
        }
    }
    let golden = if args.check_golden.is_some() || args.write_golden.is_some() {
        let Some(store) = session.current() else {
            return failed("the index could not be opened for the golden snapshot");
        };
        Some(golden(args, store, &root))
    } else {
        None
    };
    // Decision 0041: the parse cache does not count toward the index
    // budget and is reported apart (story #385).
    let parse_cache_bytes = session.current().map(parse_cache_bytes);
    let symbols_not_stored = session.current().and_then(symbols_not_stored);
    drop(session);

    let report = Report {
        summary: &summary,
        links: links.as_ref().map(|(l, b)| (l, b.as_slice())),
        root: &root,
        index: &index,
        index_bytes: index_bytes(&index),
        parse_cache_bytes,
        symbols_not_stored,
        rebuilt: reason.is_some(),
        rebuild_reason: reason.as_deref(),
        git_history: git_history.as_ref(),
    };
    if args.json {
        println!("{}", to_json(&report));
    } else if !args.quiet {
        print!("{}", to_text(&report));
    }
    if args.problems && !args.quiet {
        // Parse problems are listed once the problem list (#81) exists.
        eprintln!("atlas: --problems: the list of parse problems is not available yet");
    }
    golden.unwrap_or(ExitCode::SUCCESS)
}

/// The commit the repository is at, as 40 hex characters.
fn head_commit(root: &Path) -> Option<String> {
    // Only a repository rooted at the indexed folder: a plain folder inside
    // some other checkout must not pin that checkout's commit.
    if !root.join(".git").exists() {
        return None;
    }
    let info = atlas_git::open(root).ok()??.info().ok()?;
    info.head
        .map(|h| h.iter().map(|b| format!("{b:02x}")).collect())
}

fn golden_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
        && !name.starts_with('.')
}

/// `--write-golden` and `--check-golden`.
fn golden(args: &IndexArgs, store: &Store, root: &Path) -> ExitCode {
    let writing = args.write_golden.is_some();
    let name = args
        .write_golden
        .as_deref()
        .or(args.check_golden.as_deref())
        .unwrap_or_default();
    if !golden_name_ok(name) {
        return usage("a golden snapshot name is letters, digits, '-', '_' and '.'");
    }
    let commit = head_commit(root);
    let fresh = match atlas_index::snapshot(store, name, commit.as_deref()) {
        Ok(g) => g,
        Err(e) => return failed(&e.to_string()),
    };
    let file = |ext: &str| args.golden_dir.join(format!("{name}.{ext}"));
    if writing {
        let result = std::fs::create_dir_all(&args.golden_dir)
            .and_then(|()| std::fs::write(file("summary.toml"), &fresh.summary))
            .and_then(|()| std::fs::write(file("sample.txt"), &fresh.sample))
            .and_then(|()| std::fs::write(file("files.txt"), &fresh.files));
        if let Err(e) = result {
            return failed(&format!("write golden {name}: {e}"));
        }
        eprintln!(
            "atlas: wrote golden snapshot {name} (digest blake3:{}).\n\
             A snapshot is only worth anything after a person has read {} against the sources;\n\
             do not commit it unreviewed.",
            fresh.digest,
            clean_path(&file("sample.txt"))
        );
        return ExitCode::SUCCESS;
    }
    let read = |ext: &str| {
        std::fs::read_to_string(file(ext)).map_err(|e| format!("{}: {e}", clean_path(&file(ext))))
    };
    let (summary, sample, files) =
        match (read("summary.toml"), read("sample.txt"), read("files.txt")) {
            (Ok(a), Ok(b), Ok(c)) => (a, b, c),
            (a, b, c) => {
                let why = [a.err(), b.err(), c.err()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>();
                return failed(&format!("no committed golden snapshot: {}", why.join("; ")));
            }
        };
    let diff = atlas_index::compare(
        &fresh,
        &atlas_index::Committed {
            summary: &summary,
            sample: &sample,
            files: &files,
        },
    );
    if diff.is_empty() && !diff.digest_differs {
        println!("golden {name}: match (digest blake3:{})", fresh.digest);
        return ExitCode::SUCCESS;
    }
    println!("golden {name}: MISMATCH");
    for l in diff.summary.iter().take(10) {
        println!("{l}");
    }
    if diff.summary.len() > 10 {
        println!("... {} more summary lines differ", diff.summary.len() - 10);
    }
    println!("{} path(s) differ:", diff.paths.len());
    for p in diff.paths.iter().take(40) {
        println!("  {}", clean(p));
    }
    if diff.paths.len() > 40 {
        println!("  ... {} more", diff.paths.len() - 40);
    }
    if !diff.sample.is_empty() {
        println!("sample diff:");
        for l in diff.sample.iter().take(60) {
            println!("  {}", clean(l));
        }
        if diff.sample.len() > 60 {
            println!("  ... {} more", diff.sample.len() - 60);
        }
    }
    let out = Path::new("target/golden").join(format!("{name}.dump.txt"));
    match std::fs::create_dir_all("target/golden").and_then(|()| std::fs::write(&out, &fresh.dump))
    {
        Ok(()) => println!("full dump written to {}", clean_path(&out)),
        Err(e) => eprintln!("atlas: could not write {}: {e}", clean_path(&out)),
    }
    ExitCode::from(GOLDEN_MISMATCH)
}

/// Symbols the parser found that the store has no row for: past 65,535
/// symbols with one name and kind in one file, ids collide and the extra
/// rows are lost (`atlas_core::identity::symbol_ordinals`).
pub(crate) fn symbols_not_stored(store: &Store) -> Option<u64> {
    let found: f64 = store
        .metrics(atlas_core::MetricKey::SymbolCount)
        .ok()?
        .iter()
        .map(|(_, c)| *c)
        .sum();
    let stored = store.counts().ok()?.symbols;
    Some((found as u64).saturating_sub(stored))
}

/// Bytes of the parse cache's pages, from SQLite's `dbstat`.
pub(crate) fn parse_cache_bytes(store: &Store) -> u64 {
    store
        .raw_connection()
        .query_row(
            "SELECT coalesce(sum(pgsize), 0) FROM dbstat WHERE name = 'parse_cache'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map_or(0, |b| b.max(0) as u64)
}

/// Bytes of the link tables and their indexes, from SQLite's `dbstat`
/// (one lookup per name, so it does not scan the whole file).
fn link_table_bytes(store: &Store) -> Vec<(String, u64)> {
    ["edge", "edge_dst", "edge_site", "ref_name", "ref_name_file"]
        .iter()
        .filter_map(|name| {
            let b: i64 = store
                .raw_connection()
                .query_row(
                    "SELECT coalesce(sum(pgsize), 0) FROM dbstat WHERE name = ?1",
                    [name],
                    |r| r.get(0),
                )
                .ok()?;
            Some((name.to_string(), b as u64))
        })
        .collect()
}

fn write_dump(store: &Store, path: &Path) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut w = std::io::BufWriter::new(f);
    dump_graph(store, &mut w).map_err(|e| e.to_string())?;
    std::io::Write::flush(&mut w).map_err(|e| e.to_string())
}
