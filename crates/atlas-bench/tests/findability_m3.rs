//! Synthetic returns only. Fill the participant form so CI exercises the actual packet.

use std::fs;
use std::path::Path;
use std::process::Command;

use atlas_bench::findability::{SLOTS, m3};

fn kit() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reports/m3/findability")
}

fn copy_kit() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("results")).unwrap();
    for sub in ["participant", "participant/cards"] {
        let dest = dir.path().join(sub);
        fs::create_dir(&dest).unwrap();
        for entry in fs::read_dir(kit().join(sub)).unwrap() {
            let entry = entry.unwrap();
            if entry.path().is_file() {
                fs::copy(entry.path(), dest.join(entry.file_name())).unwrap();
            }
        }
    }
    dir
}

fn form(id: &str) -> String {
    let build = format!("atlas_commit = \"{}\"", "a".repeat(40));
    let mut text = fs::read_to_string(kit().join("participant/RESULT.toml"))
        .unwrap()
        .replace("participant = \"\"", &format!("participant = \"{id}\""))
        .replace("date = \"\"", "date = \"2026-12-15\"")
        .replace("atlas_commit = \"\"", &build)
        .replace("= false", "= true")
        .replace("[\"?\"]", "[]")
        .replace("outcome = \"\"", "outcome = \"found\"")
        .replace("seconds = \"?\"", "seconds = 17")
        .replace("wrong_selections = \"?\"", "wrong_selections = 0");
    let sets = match id {
        "P3" | "P4" => ["excalidraw", "ripgrep"],
        _ => ["ripgrep", "excalidraw"],
    };
    let modes = match id {
        "P2" | "P4" => ["2d", "3d"],
        _ => ["3d", "2d"],
    };
    for (set, mode) in sets.into_iter().zip(modes) {
        for kind in ["file", "module", "symbol"] {
            let target = format!("target = \"{set}-{kind}\"");
            text = text.replacen("target = \"\"", &target, 1);
            text = text.replacen("mode = \"\"", &format!("mode = \"{mode}\""), 1);
        }
    }
    text
}

fn write(dir: &Path, id: &str, text: &str) {
    fs::write(dir.join(format!("results/{id}.toml")), text).unwrap();
}

#[test]
fn missing_skipped_and_five_complete_are_distinct() {
    let kit = copy_kit();
    let dir = kit.path();
    let empty = m3::check(dir, None).unwrap();
    assert_eq!(empty.completed(), 0);
    assert!(empty.skipped.is_empty());

    for id in SLOTS {
        write(dir, id, &form(id));
    }
    let skipped = form("P1")
        .replacen("found", "skipped", 1)
        .replacen("seconds = 17", "", 1);
    write(dir, "P1", &skipped);
    let partial = m3::check(dir, None).unwrap();
    assert_eq!(partial.completed(), 4);
    assert_eq!(partial.skipped["P1"], 1);

    let timeouts = form("P1")
        .replace("found", "timeout")
        .replace("seconds = 17", "seconds = 180");
    write(dir, "P1", &timeouts);
    assert_eq!(m3::check(dir, None).unwrap().completed(), 5);
    let out = Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
        .args(["findability", "check", "--milestone", "m3", "--dir"])
        .arg(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let report = String::from_utf8(out.stdout).unwrap();
    assert!(report.contains("5 of 5 eligible participants complete"));
    assert!(!report.contains("of 1 required"));
}

#[test]
fn malformed_or_incomplete_observations_do_not_count() {
    let kit = copy_kit();
    let dir = kit.path();
    let good = form("P1");
    for (from, to) in [
        ("seconds = 17", "seconds = 0"),
        ("seconds = 17", "seconds = -1"),
        ("seconds = 17", "seconds = 181"),
        ("seconds = 17", "seconds = 1.5"),
        ("seconds = 17", ""),
        ("found", "timeout"),
        ("found", "skipped"),
        ("developer = true", "developer = false"),
        ("preflight = true", "preflight = false"),
        ("familiar_with = []", ""),
        ("ripgrep-file", "ripgrep-module"),
        ("3d", "2d"),
        ("wrong_selections = 0", "note = \"extra\""),
    ] {
        write(dir, "P1", &good.replacen(from, to, 1));
        assert!(m3::check(dir, None).is_err(), "{from} -> {to}");
    }
    write(dir, "P1", good.rsplit_once("[[attempt]]").unwrap().0);
    assert!(m3::check(dir, None).is_err());
}

#[test]
fn duplicate_ids_mixed_builds_and_familiar_pairs_are_refused() {
    let kit = copy_kit();
    let dir = kit.path();
    let sub = form("P1")
        .replace("ripgrep-", "tokio-")
        .replace("excalidraw-", "django-")
        .replace("seconds = 17", "seconds = 180");
    write(dir, "P1", &sub);
    assert!(m3::check(dir, None).is_err());
    let screen = "familiar_with = [\"ripgrep\", \"excalidraw\"]";
    let both = sub.replace("familiar_with = []", screen);
    write(dir, "P1", &both);
    assert_eq!(m3::check(dir, None).unwrap().completed(), 1);
    write(dir, "P2", &both);
    assert!(m3::check(dir, None).is_err());
    let other = form("P2").replace(&"a".repeat(40), &"b".repeat(40));
    write(dir, "P2", &other);
    assert!(m3::check(dir, None).is_err());
    write(dir, "P2", &form("P2"));
    let familiar = both.replace("[\"ripgrep\"", "[\"tokio\", \"ripgrep\"");
    write(dir, "P1", &familiar);
    assert!(m3::check(dir, None).is_err());
}

#[test]
fn incomplete_sheet_or_extra_card_hint_is_refused() {
    for name in ["P3.md", "cards/django-symbol.txt"] {
        let kit = copy_kit();
        let path = kit.path().join("participant").join(name);
        let text = fs::read_to_string(&path).unwrap();
        let changed = if name.ends_with(".md") {
            text.lines().take(5).collect::<Vec<_>>().join("\n")
        } else {
            format!("{text} extra hint")
        };
        fs::write(path, changed).unwrap();
        assert!(m3::check(kit.path(), None).is_err());
    }
}
