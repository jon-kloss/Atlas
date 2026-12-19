use std::collections::HashMap;
use std::path::{Path, PathBuf};

use atlas_api::overview::{Overview, SymbolOverview};
use atlas_api::{ApiError, ErrorCode, NodeId, NodeKind, NodeRef};
use atlas_bridge::{Launch, RecordingLauncher};

use super::*;
use crate::api::{FileEntry, NodePaths};

/// Files by id, symbols by id (file id, first line), and nothing else.
struct Fake {
    root: PathBuf,
    files: HashMap<u64, String>,
    symbols: HashMap<u64, (u64, u32)>,
}

impl NodePaths for Fake {
    fn file(&self, node: atlas_core::NodeId) -> Option<FileEntry> {
        let rel = self.files.get(&node.0)?;
        Some(FileEntry {
            path: self.root.join(rel),
            root: self.root.clone(),
            name: rel.clone(),
            asset: false,
        })
    }
    fn overview(&self, node: atlas_core::NodeId) -> Result<Overview, ApiError> {
        let (file, start_line) = *self
            .symbols
            .get(&node.0)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "no such node"))?;
        let r = |id: u64, kind| NodeRef {
            id: NodeId::from(atlas_core::NodeId(id)),
            kind,
            name: "x".into(),
            path: None,
        };
        Ok(Overview::Symbol(SymbolOverview {
            node: r(node.0, NodeKind::Symbol),
            subkind: "function".into(),
            signature: None,
            file: r(file, NodeKind::File),
            parent: None,
            start_line,
            end_line: start_line + 3,
        }))
    }
}

struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
    paths: Fake,
}

fn repo() -> Repo {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join("src dir")).unwrap();
    std::fs::write(root.join("src dir/a b.rs"), "fn a() {}\n").unwrap();
    std::fs::write(dir.path().join("outside.rs"), "").unwrap();
    let files = [
        (1, "src dir/a b.rs"),
        (2, "src dir"),
        (3, "../outside.rs"),
        (4, "missing.rs"),
    ]
    .into_iter()
    .map(|(i, p)| (i, p.to_owned()))
    .collect();
    let paths = Fake {
        root: root.clone(),
        files,
        symbols: HashMap::from([(10, (1, 7)), (11, (3, 2))]),
    };
    let root = root.canonicalize().unwrap();
    Repo {
        _dir: dir,
        root,
        paths,
    }
}

fn id(n: u64) -> atlas_core::NodeId {
    atlas_core::NodeId(n)
}

fn url(l: &RecordingLauncher) -> String {
    match l.launched.lock().unwrap().last() {
        Some(Launch::Url(u)) => u.clone(),
        other => panic!("expected a URL launch, got {other:?}"),
    }
}

fn open(
    r: &Repo,
    l: &RecordingLauncher,
    editor: &str,
    node: u64,
    line: Option<u32>,
    column: Option<u32>,
) -> Result<(), ApiError> {
    open_in_editor(&r.paths, l, row(editor).unwrap(), id(node), line, column)
}

#[test]
fn a_file_opens_at_line_one_column_one() {
    let r = repo();
    let l = RecordingLauncher::default();
    open(&r, &l, "vscode", 1, None, None).unwrap();
    let root = plain(r.root.clone()).to_string_lossy().replace('\\', "/");
    let expected = format!(
        "vscode://file/{}/src%20dir/a%20b.rs:1:1",
        root.trim_start_matches('/')
    );
    assert_eq!(url(&l), expected);
}

#[test]
fn a_symbol_opens_at_its_first_line() {
    let r = repo();
    let l = RecordingLauncher::default();
    open(&r, &l, "vscode", 10, None, None).unwrap();
    assert!(url(&l).ends_with("/a%20b.rs:7:1"), "{}", url(&l));
}

#[test]
fn the_cursor_position_from_the_code_tab_is_used() {
    let r = repo();
    let l = RecordingLauncher::default();
    open(&r, &l, "vscode", 1, Some(12), Some(5)).unwrap();
    assert!(url(&l).ends_with("/a%20b.rs:12:5"), "{}", url(&l));
    open(&r, &l, "vscode", 1, Some(0), Some(0)).unwrap();
    assert!(url(&l).ends_with(":1:1"), "{}", url(&l));
}

#[test]
fn a_symbol_ignores_the_code_panel_cursor() {
    let r = repo();
    let l = RecordingLauncher::default();
    open(&r, &l, "vscode", 10, Some(200), Some(9)).unwrap();
    assert!(url(&l).ends_with("/a%20b.rs:7:1"), "{}", url(&l));
}

#[test]
fn custom_target_is_literal_and_a_missing_editor_is_recoverable() {
    let r = repo();
    let l = RecordingLauncher::default();
    let program = r._dir.path().join("My editor.exe");
    fake_program(&program);
    let settings = Settings {
        file: Some(r._dir.path().join("settings.toml")),
        override_id: None,
        ..Default::default()
    };
    let args = ["--line", "{line}", "--column", "{column}", "{path}"].map(str::to_owned);
    settings
        .save(
            "custom".into(),
            args.into(),
            Some(program.canonicalize().unwrap()),
        )
        .unwrap();
    let editor = settings.selected().unwrap();
    open_in_editor(&r.paths, &l, &editor, id(1), Some(3), Some(2)).unwrap();
    let path = plain(r.root.join("src dir/a b.rs"));
    assert_eq!(
        *l.launched.lock().unwrap(),
        [Launch::Command {
            program: program.canonicalize().unwrap().to_str().unwrap().into(),
            args: ["--line", "3", "--column", "2", path.to_str().unwrap()]
                .map(str::to_owned)
                .into(),
        }]
    );

    std::fs::remove_file(&program).unwrap();
    let error = open_in_editor(&r.paths, &l, &editor, id(1), None, None).unwrap_err();
    assert_eq!(error.code, ErrorCode::Refused);
    assert_eq!(error.message, "Could not open My editor. Is it installed?");
    assert_eq!(l.launched.lock().unwrap().len(), 1);
    settings.save("vscode".into(), vec![], None).unwrap();
    open_in_editor(
        &r.paths,
        &l,
        &settings.selected().unwrap(),
        id(1),
        None,
        None,
    )
    .unwrap();
    assert!(url(&l).ends_with("/a%20b.rs:1:1"));
}

fn fake_program(path: &Path) {
    std::fs::write(path, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn a_saved_executable_replaced_by_a_symlink_is_refused() {
    let r = repo();
    let l = RecordingLauncher::default();
    let folder = r._dir.path().canonicalize().unwrap();
    let program = folder.join("trusted-editor");
    let other = folder.join("interpreter");
    fake_program(&other);
    let editor = atlas_bridge::custom_editor(&program, &["{path}".into()]).unwrap();
    std::os::unix::fs::symlink(other, program).unwrap();
    let err = open_in_editor(&r.paths, &l, &editor, id(1), None, None).unwrap_err();
    assert_eq!(err.code, ErrorCode::Refused);
    assert!(l.launched.lock().unwrap().is_empty());
}

#[test]
fn project_executables_are_never_launched() {
    let r = repo();
    let l = RecordingLauncher::default();
    let program = r.root.join("zed.exe");
    fake_program(&program);
    let settings = Settings {
        file: Some(r._dir.path().join("settings.toml")),
        ..Default::default()
    };
    settings.set_root(r.root.clone());
    settings.save("cursor".into(), vec![], None).unwrap();
    let err = settings
        .save(
            "custom".into(),
            vec!["{path}".into()],
            Some(program.clone()),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Refused);
    assert_eq!(settings.selected().unwrap().id, "cursor");
    let editor = atlas_bridge::custom_editor(&program, &["{path}".into()]).unwrap();
    let err = open_in_editor(&r.paths, &l, &editor, id(1), None, None).unwrap_err();
    assert_eq!(err.code, ErrorCode::Refused);
    assert!(l.launched.lock().unwrap().is_empty());
}

#[test]
fn nothing_starts_for_a_bad_node() {
    let r = repo();
    let l = RecordingLauncher::default();
    // Not in the graph; a directory; a path that leaves the root (as a file
    // and through a symbol); a file gone from disk.
    for n in [99, 2, 3, 11, 4] {
        assert!(open(&r, &l, "vscode", n, None, None).is_err(), "node {n}");
    }
    assert!(l.launched.lock().unwrap().is_empty());
    let e = open(&r, &l, "vscode", 3, None, None).unwrap_err();
    assert_eq!(e.code, ErrorCode::Refused);
    let e = open(&r, &l, "vscode", 99, None, None).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
}

#[test]
fn a_failing_launcher_gives_the_plain_message() {
    struct Fails;
    impl Launcher for Fails {
        fn launch(&self, _: &atlas_bridge::Launch) -> Result<(), atlas_bridge::BridgeError> {
            Err(atlas_bridge::BridgeError::Launch("no handler".into()))
        }
    }
    let r = repo();
    let e =
        open_in_editor(&r.paths, &Fails, row("vscode").unwrap(), id(1), None, None).unwrap_err();
    assert_eq!(e.message, "Could not open VS Code. Is it installed?");
    let e = open_in_editor(&r.paths, &Fails, row("zed").unwrap(), id(1), None, None).unwrap_err();
    assert_eq!(e.message, "Could not open Zed. Is it installed?");
}

#[test]
fn editor_ids_resolve_from_flag_then_environment() {
    assert_eq!(resolve_id(None, None).unwrap(), "vscode");
    assert_eq!(resolve_id(None, Some("  ")).unwrap(), "vscode");
    assert_eq!(resolve_id(None, Some("Zed")).unwrap(), "zed");
    assert_eq!(resolve_id(Some("cursor"), Some("zed")).unwrap(), "cursor");
    let e = resolve_id(Some("nope"), None).unwrap_err();
    assert!(e.contains("vscode") && e.contains("zed"), "{e}");
    let e = resolve_id(None, Some("nope")).unwrap_err();
    assert!(e.contains(EDITOR_ENV) && e.contains("zed"), "{e}");
    // Rows that need a terminal are not offered in M1.
    assert!(check_id("neovim").is_err());
}

#[test]
fn the_windows_extended_prefix_is_dropped() {
    assert_eq!(
        plain(PathBuf::from(r"\\?\C:\a\b.rs")),
        PathBuf::from(r"C:\a\b.rs")
    );
    assert_eq!(
        plain(PathBuf::from(r"\\?\UNC\h\s\b.rs")),
        PathBuf::from(r"\\?\UNC\h\s\b.rs")
    );
    assert_eq!(plain(Path::new("/a/b").to_path_buf()), Path::new("/a/b"));
}
