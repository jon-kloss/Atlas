use std::fs;
use std::path::Path;

use atlas_walk::units::{MAX_MANIFEST_BYTES, disk_reader};
use atlas_walk::{
    FileEntry, ManifestKind, Parent, Unit, WalkOptions, build_tree, discover_units, walk,
};

fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn units_of(root: &Path) -> (Vec<FileEntry>, Vec<Unit>) {
    let files = walk(&WalkOptions::new(root)).files;
    let units = discover_units(&files, "repo", &disk_reader(root));
    (files, units)
}

fn one(rel: &str, body: &str) -> (ManifestKind, String) {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), rel, body);
    let (_, u) = units_of(d.path());
    assert_eq!(u.len(), 1, "{rel}: {u:?}");
    (u[0].manifest, u[0].name.clone())
}

#[test]
fn each_manifest_kind_names_its_unit() {
    use ManifestKind::*;
    let cases: &[(&str, &str, ManifestKind, &str)] = &[
        (
            "a/package.json",
            r#"{"name":"@s/web"}"#,
            PackageJson,
            "@s/web",
        ),
        (
            "a/Cargo.toml",
            "[package]\nname=\"core-x\"\n",
            CargoToml,
            "core-x",
        ),
        (
            "a/go.mod",
            "// c\nmodule github.com/o/svc // x\ngo 1.22\n",
            GoMod,
            "svc",
        ),
        ("a/App.Server.csproj", "<Project/>", CsProj, "App.Server"),
        (
            "a/pom.xml",
            "<project><parent><artifactId>par</artifactId></parent><!-- <artifactId>c</artifactId> --><artifactId>svc-j</artifactId><dependencies><dependency><artifactId>dep</artifactId></dependency></dependencies></project>",
            PomXml,
            "svc-j",
        ),
        ("a/build.gradle", "", BuildGradle, "a"),
        ("a/build.gradle.kts", "", BuildGradle, "a"),
        (
            "a/pyproject.toml",
            "[project]\nname=\"pp\"\n",
            PyProject,
            "pp",
        ),
        (
            "a/pyproject.toml",
            "[tool.poetry]\nname=\"po\"\n",
            PyProject,
            "po",
        ),
        ("a/setup.py", "raise SystemExit('never run')", SetupPy, "a"),
        (
            "a/CMakeLists.txt",
            "# add_library(no)\nPROJECT(Eng LANGUAGES CXX)\nadd_executable(Eng main.cpp)\n",
            CMake,
            "Eng",
        ),
        (
            "a/project.godot",
            "[application]\nconfig/name=\"Space Game\"\n",
            GodotProject,
            "Space Game",
        ),
        ("a/Ship.uproject", "{}", UnrealProject, "Ship"),
    ];
    for (rel, body, kind, name) in cases {
        assert_eq!(one(rel, body), (*kind, name.to_string()), "{rel}");
    }
}

#[test]
fn unity_unit_is_the_parent_of_project_settings() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "game/ProjectSettings/ProjectVersion.txt",
        "m_EditorVersion: 6000",
    );
    put(d.path(), "other/ProjectVersion.txt", "x");
    let (_, u) = units_of(d.path());
    assert_eq!(u.len(), 1);
    assert_eq!(
        (
            u[0].root.display().to_string(),
            u[0].manifest,
            u[0].name.as_str()
        ),
        ("game".into(), ManifestKind::UnityProject, "game")
    );
}

#[test]
fn name_edge_cases() {
    assert_eq!(
        one("a/go.mod", "module example.com/acme/billing/v3\n").1,
        "billing"
    );
    assert_eq!(one("a/go.mod", "module (\n)\n").1, "a");
    assert_eq!(
        one(
            "a/CMakeLists.txt",
            "project(\"Space Game\")\nadd_library(x x.c)"
        )
        .1,
        "Space Game"
    );
    assert_eq!(
        one("a/CMakeLists.txt", "project(${N})\nadd_library(x x.c)").1,
        "a"
    );
    assert_eq!(one("a/package.json", r#"{"name":"a\n\u001b[2Jb"}"#).1, "a");
}

#[test]
fn cmake_without_targets_is_not_a_unit() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "CMakeLists.txt",
        "project(x)\nadd_subdirectory(a)\n",
    );
    assert!(units_of(d.path()).1.is_empty());
}

#[test]
fn several_manifests_make_one_unit_named_by_the_first() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "p/Cargo.toml", "[package]\nname=\"rs\"\n");
    put(d.path(), "p/package.json", r#"{"name":"js"}"#);
    put(d.path(), "p/pyproject.toml", "[project]\nname=\"py\"\n");
    let (_, u) = units_of(d.path());
    assert_eq!(u.len(), 1);
    assert_eq!(
        (u[0].manifest, u[0].name.as_str()),
        (ManifestKind::PackageJson, "js")
    );
}

#[test]
fn broken_and_oversized_manifests_fall_back_to_the_folder_name() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "bad_json/package.json", "{not json");
    put(d.path(), "bad_toml/Cargo.toml", "[package\nname=");
    put(d.path(), "noname/package.json", "{}");
    put(
        d.path(),
        "big/package.json",
        &format!(
            r#"{{"name":"big","x":"{}"}}"#,
            "a".repeat(MAX_MANIFEST_BYTES)
        ),
    );
    put(
        d.path(),
        "long/package.json",
        &format!(r#"{{"name":"{}"}}"#, "é".repeat(300)),
    );
    put(d.path(), "package.json", "{}");
    let (_, u) = units_of(d.path());
    let names: Vec<_> = u.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(names[0], "repo", "root unit takes the repository name");
    assert_eq!(&names[1..4], ["bad_json", "bad_toml", "big"]);
    assert!(
        u[4].name.len() <= 200
            && u[4].name.starts_with('é')
            && u[4].name.is_char_boundary(u[4].name.len())
    );
    assert_eq!(names[5], "noname");
}

#[test]
fn virtual_workspace_root_is_not_a_unit_but_members_are() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "Cargo.toml",
        "[workspace]\nmembers=[\"crates/*\"]\n",
    );
    put(d.path(), "crates/a/Cargo.toml", "[package]\nname=\"a\"\n");
    put(d.path(), "crates/b/Cargo.toml", "[package]\nname=\"b\"\n");
    let (_, u) = units_of(d.path());
    let names: Vec<_> = u.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
}

fn path_parent(t: &atlas_walk::Tree, files: &[FileEntry], rel: &str) -> String {
    let i = files
        .iter()
        .position(|f| f.rel_path == Path::new(rel))
        .unwrap();
    describe(t, t.file_parent[i])
}

fn describe(t: &atlas_walk::Tree, p: Parent) -> String {
    match p {
        Parent::None => "-".into(),
        Parent::Unit(i) => format!("unit:{}", t.units[i].name),
        Parent::Module(i) => format!("mod:{}", t.modules[i].path.display()),
    }
}

fn nested_fixture(d: &Path) {
    put(d, "Cargo.toml", "[package]\nname=\"outer\"\n");
    put(d, "src/lib.rs", "");
    put(d, "src/deep/x.rs", "");
    put(d, "inner/Cargo.toml", "[package]\nname=\"inner\"\n");
    put(d, "inner/src/lib.rs", "");
    put(d, "tools/pk/package.json", r#"{"name":"pk"}"#);
    put(d, "tools/pk/index.js", "");
    put(d, "tools/pk/sub/package.json", r#"{"name":"sub"}"#);
    put(d, "tools/pk/sub/a.js", "");
    put(d, "tools/readme.md", "");
}

#[test]
fn nesting_gives_inner_units_their_own_files() {
    let d = tempfile::tempdir().unwrap();
    nested_fixture(d.path());
    let (files, units) = units_of(d.path());
    let t = build_tree(&files, &units);
    let names: Vec<_> = t.units.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(names, ["outer", "inner", "pk", "sub"]);
    assert_eq!(path_parent(&t, &files, "Cargo.toml"), "unit:outer");
    assert_eq!(path_parent(&t, &files, "src/lib.rs"), "mod:src");
    assert_eq!(path_parent(&t, &files, "src/deep/x.rs"), "mod:src/deep");
    assert_eq!(path_parent(&t, &files, "inner/Cargo.toml"), "unit:inner");
    assert_eq!(path_parent(&t, &files, "inner/src/lib.rs"), "mod:inner/src");
    assert_eq!(path_parent(&t, &files, "tools/pk/sub/a.js"), "unit:sub");
    assert_eq!(path_parent(&t, &files, "tools/pk/index.js"), "unit:pk");
    let unit_of = |rel: &str| {
        let i = files
            .iter()
            .position(|f| f.rel_path == Path::new(rel))
            .unwrap();
        t.file_unit[i].map(|u| t.units[u].name.clone())
    };
    assert_eq!(unit_of("src/lib.rs").as_deref(), Some("outer"));
    assert_eq!(unit_of("inner/src/lib.rs").as_deref(), Some("inner"));
    // Units are parented by the enclosing unit's chain, or nothing.
    let up = |n: &str| {
        describe(
            &t,
            t.unit_parent[t.units.iter().position(|u| u.name == n).unwrap()],
        )
    };
    assert_eq!(up("outer"), "-");
    assert_eq!(up("inner"), "unit:outer");
    assert_eq!(up("pk"), "mod:tools");
    assert_eq!(up("sub"), "unit:pk");
}

#[test]
fn files_outside_units_have_no_unit_and_directories_are_modules() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "top.txt", "");
    put(d.path(), "docs/guide/a.md", "");
    put(d.path(), "pkg/package.json", r#"{"name":"pkg"}"#);
    put(d.path(), "pkg/src/b.js", "");
    let (files, units) = units_of(d.path());
    let t = build_tree(&files, &units);
    assert_eq!(path_parent(&t, &files, "top.txt"), "-");
    assert_eq!(path_parent(&t, &files, "docs/guide/a.md"), "mod:docs/guide");
    let m = |p: &str| {
        t.modules
            .iter()
            .find(|m| m.path.as_bytes() == p.as_bytes())
            .unwrap()
    };
    assert_eq!(describe(&t, m("docs/guide").parent), "mod:docs");
    assert_eq!(describe(&t, m("docs").parent), "-");
    assert_eq!(m("docs").unit, None);
    assert_eq!(describe(&t, m("pkg/src").parent), "unit:pkg");
    assert!(t.modules.iter().all(|m| m.path.as_bytes() != b"pkg"));
    assert!(t.modules.windows(2).all(|w| w[0].path < w[1].path));
}

#[test]
fn root_unit_keeps_what_inner_units_do_not_claim() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "package.json",
        r#"{"name":"mono","workspaces":["p/*"]}"#,
    );
    put(d.path(), "p/a/package.json", r#"{"name":"a"}"#);
    put(d.path(), "p/a/i.js", "");
    put(d.path(), "scripts/x.js", "");
    let (files, units) = units_of(d.path());
    let t = build_tree(&files, &units);
    assert_eq!(path_parent(&t, &files, "scripts/x.js"), "mod:scripts");
    let m = t
        .modules
        .iter()
        .find(|m| m.path.as_bytes() == b"scripts")
        .unwrap();
    assert_eq!(describe(&t, m.parent), "unit:mono");
    let a = t.units.iter().position(|u| u.name == "a").unwrap();
    // `p` holds only the nested unit, so it becomes a module of the root unit.
    assert_eq!(describe(&t, t.unit_parent[a]), "mod:p");
}

#[test]
fn output_does_not_depend_on_input_order() {
    let d = tempfile::tempdir().unwrap();
    nested_fixture(d.path());
    let (files, _) = units_of(d.path());
    let read = disk_reader(d.path());
    let a = discover_units(&files, "repo", &read);
    let mut rev = files.clone();
    rev.reverse();
    rev.rotate_left(3);
    let b = discover_units(&rev, "repo", &read);
    assert_eq!(a, b);
    let (ta, tb) = (build_tree(&files, &a), build_tree(&rev, &b));
    assert_eq!(
        (&ta.units, &ta.unit_parent, &ta.modules),
        (&tb.units, &tb.unit_parent, &tb.modules)
    );
    for (i, f) in files.iter().enumerate() {
        let j = rev.iter().position(|g| g.rel_path == f.rel_path).unwrap();
        assert_eq!(
            (ta.file_parent[i], ta.file_unit[i]),
            (tb.file_parent[j], tb.file_unit[j])
        );
    }
}

#[test]
fn manifest_symlinks_are_not_followed() {
    #[cfg(unix)]
    {
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        put(outside.path(), "package.json", r#"{"name":"leak"}"#);
        fs::create_dir(d.path().join("p")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("package.json"),
            d.path().join("p/package.json"),
        )
        .unwrap();
        let (_, u) = units_of(d.path());
        assert!(u.is_empty(), "{u:?}");
        assert!(
            disk_reader(d.path())(&atlas_core::RepoPath::try_from("p/package.json").unwrap())
                .is_none()
        );
    }
}

#[test]
fn every_manifest_kind_caps_the_name() {
    use atlas_walk::units::MAX_NAME_BYTES;
    let long = "a".repeat(100_000);
    let multi = "é".repeat(1000); // 2 bytes each: the cut must stay on a boundary
    let cases = |n: &str| -> Vec<(&'static str, String)> {
        vec![
            ("a/package.json", format!(r#"{{"name":"{n}"}}"#)),
            ("a/Cargo.toml", format!("[package]\nname = \"{n}\"\n")),
            ("a/pyproject.toml", format!("[project]\nname = \"{n}\"\n")),
            (
                "a/pyproject.toml",
                format!("[tool.poetry]\nname = \"{n}\"\n"),
            ),
            ("a/go.mod", format!("module example.com/{n}\n")),
            (
                "a/pom.xml",
                format!("<project><artifactId>{n}</artifactId></project>"),
            ),
            ("a/project.godot", format!("config/name=\"{n}\"\n")),
            (
                "a/CMakeLists.txt",
                format!("project({n})\nadd_library(x x.c)"),
            ),
            ("a/x.csproj", String::new()),
        ]
    };
    for n in [&long, &multi] {
        for (rel, body) in cases(n) {
            // File and folder names are limited by the file system, so they use a shorter stem.
            let stem: String = n.chars().take(120).collect();
            let (_, name) = one(&rel.replace("x.csproj", &format!("{stem}.csproj")), &body);
            assert!(name.len() <= MAX_NAME_BYTES, "{rel}: {} bytes", name.len());
            let want = if rel.ends_with(".csproj") {
                1
            } else {
                MAX_NAME_BYTES - 1
            };
            assert!(name.len() >= want, "{rel}: cut too short");
        }
    }
    // Names of folders and of unnamed manifests fall back to a capped folder name.
    let (_, name) = one(&format!("{}/build.gradle", "b".repeat(250)), "");
    assert!(name.len() <= MAX_NAME_BYTES);
}

/// Builds an example and returns its executable, as cargo reports it (the
/// build folder is configurable, so no path is guessed).
fn example(name: &str) -> std::path::PathBuf {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = std::process::Command::new(cargo)
        .args(["build", "-q", "-p", "atlas-walk", "--example", name])
        .args(["--message-format", "json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "cannot build example {name}");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["reason"] == "compiler-artifact" && v["target"]["name"] == name)
        .find_map(|v| v["executable"].as_str().map(std::path::PathBuf::from))
        .unwrap_or_else(|| panic!("cargo reported no executable for {name}"))
}

#[test]
fn examples_reject_a_missing_folder() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("nope");
    let file = d.path().join("f.txt");
    fs::write(&file, "x").unwrap();
    for ex in ["units", "walk", "detect_report"] {
        let bin = example(ex);
        for bad in [&missing, &file] {
            let o = std::process::Command::new(&bin).arg(bad).output().unwrap();
            assert!(!o.status.success(), "{ex} accepted {bad:?}");
            assert!(!o.stderr.is_empty(), "{ex}: no message for {bad:?}");
        }
        let ok = std::process::Command::new(&bin)
            .arg(d.path())
            .output()
            .unwrap();
        assert!(ok.status.success(), "{ex} refused a real folder");
    }
}
