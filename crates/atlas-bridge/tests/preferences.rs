use std::path::Path;

use atlas_bridge::{
    Launch, Launcher, Preferences, RecordingLauncher, Target, check_arguments, custom_editor,
    render,
};

#[test]
fn only_supported_argv_templates_are_accepted() {
    for args in [
        vec![],
        vec!["{file}"],
        vec!["{path}", "{path}"],
        vec!["{path", "{line}"],
        vec!["--goto {path}:{line}"],
        vec!["-c", "{path}"],
        vec!["--eval", "{path}"],
        vec!["{path}", "; rm"],
        vec!["{path}", "{column}\0"],
    ] {
        let args: Vec<_> = args.into_iter().map(str::to_owned).collect();
        assert!(check_arguments(&args).is_err(), "{args:?}");
    }
    let args = ["{path}".into()];
    assert!(custom_editor(Path::new("editor"), &args).is_err());
    assert!(custom_editor(&std::env::temp_dir().join("cmd.exe"), &args).is_err());
}

#[test]
fn quoted_unicode_and_braces_are_not_rescanned() {
    let program = std::env::temp_dir().join("My Editor.exe");
    let args = ["--goto".into(), "{path}:{line}:{column}".into()];
    let editor = custom_editor(&program, &args).unwrap();
    let path = "/dir with spaces/'\"猫{line}$(echo hi).rs";
    let target = Target {
        path: Path::new(path),
        line: Some(9),
        column: Some(4),
    };
    let recorder = RecordingLauncher::default();
    recorder.launch(&render(&editor, &target).unwrap()).unwrap();
    assert_eq!(
        *recorder.launched.lock().unwrap(),
        [Launch::Command {
            program: program.to_str().unwrap().into(),
            args: vec!["--goto".into(), format!("{path}:9:4")],
        }]
    );
}

#[test]
fn a_new_url_row_can_be_detected_entirely_from_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example-editor.exe");
    let row = atlas_bridge::parse_rows(&format!(
        r#"
        [[editor]]
        id = "example"
        name = "Example"
        status = "unverified"
        url = "example://file/{{path}}:{{line}}"
        detect = {{ url_scheme = "example" }}
        installation = {{ cli = '{}', mac_app = "AtlasFixture", windows_folder = "AtlasFixture" }}
    "#,
        path.display()
    ))
    .unwrap()
    .remove(0);
    assert!(!atlas_bridge::detected(&row, None));
    std::fs::write(&path, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(atlas_bridge::detected(&row, None));
    let root = dir.path().canonicalize().unwrap();
    assert!(!atlas_bridge::detected(&row, Some(&root)));
}

#[test]
fn changing_the_default_preserves_other_settings() {
    let text = "[general]\ntheme = \"night\"\n[editors]\nbridge = false\n";
    let mut prefs = Preferences::read(text).unwrap();
    prefs.default = Some("zed".into());
    let updated = prefs.update(text).unwrap();
    assert_eq!(
        Preferences::read(&updated).unwrap().default.as_deref(),
        Some("zed")
    );
    assert_eq!(
        updated.parse::<toml::Table>().unwrap()["general"]["theme"].as_str(),
        Some("night")
    );
    assert_eq!(
        updated.parse::<toml::Table>().unwrap()["editors"]["bridge"].as_bool(),
        Some(false)
    );
    assert!(prefs.update("invalid = [").is_err());
}
