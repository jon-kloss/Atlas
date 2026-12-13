//! `atlas [path]`: starting the app (stub executable).
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

fn atlas() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_atlas"));
    c.env_remove("ATLAS_APP");
    c
}

fn stub(dir: &Path, out: &Path) -> std::path::PathBuf {
    let app = dir.join("stub-app");
    fs::write(
        &app,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$#\" \"$1\" > '{}'\n",
            out.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
    app
}

fn wait_for(p: &Path) -> String {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(10) {
        if let Ok(s) = fs::read_to_string(p)
            && s.ends_with('\n')
        {
            return s;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the stub app never wrote its arguments");
}

#[test]
fn starts_the_app_with_the_canonical_folder_and_returns_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    fs::create_dir(&repo).unwrap();
    let out_file = tmp.path().join("args.txt");
    let app = stub(tmp.path(), &out_file);
    let started = Instant::now();
    let out = atlas()
        .env("ATLAS_APP", &app)
        .arg(tmp.path().join("proj/../proj"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
    let args = wait_for(&out_file);
    let canon = fs::canonicalize(&repo).unwrap();
    assert_eq!(args, format!("1\n{}\n", canon.display()));
}

#[test]
fn no_path_means_the_current_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let out_file = tmp.path().join("args.txt");
    let app = stub(tmp.path(), &out_file);
    let out = atlas()
        .env("ATLAS_APP", &app)
        .current_dir(tmp.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let canon = fs::canonicalize(tmp.path()).unwrap();
    assert_eq!(wait_for(&out_file), format!("1\n{}\n", canon.display()));
}

#[test]
fn a_folder_named_like_a_subcommand_opens_with_a_path_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("index")).unwrap();
    let out_file = tmp.path().join("args.txt");
    let app = stub(tmp.path(), &out_file);
    let out = atlas()
        .env("ATLAS_APP", &app)
        .current_dir(tmp.path())
        .arg("./index")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let canon = fs::canonicalize(tmp.path().join("index")).unwrap();
    assert_eq!(wait_for(&out_file), format!("1\n{}\n", canon.display()));
}

#[test]
fn no_app_exits_four_and_lists_the_places_tried() {
    let tmp = tempfile::tempdir().unwrap();
    // Run a copy of the binary: a workspace build has atlas-app beside it.
    let copy = tmp.path().join("atlas");
    fs::copy(env!("CARGO_BIN_EXE_atlas"), &copy).unwrap();
    let out = Command::new(&copy)
        .env("ATLAS_APP", tmp.path().join("missing-app"))
        .env("PATH", tmp.path().join("emptybin"))
        .arg(tmp.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4), "{out:?}");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("missing-app"), "{err}");
    assert!(err.contains("emptybin/atlas-app"), "{err}");
    assert!(err.contains("ATLAS_APP"), "{err}");
}

#[test]
fn a_file_or_missing_path_is_a_usage_error() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("f.txt");
    fs::write(&file, "x").unwrap();
    for p in [file, tmp.path().join("nope")] {
        let out: Output = atlas().arg(&p).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{out:?}");
    }
}
