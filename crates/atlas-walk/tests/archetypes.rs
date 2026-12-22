use std::fs;
use std::path::Path;

use atlas_core::{Import, ImportForm, NodeFlags, RepoPath};
use atlas_walk::archetypes::{Archetype::*, District, classify_units};
use atlas_walk::units::{MAX_MANIFEST_BYTES, disk_reader};
use atlas_walk::{Severity, WalkOptions, build_tree, discover_units, walk};

fn put(root: &Path, file: &str, body: &str) {
    let full = root.join(file);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, body).unwrap();
}

fn districts(root: &Path, reverse: bool) -> Vec<District> {
    let mut result = walk(&WalkOptions::new(root));
    assert!(result.errors.is_empty());
    assert!(
        result.config_problems.is_empty(),
        "{:?}",
        result.config_problems
    );
    if reverse {
        result.files.reverse();
    }
    let read = disk_reader(root);
    let units = discover_units(&result.files, "repo", &read);
    let tree = build_tree(&result.files, &units);
    classify_units(&tree, &result.files, &result.unit_overrides, &read, |_| &[])
}

fn path(s: &str) -> RepoPath {
    RepoPath::try_from(s).unwrap()
}

#[test]
fn mixed_repo_keeps_evidence_local_across_override_edits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(
        root,
        "api/package.json",
        r#"{"scripts":{"start":"never execute"},"dependencies":{"express":"1","commander":"2"}}"#,
    );
    put(
        root,
        "api/sdk/package.json",
        r#"{"main":"index.js","devDependencies":{"express":"1"}}"#,
    );
    put(root, "api/sdk/index.js", "// import express from 'express'");
    put(root, "tool/Cargo.toml", "[package]\nname='tool'");
    put(root, "tool/src/main.rs", "fn main() {}");
    let original = districts(root, false);
    assert_eq!(original, districts(root, true));
    let rows: Vec<_> = original
        .iter()
        .map(|d| (d.root.clone(), d.archetype, d.flags))
        .collect();
    assert_eq!(
        rows,
        [
            (path("api"), Service, NodeFlags::DEPLOYABLE),
            (path("api/sdk"), Library, NodeFlags::EMPTY),
            (path("tool"), Cli, NodeFlags::DEPLOYABLE),
        ]
    );
    assert_eq!(original[0].evidence.reason, "express");
    assert_eq!(
        original[0].runnable.as_ref().unwrap().reason,
        "scripts.start"
    );
    assert_eq!(original[1].evidence.path, path("api/sdk/package.json"));
    assert_eq!(original[2].evidence.path, path("tool/src/main.rs"));

    let config = ".atlas/atlas.toml";
    put(
        root,
        config,
        "[units.api]\narchetype='data'\ndeployable=false",
    );
    let changed = districts(root, false);
    assert_eq!(changed[1..], original[1..]);
    assert_eq!(changed[0].archetype, Data);
    assert_eq!(changed[0].flags, NodeFlags::EMPTY);
    assert_eq!(changed[0].detected, Service);
    assert_eq!(changed[0].evidence, original[0].evidence);
    assert_eq!(changed[0].runnable, original[0].runnable);

    put(root, config, "[units.'api/sdk']\ndeployable=true");
    let nested = districts(root, false);
    assert_eq!(nested[0], original[0]);
    assert_eq!(nested[2], original[2]);
    assert_eq!(nested[1].archetype, Generic);
    assert_eq!(nested[1].detected, Library);
    assert_eq!(nested[1].flags, NodeFlags::DEPLOYABLE);

    put(root, config, "[units.api]\narchetype='library'");
    let library = districts(root, false);
    assert_eq!(library[0].archetype, Library);
    assert_eq!(library[0].flags, NodeFlags::EMPTY);
    assert_eq!(library[0].runnable, original[0].runnable);
    assert_eq!(library[1..], original[1..]);

    put(
        root,
        config,
        "[units.api]\narchetype='library'\ndeployable=true",
    );
    let conflict = walk(&WalkOptions::new(root));
    assert_eq!(conflict.config_problems.len(), 1);
    assert_eq!(conflict.config_problems[0].severity, Severity::Problem);
    assert_eq!(conflict.unit_overrides[&path("api")], library[0].applied);
}

#[test]
fn bad_settings_report_problems_but_valid_siblings_still_apply() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "package.json", "{}");
    put(root, "Dockerfile", "FROM scratch");
    put(root, "sdk/package.json", "{}");
    put(
        root,
        ".atlas/atlas.toml",
        r#"
[units."."]
archetype = "bogus"
deployable = false
[units.sdk]
deployable = "yes"
archetype = "embedded"
[units."../api"]
deployable = true
"#,
    );
    let result = walk(&WalkOptions::new(root));
    let problems = result.config_problems;
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert!(problems.iter().all(|p| p.severity == Severity::Problem));
    assert_eq!(result.unit_overrides.len(), 2);
    let read = disk_reader(root);
    let files = &result.files;
    let tree = build_tree(files, &discover_units(files, "repo", &read));
    let rows = classify_units(&tree, files, &result.unit_overrides, &read, |_| &[]);
    assert_eq!(rows[0].detected, Generic);
    assert_eq!(rows[0].evidence.path, path("Dockerfile"));
    assert_eq!(rows[0].archetype, Library);
    assert_eq!(rows[1].archetype, Embedded);
    assert!(rows.iter().all(|r| r.flags.is_empty()));
}

#[test]
fn parsed_imports_compete_with_files_in_rule_order_without_leaking_to_parent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "package.json", "{}");
    put(root, "app/package.json", r#"{"bin":"app.js"}"#);
    put(root, "app/app.js", "");
    put(root, "app/Dockerfile", "");
    let result = walk(&WalkOptions::new(root));
    let files = &result.files;
    let read = disk_reader(root);
    let tree = build_tree(files, &discover_units(files, "repo", &read));
    let imports = [
        ("bevy", 1),
        ("next.foo", 0),
        ("./django", 0),
        ("@pulumi/pulumi", 0),
        ("embedded_hal", 0),
        ("torch", 0),
        ("commander", 0),
        ("express", 0),
        ("next/router", 0),
        ("react-native", 0),
        ("bevy", 0),
    ]
    .map(|(module, level)| Import {
        module: module.into(),
        level,
        form: ImportForm::Namespace,
        names: vec![],
        scope: None,
        line: 1,
    });
    for (n, expected) in [
        (3, Cli),
        (7, Cli),
        (8, Service),
        (9, Web),
        (10, Mobile),
        (11, Game),
    ] {
        let rows = classify_units(&tree, files, &result.unit_overrides, &read, |i| {
            if files[i].rel_path.ends_with("app.js") {
                &imports[..n]
            } else {
                &[]
            }
        });
        assert_eq!(rows[0].archetype, Library);
        assert_eq!(rows[0].flags, NodeFlags::EMPTY);
        assert_eq!(rows[1].archetype, expected);
        if n >= 8 {
            assert_eq!(rows[1].evidence.path, path("app/app.js"));
        }
    }
}

#[test]
fn lossy_decoding_keeps_valid_fields_and_package_names_match_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        b"{\"description\":\"\xff\",\"scripts\":{\"start\":\"app\"},\"dependencies\":{\"next.foo\":\"1\",\"express\":\"1\"}}",
    ).unwrap();
    let rows = districts(root, false);
    assert_eq!(rows[0].archetype, Service);
    assert_eq!(rows[0].evidence.reason, "express");
    assert_eq!(rows[0].flags, NodeFlags::DEPLOYABLE);
}

#[cfg(unix)]
#[test]
fn linked_evidence_matches_in_its_unit_and_reads_only_validated_targets() {
    use std::os::unix::fs::symlink;

    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    let outside = tempfile::tempdir().unwrap();
    put(root, "app/Cargo.toml", "[package]\nname='app'");
    put(root, "shared/code/main.rs", "fn main() {}");
    symlink("../shared/code", root.join("app/src")).unwrap();
    put(root, "cmd/go.mod", "module cmd");
    put(root, "shared/start.txt", "package main");
    symlink("../shared/start.txt", root.join("cmd/run.go")).unwrap();
    put(
        root,
        "shared/manifest",
        r#"{"name":"server","scripts":{"start":"run"},"dependencies":{"express":"1"}}"#,
    );
    fs::create_dir(root.join("svc")).unwrap();
    symlink("../shared/manifest", root.join("svc/package.json")).unwrap();

    put(root, "sdk/Cargo.toml", "[package]\nname='sdk'");
    put(outside.path(), "src/main.rs", "fn main() {}");
    symlink(outside.path().join("src"), root.join("sdk/src")).unwrap();
    symlink(
        outside.path().join("src/main.rs"),
        root.join("sdk/Dockerfile"),
    )
    .unwrap();
    symlink("missing", root.join("sdk/project.godot")).unwrap();

    let result = walk(&WalkOptions::new(root));
    assert!(result.errors.is_empty());
    let files = &result.files;
    let disk = disk_reader(root);
    assert!(disk(&path("sdk/src/main.rs")).is_none());
    let read = |p: &RepoPath| {
        assert!(
            matches!(
                p.as_bytes(),
                b"app/Cargo.toml"
                    | b"sdk/Cargo.toml"
                    | b"cmd/go.mod"
                    | b"shared/start.txt"
                    | b"shared/manifest"
            ),
            "unexpected read {p:?}"
        );
        disk(p)
    };
    let units = discover_units(files, "repo", &read);
    let tree = build_tree(files, &units);
    let rows = classify_units(&tree, files, &result.unit_overrides, &read, |_| &[]);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].evidence.path, path("app/src/main.rs"));
    assert_eq!(rows[1].evidence.path, path("cmd/run.go"));
    assert_eq!(rows[2].root, path("sdk"));
    assert_eq!(rows[2].archetype, Library);
    assert_eq!(rows[2].flags, NodeFlags::EMPTY);
    assert_eq!(units[3].name, "server");
    assert_eq!(rows[3].archetype, Service);
    assert_eq!(rows[3].evidence.path, path("svc/package.json"));
    for i in [0, 1, 3] {
        assert_eq!(rows[i].flags, NodeFlags::DEPLOYABLE);
    }
}

#[cfg(unix)]
#[test]
fn linked_config_directory_cannot_supply_external_overrides() {
    use std::os::unix::fs::symlink;

    let outside = tempfile::tempdir().unwrap();
    for internal in [false, true] {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path();
        put(root, "package.json", "{}");
        let settings = if internal {
            root.join("settings")
        } else {
            outside.path().to_path_buf()
        };
        put(&settings, "atlas.toml", "[units.'.']\ndeployable=true");
        symlink(&settings, root.join(".atlas")).unwrap();
        let result = walk(&WalkOptions::new(root));
        let files = &result.files;
        let read = disk_reader(root);
        let tree = build_tree(files, &discover_units(files, "repo", &read));
        let rows = classify_units(&tree, files, &result.unit_overrides, &read, |_| &[]);
        assert_eq!(rows[0].flags.contains(NodeFlags::DEPLOYABLE), internal);
        if internal {
            assert!(result.config_problems.is_empty());
        } else {
            assert!(result.unit_overrides.is_empty());
            assert_eq!(result.config_problems.len(), 1);
            assert_eq!(result.config_problems[0].severity, Severity::Problem);
            assert!(
                result.config_problems[0]
                    .message
                    .contains("outside the repository")
            );
        }
    }
}

#[test]
fn generated_go_main_is_runnable_but_test_packages_are_not() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    for unit in ["cli", "sdk"] {
        put(root, &format!("{unit}/go.mod"), "module demo");
    }
    let generated = "// Code generated by x. DO NOT EDIT.\npackage main";
    put(root, "cli/main.go", generated);
    put(root, "sdk/main_test.go", generated);
    let result = walk(&WalkOptions::new(root));
    assert!(
        result
            .files
            .iter()
            .filter(|f| f.lang == atlas_core::Lang::Go)
            .all(|f| f.flags.contains(NodeFlags::GENERATED))
    );
    let rows = districts(root, false);
    assert_eq!(rows[0].archetype, Cli);
    assert_eq!(rows[0].flags, NodeFlags::DEPLOYABLE);
    assert_eq!(rows[1].archetype, Library);
    assert_eq!(rows[1].flags, NodeFlags::EMPTY);
}

#[test]
fn go_package_clause_skips_comments_between_tokens() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    put(root, "go.mod", "module demo");
    for (source, runs) in [
        ("package /* comment */ main\n", true),
        ("package/**/main;", true),
        (
            "// license\npackage // ignored\n/* more */ main // command",
            true,
        ),
        ("package // main\nsdk\n", false),
        ("package /* main */ sdk\n", false),
        ("package /* main", false),
        ("packagemain", false),
        ("package mainframe", false),
    ] {
        put(root, "run.go", source);
        let rows = districts(root, false);
        assert_eq!(
            rows[0].archetype,
            if runs { Cli } else { Library },
            "{source}"
        );
        assert_eq!(
            rows[0].flags.contains(NodeFlags::DEPLOYABLE),
            runs,
            "{source}"
        );
    }
}

#[test]
fn cmake_counts_commands_outside_comments_and_literal_arguments() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    let ignored = r##"
        # add_library(fake fake.c)
        message("add_executable(demo main.c)")
        message("escaped \" quote # )
                 add_executable(demo main.c)")
        #[==[ first line ]]
        add_executable(commented main.c)
        ]==]
        set(example [=[)
            add_executable(example main.c)
        ]=])
    "##;
    put(root, "CMakeLists.txt", ignored);
    assert!(districts(root, false).is_empty());

    let library = format!("{ignored}\nproject(\"Demo #1\")\nadd_library(sdk lib.c)");
    put(root, "CMakeLists.txt", &library);
    let rows = districts(root, false);
    assert_eq!(rows[0].archetype, Library);
    assert_eq!(rows[0].flags, NodeFlags::EMPTY);

    put(
        root,
        "CMakeLists.txt",
        &format!("{library}\nADD_EXECUTABLE (\"demo\" # comment\nmain.c)"),
    );
    let files = walk(&WalkOptions::new(root)).files;
    assert_eq!(
        discover_units(&files, "repo", &disk_reader(root))[0].name,
        "Demo #1"
    );
    let rows = districts(root, false);
    assert_eq!(rows[0].archetype, Cli);
    assert_eq!(rows[0].flags, NodeFlags::DEPLOYABLE);
}

#[test]
fn cmake_references_do_not_count_as_built_targets() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let refs = "add_library(sdk lib.c)
        add_executable(generator IMPORTED)
        add_executable(tool ALIAS generator)
        add_executable(helper [[IMPORTED]])
        add_executable(alias [=[
ALIAS]=] helper)";
    put(root, "CMakeLists.txt", refs);
    let rows = districts(root, false);
    assert_eq!(rows[0].archetype, Library);
    assert_eq!(rows[0].flags, NodeFlags::EMPTY);
    put(
        root,
        "CMakeLists.txt",
        &format!("{refs}\nadd_executable(app main.c)"),
    );
    let rows = districts(root, false);
    assert_eq!(rows[0].archetype, Cli);
    assert_eq!(rows[0].flags, NodeFlags::DEPLOYABLE);
}

#[test]
fn files_and_targets_are_independent_and_manifest_reads_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cases = [
        ("a", "project.godot", "", Game, true),
        ("b", "AndroidManifest.xml", "", Mobile, false),
        ("c", "src/pages/index.tsx", "", Web, false),
        (
            "d",
            "pyproject.toml",
            "[project]\ndependencies=['FastAPI>=1']\n[project.scripts]\nrun='api:run'",
            Service,
            true,
        ),
        (
            "e",
            "CMakeLists.txt",
            "add_executable(app main.c)",
            Cli,
            true,
        ),
        ("f", "work.ipynb", "", Data, false),
        ("g", "memory.x", "", Embedded, false),
        ("h", "main.tf", "", Infrastructure, false),
        ("i", "Dockerfile", "", Generic, true),
        (
            "j",
            "setup.py",
            "raise SystemExit('never run')",
            Library,
            false,
        ),
        (
            "k",
            "Cargo.toml",
            "[package]\nname='k'\nautobins=false",
            Library,
            false,
        ),
        (
            "l",
            "Cargo.toml",
            "[package]\nname='l'\n[[bin]]\nname='run'",
            Cli,
            true,
        ),
        ("m", "go.mod", "module demo", Cli, true),
        ("n", "go.mod", "module demo", Library, false),
        ("o", "package.json", "{broken", Library, false),
        ("p", "package.json", "{}", Library, false),
    ];
    for (folder, file, body, _, _) in cases {
        put(root, &format!("{folder}/package.json"), "{}");
        put(root, &format!("{folder}/{file}"), body);
    }
    put(root, "a/AndroidManifest.xml", "");
    put(root, "f/script.ld", "");
    put(root, "g/main.tf", "");
    put(root, "k/src/main.rs", "");
    put(root, "m/cmd/run/main.go", "/* license */\npackage main\n");
    put(root, "n/lib.go", "// package main\npackage mainlib\n");
    put(root, "n/main_test.go", "package main");
    let oversized = r#"{"bin":"bad"}"#.to_string() + &" ".repeat(MAX_MANIFEST_BYTES);
    put(root, "p/package.json", &oversized);
    let rows = districts(root, true);
    assert_eq!(rows.len(), cases.len());
    for (row, (folder, _, _, kind, runs)) in rows.iter().zip(cases) {
        assert_eq!(row.root, path(folder));
        assert_eq!(row.archetype, kind, "{folder}");
        assert_eq!(row.flags.contains(NodeFlags::DEPLOYABLE), runs, "{folder}");
    }
}
