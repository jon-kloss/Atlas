//! Target and package evidence from bounded, inert manifest data.

use atlas_core::RepoPath;
use serde_json::Value as Json;
use toml::Value;

use super::{Archetype, Facts};
use crate::ManifestKind;
use crate::units::cmake_target;

impl Facts {
    pub(super) fn manifest(
        &mut self,
        path: &RepoPath,
        kind: ManifestKind,
        text: impl FnOnce() -> Option<String>,
    ) {
        use ManifestKind::*;
        match kind {
            GodotProject | UnityProject | UnrealProject => {
                self.runs(path, "engine project");
                self.target(Archetype::Game, path, "engine project");
            }
            GoMod => self.go_module = true,
            PackageJson => {
                if let Some(s) = text()
                    && let Ok(t) = serde_json::from_str::<Json>(s.trim_start_matches('\u{feff}'))
                {
                    self.npm(path, &t);
                }
            }
            CargoToml | PyProject => {
                if let Some(s) = text()
                    && let Ok(t) = s.parse::<toml::Table>()
                {
                    if kind == CargoToml {
                        self.cargo(path, &t);
                    } else {
                        self.python(path, &t);
                    }
                }
            }
            CMake => {
                if let Some((_, true)) = text().and_then(|s| cmake_target(&s)) {
                    self.binary(path, "add_executable");
                }
            }
            CsProj | PomXml | BuildGradle | SetupPy | Submodule => {}
        }
    }

    fn npm(&mut self, path: &RepoPath, t: &Json) {
        let nonempty = |v: &Json| v.as_str().is_some_and(|s| !s.trim().is_empty());
        if let Some(bin) = t.get("bin")
            && (nonempty(bin) || bin.as_object().is_some_and(|m| m.values().any(nonempty)))
        {
            self.binary(path, "bin");
        }
        if t.pointer("/scripts/start").is_some_and(nonempty) {
            self.runs(path, "scripts.start");
        }
        if let Some(deps) = t.get("dependencies").and_then(Json::as_object) {
            for (name, version) in deps {
                if nonempty(version) {
                    self.package(path, name);
                }
            }
        }
    }

    fn cargo(&mut self, path: &RepoPath, t: &toml::Table) {
        let Some(pkg) = t.get("package").and_then(Value::as_table) else {
            return;
        };
        self.cargo_auto = pkg.get("autobins").and_then(Value::as_bool) != Some(false);
        if let Some(bins) = t.get("bin").and_then(Value::as_array)
            && bins.iter().any(|b| {
                b.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
            })
        {
            self.binary(path, "[[bin]]");
        }
        if let Some(deps) = t.get("dependencies").and_then(Value::as_table) {
            for (name, dep) in deps {
                let package = dep.get("package").and_then(Value::as_str).unwrap_or(name);
                self.package(path, package);
            }
        }
    }

    fn python(&mut self, path: &RepoPath, t: &toml::Table) {
        let project = t.get("project");
        let poetry = t.get("tool").and_then(|tool| tool.get("poetry"));
        for section in [project, poetry].into_iter().flatten() {
            if let Some(scripts) = section.get("scripts").and_then(Value::as_table)
                && scripts
                    .values()
                    .any(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
            {
                self.binary(path, "scripts");
            }
        }
        if let Some(deps) = project
            .and_then(|p| p.get("dependencies"))
            .and_then(Value::as_array)
        {
            for dep in deps.iter().filter_map(Value::as_str) {
                let name = dep
                    .trim_start()
                    .split(['[', ' ', '<', '>', '=', '~', '!', ';', '@'])
                    .next();
                if let Some(name) = name {
                    self.package(path, &name.to_ascii_lowercase());
                }
            }
        }
        if let Some(deps) = poetry
            .and_then(|p| p.get("dependencies"))
            .and_then(Value::as_table)
        {
            for name in deps.keys() {
                self.package(path, &name.to_ascii_lowercase());
            }
        }
    }
}

pub(super) fn cargo_bin(rel: &[u8]) -> bool {
    if rel == b"src/main.rs" {
        return true;
    }
    let Some(bin) = rel.strip_prefix(b"src/bin/") else {
        return false;
    };
    let name = bin
        .strip_suffix(b"/main.rs")
        .or_else(|| bin.strip_suffix(b".rs"));
    name.is_some_and(|n| !n.is_empty() && !n.starts_with(b".") && !n.contains(&b'/'))
}

fn skip_go_trivia(text: &str) -> &str {
    let mut s = text.trim_start();
    loop {
        if let Some(comment) = s.strip_prefix("//") {
            s = comment
                .split_once('\n')
                .map_or("", |(_, rest)| rest.trim_start());
        } else if let Some(comment) = s.strip_prefix("/*") {
            s = comment
                .split_once("*/")
                .map_or("", |(_, rest)| rest.trim_start());
        } else {
            return s;
        }
    }
}

/// Comments can separate the two tokens of the package clause.
pub(super) fn go_main(text: &str) -> bool {
    let code = skip_go_trivia(text.trim_start_matches('\u{feff}'));
    let Some(rest) = code.strip_prefix("package") else {
        return false;
    };
    let name = skip_go_trivia(rest);
    name.len() < rest.len()
        && name.strip_prefix("main").is_some_and(|tail| {
            tail.is_empty()
                || tail.starts_with(char::is_whitespace)
                || tail.starts_with(';')
                || tail.starts_with("//")
                || tail.starts_with("/*")
        })
}
