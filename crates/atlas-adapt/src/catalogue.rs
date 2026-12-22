//! Apply repository policy once, before passing the catalogue to workers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;

use crate::files::{self, Directory};
use crate::{Catalogue, Diagnostic, Origin, manifest};

#[derive(Deserialize)]
struct Config {
    #[serde(default)]
    adapters: Settings,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default)]
    disabled: BTreeSet<String>,
}

fn settings(atlas: &Directory) -> Result<Settings, String> {
    let Some(text) = files::config(atlas)? else {
        return Ok(Settings::default());
    };
    let config = toml::from_str::<Config>(&text).map_err(|e| {
        let offset = e.span().map_or(0, |span| span.start);
        format!("invalid TOML or [adapters] settings at byte {offset}")
    })?;
    for name in &config.adapters.disabled {
        if name.is_empty() || name.trim() != name || name.chars().any(char::is_control) {
            return Err("expected nonblank, unpadded names in adapters.disabled".into());
        }
    }
    Ok(config.adapters)
}

/// Read top-level TOML manifests from the built-in adapter directory and
/// the repository's `.atlas/adapters/`. Either source can be omitted.
/// Adapters are ordered by language and name. Entry points precede edges,
/// in declaration order within each list.
pub fn load(built_in: Option<&Path>, repository: Option<&Path>) -> Catalogue {
    let mut result = Catalogue::default();
    if let Some(root) = built_in {
        match Directory::open(root) {
            Ok(dir) => result.scan(Origin::BuiltIn, &dir),
            Err(e) => result.problem(Origin::BuiltIn, ".", files::open_error(e)),
        }
    }
    if let Some(root) = repository {
        result.with_project(root)
    } else {
        result.resolve(Settings::default())
    }
}

impl Catalogue {
    /// Consume a fresh built-in catalogue. A bad config disables project
    /// loading only. Never let a project replace a built-in by name.
    pub fn with_project(mut self, repository: &Path) -> Self {
        let settings = match self.project(repository) {
            Ok(settings) => settings,
            Err(message) => {
                self.problem(Origin::Project, ".atlas", message);
                Settings::default()
            }
        };
        self.resolve(settings)
    }

    fn project(&mut self, repository: &Path) -> Result<Settings, String> {
        let root = Directory::open(repository).map_err(files::open_error)?;
        let Some(atlas) = files::optional(root.child(".atlas"))? else {
            return Ok(Settings::default());
        };
        let settings = match settings(&atlas) {
            Ok(settings) => settings,
            Err(message) => {
                self.problem(
                    Origin::Project,
                    ".atlas/atlas.toml",
                    format!("{message}, skipping project adapters"),
                );
                return Ok(Settings::default());
            }
        };
        // A broken adapter directory must not undo an explicit opt-out.
        match files::optional(atlas.child("adapters")) {
            Ok(Some(dir)) => self.scan(Origin::Project, &dir),
            Ok(None) => {}
            Err(message) => self.problem(Origin::Project, ".atlas/adapters", message),
        }
        Ok(settings)
    }

    fn scan(&mut self, origin: Origin, dir: &Directory) {
        let names = match files::manifests(dir) {
            Ok(names) => names,
            Err(message) => return self.problem(origin, ".", message),
        };
        for name in names {
            let Some(file) = name.to_str() else {
                self.problem(
                    origin,
                    &name.as_encoded_bytes().escape_ascii().to_string(),
                    "expected a UTF-8 manifest filename".into(),
                );
                continue;
            };
            match manifest::load(origin, dir, file) {
                Ok(adapter) => self.adapters.push(adapter),
                Err(message) => self.problem(origin, &file.escape_default().to_string(), message),
            }
        }
    }

    fn problem(&mut self, origin: Origin, file: &str, message: String) {
        self.diagnostics.push(Diagnostic {
            origin,
            file: file.to_owned(),
            message,
        });
    }

    fn resolve(mut self, settings: Settings) -> Self {
        let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for adapter in self.adapters.drain(..) {
            let key = (adapter.language, adapter.name.clone());
            groups.entry(key).or_default().push(adapter);
        }
        for ((_, name), group) in groups {
            let builtins = group.iter().filter(|a| a.origin == Origin::BuiltIn).count();
            let disabled = settings.disabled.contains(&name);
            let conflict = group.len() > 1;
            for adapter in group {
                if conflict {
                    let reason = match (disabled, builtins) {
                        (true, _) => "disabled by atlas.toml",
                        (_, 1) => "built-in takes precedence",
                        _ => "no unique winner, skipping all",
                    };
                    self.problem(
                        adapter.origin,
                        &adapter.manifest.escape_default().to_string(),
                        format!("duplicate adapter name and language, {reason}"),
                    );
                }
                if !disabled && (!conflict || builtins == 1 && adapter.origin == Origin::BuiltIn) {
                    self.adapters.push(adapter);
                }
            }
        }
        self
    }
}
