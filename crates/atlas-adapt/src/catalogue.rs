//! Apply repository policy once, before passing the catalogue to workers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use atlas_walk::project::{self as files, Directory};
use serde::Deserialize;

use crate::{Catalogue, Declaration, Diagnostic, Origin, manifest};

#[derive(Deserialize)]
struct Config {
    #[serde(default)]
    adapters: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Default)]
struct Settings {
    disabled: BTreeSet<String>,
}

fn settings(atlas: &Directory) -> Result<Settings, String> {
    let Some(text) = files::config(atlas)? else {
        return Ok(Settings::default());
    };
    // A map rejects positional arrays, which Serde can decode as structs.
    let mut config = toml::from_str::<Config>(&text).map_err(|e| {
        let offset = e.span().map_or(0, |span| span.start);
        format!("invalid TOML or [adapters] settings at byte {offset}")
    })?;
    let disabled = config.adapters.remove("disabled").unwrap_or_default();
    if !config.adapters.is_empty() {
        return Err("unsupported setting in [adapters]".into());
    }
    for name in &disabled {
        if !manifest::valid_name(name) {
            return Err("expected nonblank, unpadded names in adapters.disabled".into());
        }
    }
    Ok(Settings { disabled })
}

/// Read top-level TOML manifests from the built-in adapter directory and
/// the repository's `.atlas/adapters/`. Either source can be omitted.
/// Adapters are ordered by language and name. Entry points precede edges,
/// in declaration order within each list.
pub fn load(built_in: Option<&Path>, repository: Option<&Path>) -> Catalogue {
    let mut result = Catalogue::default();
    if let Some(root) = built_in {
        match files::builtins(root) {
            Ok(dir) => result.scan(Origin::BuiltIn, &dir),
            Err(message) => result.problem(Origin::BuiltIn, ".", message),
        }
    }
    if let Some(root) = repository {
        result.with_project(root)
    } else {
        result.resolve(Settings::default())
    }
}

impl Catalogue {
    /// Doctor-only feedback for the HTTP binder. These captures are
    /// additional to the generic SDD 5.4 contract. Keep valid siblings
    /// enabled and leave packs with their own binding rules alone.
    pub fn project_http_warnings(&self) -> Vec<Diagnostic> {
        use tree_sitter::CaptureQuantifier::Zero;

        let mut warnings = Vec::new();
        for adapter in self.adapters.iter().filter(|a| a.origin == Origin::Project) {
            for (i, rule) in adapter.rules.iter().enumerate() {
                if rule.declaration != Declaration::HttpRoute {
                    continue;
                }
                let query = &rule.query;
                for pattern in 0..query.pattern_count() {
                    let missing: Vec<_> = ["target", "name"]
                        .into_iter()
                        .filter(|name| {
                            query.capture_index_for_name(name).is_none_or(|id| {
                                matches!(query.capture_quantifiers(pattern)[id as usize], Zero)
                            })
                        })
                        .map(|name| format!("@{name}"))
                        .collect();
                    if !missing.is_empty() {
                        warnings.push(Diagnostic {
                            origin: adapter.origin,
                            file: adapter.manifest.escape_default().to_string(),
                            message: format!(
                                "entry_point[{i}] {} pattern {pattern} cannot bind HTTP routes, missing {}",
                                rule.file.escape_default(), missing.join(", ")
                            ),
                        });
                    }
                }
            }
        }
        warnings
    }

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
        let Some(atlas) = files::atlas(repository)? else {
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
        match files::adapters(&atlas) {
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
