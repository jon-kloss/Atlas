//! `atlas index`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use atlas_graph::Store;
use atlas_graph::location::{cache_root_from_env, index_path, repo_dir};
use atlas_graph::session::{IndexState, Role, Session};
use atlas_index::{IndexOptions, IndexSummary, dump_graph, index_cold};

use crate::cli::IndexArgs;
use crate::output::{Progress, Report, clean, clean_path, to_json, to_text};

const FAILED: u8 = 1;
const USAGE: u8 = 2;
const BUSY: u8 = 3;

fn usage(msg: &str) -> ExitCode {
    eprintln!("atlas: {}", clean(msg));
    ExitCode::from(USAGE)
}

fn failed(msg: &str) -> ExitCode {
    eprintln!("atlas: index failed: {}", clean(msg));
    ExitCode::from(FAILED)
}

/// Size of the index file and its sidecars.
fn index_bytes(index: &Path) -> u64 {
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
    let threads = match atlas_parse::resolve_threads(args.threads) {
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

    if let Some(path) = &args.dump {
        let Some(store) = session.current() else {
            return failed("the index could not be opened for the dump");
        };
        if let Err(e) = write_dump(store, path) {
            return failed(&format!("dump {}: {e}", clean_path(path)));
        }
    }
    drop(session);

    let report = Report {
        summary: &summary,
        root: &root,
        index: &index,
        index_bytes: index_bytes(&index),
        rebuilt: reason.is_some(),
        rebuild_reason: reason.as_deref(),
    };
    if args.json {
        println!("{}", to_json(&report));
    } else {
        print!("{}", to_text(&report));
    }
    if args.problems && !args.quiet {
        // Parse problems are listed once the problem list (#81) exists.
        eprintln!("atlas: --problems: the list of parse problems is not available yet");
    }
    ExitCode::SUCCESS
}

fn write_dump(store: &Store, path: &Path) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut w = std::io::BufWriter::new(f);
    dump_graph(store, &mut w).map_err(|e| e.to_string())?;
    std::io::Write::flush(&mut w).map_err(|e| e.to_string())
}
