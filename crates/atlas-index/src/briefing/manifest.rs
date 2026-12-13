//! What a unit's manifest says about it (story #366): its description, the
//! program and library targets it declares, and the outside packages it
//! depends on. Manifests are read as data, never run. Only `Cargo.toml`,
//! `package.json`, `pyproject.toml` and `go.mod` are read; other manifests
//! give no facts.

/// The manifests read, in the order that picks one when a folder holds
/// several.
pub const MANIFESTS: [&str; 4] = ["Cargo.toml", "package.json", "pyproject.toml", "go.mod"];

/// Which manifest a fact came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Cargo,
    Npm,
    Python,
    Go,
}

impl Kind {
    pub fn of_name(name: &[u8]) -> Option<Kind> {
        match name {
            b"Cargo.toml" => Some(Kind::Cargo),
            b"package.json" => Some(Kind::Npm),
            b"pyproject.toml" => Some(Kind::Python),
            b"go.mod" => Some(Kind::Go),
            _ => None,
        }
    }

    /// What one unit of this kind is called, and several.
    pub fn unit_words(self) -> (&'static str, &'static str) {
        match self {
            Kind::Cargo => ("crate", "crates"),
            Kind::Npm => ("package", "packages"),
            Kind::Python => ("package", "packages"),
            Kind::Go => ("module", "modules"),
        }
    }
}

/// How a target was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TargetRule {
    /// `[[bin]]` with a `path` in `Cargo.toml`.
    CargoBinPath,
    /// `[[bin]]` without a path: `src/bin/<name>.rs` or `src/main.rs`.
    CargoBinDefault,
    /// No `[[bin]]`, and `src/main.rs` exists.
    CargoMainDefault,
    /// `"bin"` in `package.json`.
    NpmBin,
    /// `[project.scripts]` or `[tool.poetry.scripts]` in `pyproject.toml`.
    PyScript,
    /// A `main.go` in the unit folder or in `cmd/<name>/`.
    GoMain,
    /// `[lib] path` in `Cargo.toml`, or `src/lib.rs`.
    CargoLib,
    /// `"main"` in `package.json`.
    NpmMain,
}

impl TargetRule {
    /// A program (true) or a library root (false).
    pub fn is_program(self) -> bool {
        !matches!(self, TargetRule::CargoLib | TargetRule::NpmMain)
    }

    /// The manifest field the rule reads.
    pub fn field(self) -> &'static str {
        match self {
            TargetRule::CargoBinPath => "[[bin]] path",
            TargetRule::CargoBinDefault => "[[bin]] name",
            TargetRule::CargoMainDefault => "[package] with src/main.rs",
            TargetRule::NpmBin => "bin",
            TargetRule::PyScript => "[project.scripts]",
            TargetRule::GoMain => "module with main.go",
            TargetRule::CargoLib => "[lib]",
            TargetRule::NpmMain => "main",
        }
    }
}

/// A target: a name and candidate paths relative to the unit folder, the
/// first that exists as a file wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub rule: TargetRule,
    pub candidates: Vec<String>,
}

/// What one manifest says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub name: Option<String>,
    /// The description and the field it was read from.
    pub description: Option<(String, &'static str)>,
    pub targets: Vec<Target>,
    /// Outside packages it depends on (not development-only), sorted and
    /// without repeats.
    pub dependencies: Vec<String>,
}

const MAX_TEXT: usize = 300;

/// Whitespace runs as one space; `None` when empty or holding control
/// characters. Not cut: descriptions are quoted, and the quote marks a cut.
fn squash(s: &str) -> Option<String> {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() || s.chars().any(char::is_control) {
        return None;
    }
    Some(s)
}

/// [`squash`] cut to `MAX_TEXT` bytes, for names.
fn clean(s: &str) -> Option<String> {
    squash(s).map(|s| super::readme::clip(&s, MAX_TEXT).0)
}

/// A relative path in a manifest, normalised: `./` dropped, backslashes
/// turned to slashes. `None` for an absolute path or one that leaves the
/// folder.
pub fn rel(path: &str) -> Option<String> {
    let p = path.trim().replace('\\', "/");
    let mut out: Vec<&str> = Vec::new();
    if p.starts_with('/') || p.contains(':') {
        return None;
    }
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => return None,
            s => out.push(s),
        }
    }
    (!out.is_empty()).then(|| out.join("/"))
}

/// Facts from a manifest of `kind`. `exists` says whether a path relative
/// to the unit folder is a file (for the defaults of Cargo and Go).
pub fn read(kind: Kind, text: &str, exists: &dyn Fn(&str) -> bool) -> Facts {
    match kind {
        Kind::Cargo => cargo(text, exists),
        Kind::Npm => npm(text),
        Kind::Python => python(text),
        Kind::Go => go(text, exists),
    }
}

fn str_of<'a>(t: &'a toml::Table, key: &str) -> Option<&'a str> {
    t.get(key).and_then(|v| v.as_str())
}

fn cargo(text: &str, exists: &dyn Fn(&str) -> bool) -> Facts {
    let Ok(t) = text.parse::<toml::Table>() else {
        return Facts::default();
    };
    let mut f = Facts::default();
    let package = t.get("package").and_then(|p| p.as_table());
    if let Some(p) = package {
        f.name = str_of(p, "name").and_then(clean);
        f.description = str_of(p, "description")
            .and_then(squash)
            .map(|d| (d, "package.description"));
    }
    let Some(name) = f.name.clone() else {
        // A virtual workspace has no targets of its own.
        f.dependencies = cargo_deps(&t);
        return f;
    };
    let bins = t.get("bin").and_then(|b| b.as_array());
    let autobins = package
        .and_then(|p| p.get("autobins"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let mut main_taken = false;
    for b in bins.into_iter().flatten().filter_map(|b| b.as_table()) {
        let bin = str_of(b, "name")
            .and_then(clean)
            .unwrap_or_else(|| name.clone());
        if let Some(p) = str_of(b, "path").and_then(rel) {
            main_taken |= p == "src/main.rs";
            f.targets.push(Target {
                name: bin,
                rule: TargetRule::CargoBinPath,
                candidates: vec![p],
            });
        } else {
            let mut c = vec![
                format!("src/bin/{bin}.rs"),
                format!("src/bin/{bin}/main.rs"),
            ];
            if bin == name {
                c.insert(0, "src/main.rs".to_string());
                main_taken = true;
            }
            f.targets.push(Target {
                name: bin,
                rule: TargetRule::CargoBinDefault,
                candidates: c,
            });
        }
    }
    if autobins && !main_taken && exists("src/main.rs") {
        f.targets.push(Target {
            name: name.clone(),
            rule: TargetRule::CargoMainDefault,
            candidates: vec!["src/main.rs".to_string()],
        });
    }
    let lib_path = t
        .get("lib")
        .and_then(|l| l.as_table())
        .and_then(|l| str_of(l, "path"))
        .and_then(rel)
        .unwrap_or_else(|| "src/lib.rs".to_string());
    f.targets.push(Target {
        name,
        rule: TargetRule::CargoLib,
        candidates: vec![lib_path],
    });
    f.dependencies = cargo_deps(&t);
    f
}

/// Names of `[dependencies]` and `[target.*.dependencies]` that are not
/// local paths, by their package name (`package = ...` renames).
fn cargo_deps(t: &toml::Table) -> Vec<String> {
    let mut out = Vec::new();
    let mut take = |deps: Option<&toml::Value>| {
        let Some(deps) = deps.and_then(|d| d.as_table()) else {
            return;
        };
        for (key, v) in deps {
            let (name, local) = match v.as_table() {
                Some(d) => (
                    str_of(d, "package").unwrap_or(key),
                    d.contains_key("path") || d.contains_key("git"),
                ),
                None => (key.as_str(), false),
            };
            if !local {
                out.extend(clean(name));
            }
        }
    };
    take(t.get("dependencies"));
    if let Some(targets) = t.get("target").and_then(|t| t.as_table()) {
        for (_, spec) in targets {
            take(spec.get("dependencies"));
        }
    }
    out.sort();
    out.dedup();
    out
}

fn npm(text: &str) -> Facts {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
    else {
        return Facts::default();
    };
    let mut f = Facts {
        name: v.get("name").and_then(|n| n.as_str()).and_then(clean),
        description: v
            .get("description")
            .and_then(|d| d.as_str())
            .and_then(squash)
            .map(|d| (d, "description")),
        ..Facts::default()
    };
    let name = f.name.clone().unwrap_or_default();
    match v.get("bin") {
        Some(serde_json::Value::String(p)) if !name.is_empty() => {
            f.targets.extend(rel(p).map(|p| Target {
                name: bare(&name).to_string(),
                rule: TargetRule::NpmBin,
                candidates: vec![p],
            }))
        }
        Some(serde_json::Value::Object(m)) => {
            for (bin, p) in m {
                if let (Some(bin), Some(p)) = (clean(bin), p.as_str().and_then(rel)) {
                    f.targets.push(Target {
                        name: bin,
                        rule: TargetRule::NpmBin,
                        candidates: vec![p],
                    });
                }
            }
        }
        _ => {}
    }
    if let Some(p) = v.get("main").and_then(|m| m.as_str()).and_then(rel)
        && !name.is_empty()
    {
        let mut c = vec![p.clone()];
        if !p.rsplit('/').next().is_some_and(|s| s.contains('.')) {
            c.push(format!("{p}.js"));
            c.push(format!("{p}/index.js"));
        }
        f.targets.push(Target {
            name: name.clone(),
            rule: TargetRule::NpmMain,
            candidates: c,
        });
    }
    if let Some(d) = v.get("dependencies").and_then(|d| d.as_object()) {
        for (k, spec) in d {
            let local = spec.as_str().is_some_and(|s| {
                s.starts_with("file:") || s.starts_with("link:") || s.starts_with("workspace:")
            });
            if !local {
                f.dependencies.extend(clean(k));
            }
        }
    }
    f.dependencies.sort();
    f.dependencies.dedup();
    f
}

/// A scoped npm name without its scope (`@scope/x` is `x`).
fn bare(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The distribution name of a PEP 508 requirement, normalised (lower case,
/// runs of `-`, `_` and `.` as one `-`).
pub fn pep508_name(req: &str) -> Option<String> {
    let end = req
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .unwrap_or(req.len());
    let raw = req[..end].trim();
    if raw.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(raw.len());
    let mut dash = false;
    for c in raw.chars() {
        if matches!(c, '-' | '_' | '.') {
            dash = true;
        } else {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c.to_ascii_lowercase());
        }
    }
    Some(out)
}

fn python(text: &str) -> Facts {
    let Ok(t) = text.parse::<toml::Table>() else {
        return Facts::default();
    };
    let mut f = Facts::default();
    let project = t.get("project").and_then(|p| p.as_table());
    let poetry = t
        .get("tool")
        .and_then(|t| t.get("poetry"))
        .and_then(|p| p.as_table());
    f.name = project
        .and_then(|p| str_of(p, "name"))
        .or_else(|| poetry.and_then(|p| str_of(p, "name")))
        .and_then(clean);
    f.description = project
        .and_then(|p| str_of(p, "description"))
        .and_then(squash)
        .map(|d| (d, "project.description"))
        .or_else(|| {
            poetry
                .and_then(|p| str_of(p, "description"))
                .and_then(squash)
                .map(|d| (d, "tool.poetry.description"))
        });
    let scripts = project
        .and_then(|p| p.get("scripts"))
        .or_else(|| poetry.and_then(|p| p.get("scripts")))
        .and_then(|s| s.as_table());
    for (name, spec) in scripts.into_iter().flatten() {
        let (Some(name), Some(spec)) = (clean(name), spec.as_str()) else {
            continue;
        };
        let module = spec.split(':').next().unwrap_or("").trim();
        if module.is_empty() || !module.split('.').all(|s| !s.is_empty()) {
            continue;
        }
        let p = module.replace('.', "/");
        f.targets.push(Target {
            name,
            rule: TargetRule::PyScript,
            candidates: vec![
                format!("{p}.py"),
                format!("{p}/__init__.py"),
                format!("src/{p}.py"),
                format!("src/{p}/__init__.py"),
            ],
        });
    }
    for r in project
        .and_then(|p| p.get("dependencies"))
        .and_then(|d| d.as_array())
        .into_iter()
        .flatten()
        .filter_map(|r| r.as_str())
    {
        f.dependencies.extend(pep508_name(r));
    }
    for (k, _) in poetry
        .and_then(|p| p.get("dependencies"))
        .and_then(|d| d.as_table())
        .into_iter()
        .flatten()
    {
        if k != "python" {
            f.dependencies.extend(pep508_name(k));
        }
    }
    f.dependencies.sort();
    f.dependencies.dedup();
    f
}

fn go(text: &str, exists: &dyn Fn(&str) -> bool) -> Facts {
    let mut f = Facts::default();
    let mut in_require = false;
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        if let Some(rest) = line.strip_prefix("module ") {
            f.name = clean(rest.trim().trim_matches('"'));
        } else if line == "require (" {
            in_require = true;
        } else if in_require && line == ")" {
            in_require = false;
        } else if in_require || line.starts_with("require ") {
            let spec = line.strip_prefix("require ").unwrap_or(line);
            if let Some(m) = spec.split_whitespace().next() {
                f.dependencies.extend(clean(m.trim_matches('"')));
            }
        }
    }
    if exists("main.go") {
        let name = f.name.as_deref().map(bare).unwrap_or("main").to_string();
        f.targets.push(Target {
            name,
            rule: TargetRule::GoMain,
            candidates: vec!["main.go".to_string()],
        });
    }
    f.dependencies.sort();
    f.dependencies.dedup();
    f
}

/// Go programs under `cmd/<name>/main.go`, from the unit's file paths
/// relative to its folder.
pub fn go_cmd_targets<'a>(rel_files: impl Iterator<Item = &'a str>) -> Vec<Target> {
    let mut out: Vec<Target> = rel_files
        .filter_map(|p| {
            let rest = p.strip_prefix("cmd/")?;
            let (name, file) = rest.split_once('/')?;
            (file == "main.go").then(|| Target {
                name: name.to_string(),
                rule: TargetRule::GoMain,
                candidates: vec![p.to_string()],
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> bool {
        false
    }

    #[test]
    fn cargo_bins_lib_description_and_dependencies() {
        let t = r#"
[package]
name = "rg"
description = "A  line-oriented\nsearch tool."
[[bin]]
name = "rg"
path = "crates/core/main.rs"
[dependencies]
serde = "1"
local = { path = "../local" }
renamed = { package = "real", version = "1" }
[target.'cfg(windows)'.dependencies]
winapi = "0.3"
[dev-dependencies]
tempfile = "3"
"#;
        let f = read(Kind::Cargo, t, &none);
        assert_eq!(f.name.as_deref(), Some("rg"));
        assert_eq!(
            f.description,
            Some(("A line-oriented search tool.".into(), "package.description"))
        );
        assert_eq!(f.targets[0].rule, TargetRule::CargoBinPath);
        assert_eq!(f.targets[0].candidates, ["crates/core/main.rs"]);
        assert_eq!(f.targets[1].rule, TargetRule::CargoLib);
        assert_eq!(f.dependencies, ["real", "serde", "winapi"]);
    }

    #[test]
    fn cargo_default_main_only_when_the_file_exists() {
        let t = "[package]\nname = \"x\"\n";
        let f = read(Kind::Cargo, t, &|p| p == "src/main.rs");
        assert_eq!(f.targets[0].rule, TargetRule::CargoMainDefault);
        let f = read(Kind::Cargo, t, &none);
        assert_eq!(f.targets.len(), 1);
        assert_eq!(f.targets[0].rule, TargetRule::CargoLib);
    }

    #[test]
    fn a_virtual_workspace_has_no_targets() {
        let f = read(Kind::Cargo, "[workspace]\nmembers = [\"a\"]\n", &none);
        assert!(f.targets.is_empty());
        assert_eq!(f.name, None);
    }

    #[test]
    fn npm_bin_main_and_dependencies() {
        let t = r#"{"name":"@s/web","description":"Web app","bin":{"web":"./bin/web.js"},"main":"lib/index","dependencies":{"react":"18","local":"file:../x","w":"workspace:*"},"devDependencies":{"jest":"1"}}"#;
        let f = read(Kind::Npm, t, &none);
        assert_eq!(f.description, Some(("Web app".into(), "description")));
        assert_eq!(f.targets[0].candidates, ["bin/web.js"]);
        assert_eq!(f.targets[1].rule, TargetRule::NpmMain);
        assert_eq!(
            f.targets[1].candidates,
            ["lib/index", "lib/index.js", "lib/index/index.js"]
        );
        assert_eq!(f.dependencies, ["react"]);
        let f = read(Kind::Npm, r#"{"name":"@s/cli","bin":"cli.js"}"#, &none);
        assert_eq!(f.targets[0].name, "cli");
        // No name: no target to name in a sentence.
        let f = read(Kind::Npm, r#"{"bin":"cli.js","main":"x.js"}"#, &none);
        assert!(f.targets.is_empty());
        // Descriptions are not cut here; the quote marks a cut.
        let long = "x".repeat(500);
        let f = read(
            Kind::Npm,
            &format!(r#"{{"name":"a","description":"{long}"}}"#),
            &none,
        );
        assert_eq!(f.description.unwrap().0.len(), 500);
    }

    #[test]
    fn python_scripts_and_dependencies() {
        let t = r#"
[project]
name = "tools"
description = "Helper tools"
dependencies = ["Requests>=2", "typing_extensions; python_version<'3.9'"]
[project.scripts]
tools = "tools.main:run"
"#;
        let f = read(Kind::Python, t, &none);
        assert_eq!(
            f.description,
            Some(("Helper tools".into(), "project.description"))
        );
        assert_eq!(f.targets[0].candidates[0], "tools/main.py");
        assert_eq!(f.dependencies, ["requests", "typing-extensions"]);
    }

    #[test]
    fn go_module_requires_and_main() {
        let t = "module example.com/a/tool\n\nrequire (\n\tgithub.com/x/y v1.0.0 // indirect\n)\nrequire golang.org/z v0.1.0\n";
        let f = read(Kind::Go, t, &|p| p == "main.go");
        assert_eq!(f.name.as_deref(), Some("example.com/a/tool"));
        assert_eq!(f.dependencies, ["github.com/x/y", "golang.org/z"]);
        assert_eq!(f.targets[0].name, "tool");
        let cmds = go_cmd_targets(["cmd/b/main.go", "cmd/a/main.go", "cmd/a/x.go"].into_iter());
        assert_eq!(
            cmds.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn rel_refuses_paths_that_leave_the_folder() {
        assert_eq!(rel("./src/x.rs").as_deref(), Some("src/x.rs"));
        assert_eq!(rel("../x"), None);
        assert_eq!(rel("/abs"), None);
        assert_eq!(rel("C:\\x"), None);
    }
}
