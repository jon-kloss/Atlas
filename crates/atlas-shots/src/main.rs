//! `atlas-shots`: the map screenshot suite from the command line (#203).
//!
//! - `atlas-shots write [--out DIR] [--references DIR]` draws every scene,
//!   compares it with the references and writes the gallery (default
//!   `target/shots`). Exits 1 when a scene fails, 2 on an error.
//! - `atlas-shots update [--references DIR]` draws every scene and writes it
//!   as the new reference (default `crates/atlas-shots/references`).
//! - `--only NAME` (repeatable) limits either to some scenes.
//!
//! Without an adapter both say so and exit 0, unless
//! `ATLAS_REQUIRE_ADAPTER=1`.

use std::path::PathBuf;
use std::process::ExitCode;

use atlas_shots::{SCENES, Scene, references_dir};

const USAGE: &str = "usage: atlas-shots write [--out DIR] [--references DIR] [--only NAME]...\n       atlas-shots update [--references DIR] [--only NAME]...";

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("atlas-shots: {e}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first() else {
        return Err(USAGE.into());
    };
    let mut out = PathBuf::from("target/shots");
    let mut references = references_dir();
    let mut only: Vec<String> = Vec::new();
    let mut rest = args[1..].iter();
    while let Some(a) = rest.next() {
        let mut value = || {
            rest.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--out" => out = PathBuf::from(value()?),
            "--references" => references = PathBuf::from(value()?),
            "--only" => only.push(value()?),
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(ExitCode::SUCCESS);
            }
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    for name in &only {
        if !SCENES.iter().any(|s| s.name == name) {
            let names: Vec<&str> = SCENES.iter().map(|s| s.name).collect();
            return Err(format!("no scene {name}; scenes: {}", names.join(", ")));
        }
    }
    let scenes: Vec<Scene> = SCENES
        .iter()
        .filter(|s| only.is_empty() || only.iter().any(|n| n == s.name))
        .copied()
        .collect();
    match command.as_str() {
        "write" => match atlas_shots::run(&scenes, &references, &out)? {
            None => {
                println!("skipped: no adapter");
                Ok(ExitCode::SUCCESS)
            }
            Some(report) => {
                print!("{}", report.summary());
                println!("gallery: {}", out.join("index.html").display());
                Ok(if report.passed() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(1)
                })
            }
        },
        "update" => match atlas_shots::update(&scenes, &references)? {
            None => {
                println!("skipped: no adapter, nothing written");
                Ok(ExitCode::SUCCESS)
            }
            Some(report) => {
                for o in &report.outcomes {
                    let state = if !o.problems.is_empty() {
                        format!("NOT WRITTEN, sanity: {}", o.problems.join("; "))
                    } else if matches!(o.comparison, atlas_shots::Comparison::Missing(_)) {
                        "written, new".into()
                    } else if o.comparison.passed() {
                        "written, within the tolerance of the old reference".into()
                    } else {
                        format!("written, changed: {}", o.comparison.describe())
                    };
                    println!("{:<26} {state}", o.shot.scene.name);
                }
                println!("references in {}", references.display());
                let failed = report.outcomes.iter().any(|o| !o.problems.is_empty());
                Ok(if failed {
                    ExitCode::from(1)
                } else {
                    ExitCode::SUCCESS
                })
            }
        },
        "-h" | "--help" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command {other}\n{USAGE}")),
    }
}
