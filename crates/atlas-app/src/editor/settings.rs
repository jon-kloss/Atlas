use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use atlas_api::{ApiError, EditorChoice, EditorOptions};
use atlas_bridge::{EditorRow, LaunchTemplate, Preferences, custom_editor, detected, program_path};

use super::{DEFAULT_EDITOR, builtin_rows, check_id, refused, row};

#[derive(Clone, Default)]
pub struct Settings {
    pub file: Option<PathBuf>,
    pub override_id: Option<String>,
    pub root: Arc<Mutex<Option<PathBuf>>>,
}

fn invalid(e: atlas_bridge::BridgeError) -> ApiError {
    refused(&e.to_string())
}

fn options(
    prefs: &Preferences,
    startup: Option<&str>,
    probe: impl Fn(&EditorRow) -> bool,
) -> EditorOptions {
    let custom = prefs.custom().ok().flatten();
    let mut choices: Vec<_> = builtin_rows()
        .iter()
        .chain(custom.as_ref())
        .filter(|r| !matches!(r.template, LaunchTemplate::Terminal(_)))
        .map(|r| EditorChoice {
            id: r.id.clone(),
            name: r.name.clone(),
            detected: probe(r),
        })
        .collect();
    // Stable within each group: the first detected row is the suggestion.
    choices.sort_by_key(|choice| !choice.detected);
    let saved = startup
        .or(prefs.default.as_deref())
        .filter(|id| choices.iter().any(|choice| choice.id == *id));
    EditorOptions {
        choices,
        selected: saved.unwrap_or(DEFAULT_EDITOR).to_owned(),
        configured: saved.is_some(),
        overridden: startup.is_some(),
        arguments: match custom.map(|row| row.template) {
            Some(LaunchTemplate::Command(command)) => command.into_iter().skip(1).collect(),
            _ => Vec::new(),
        },
    }
}

impl Settings {
    pub fn set_root(&self, root: PathBuf) {
        *self
            .root
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(root);
    }

    fn root(&self) -> Option<PathBuf> {
        self.root
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn read(&self) -> Result<(String, Preferences), ApiError> {
        let Some(file) = &self.file else {
            return Ok((String::new(), Preferences::default()));
        };
        let text = match fs::read_to_string(file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(_) => {
                return Err(refused(
                    "Cannot read settings.toml. Check file permissions.",
                ));
            }
        };
        let prefs = Preferences::read(&text).map_err(invalid)?;
        Ok((text, prefs))
    }

    pub fn options(&self) -> Result<EditorOptions, ApiError> {
        let (_, prefs) = self.read()?;
        let root = self.root();
        Ok(options(&prefs, self.override_id.as_deref(), |r| {
            detected(r, root.as_deref())
        }))
    }

    pub fn selected(&self) -> Result<EditorRow, ApiError> {
        if let Some(id) = &self.override_id {
            return builtin(id);
        }
        let (_, prefs) = self.read()?;
        match prefs.default.as_deref().unwrap_or(DEFAULT_EDITOR) {
            "custom" => prefs
                .custom()
                .map_err(invalid)?
                .ok_or_else(|| refused("Choose an editor.")),
            id => builtin(id),
        }
    }

    pub fn resolve_program(&self, path: &std::path::Path) -> Result<PathBuf, ApiError> {
        path.to_str()
            .filter(|_| path.is_absolute())
            .and_then(|p| program_path(p, self.root().as_deref()))
            .ok_or_else(|| refused("Choose an installed editor outside this repository."))
    }

    pub fn save(
        &self,
        id: String,
        arguments: Vec<String>,
        picked: Option<PathBuf>,
    ) -> Result<(), ApiError> {
        static WRITER: Mutex<()> = Mutex::new(());
        let _guard = WRITER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let file = self
            .file
            .as_ref()
            .ok_or_else(|| refused("No settings folder."))?;
        let (text, mut prefs) = self.read()?;
        if id == "custom" {
            let path = picked
                .or_else(|| prefs.command.first().map(PathBuf::from))
                .ok_or_else(|| refused("Choose an editor executable."))?;
            if self.resolve_program(&path)? != path {
                return Err(refused("The editor changed. Choose the executable again."));
            }
            let editor = custom_editor(&path, &arguments).map_err(invalid)?;
            if let LaunchTemplate::Command(command) = editor.template {
                prefs.command = command;
            }
        } else {
            if !arguments.is_empty() || picked.is_some() {
                return Err(refused("Only custom editors take arguments."));
            }
            builtin(&id)?;
        }
        prefs.default = Some(id);
        let body = prefs.update(&text).map_err(invalid)?;
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(file.parent().unwrap())?;
            let mut f = fs::File::create_new(&tmp)?;
            let result = f.write_all(body.as_bytes());
            drop(f);
            let result = result.and_then(|()| fs::rename(&tmp, file));
            if result.is_err() {
                let _ = fs::remove_file(&tmp);
            }
            result
        };
        write().map_err(|_| refused("Cannot save settings.toml. Check file permissions."))
    }
}

fn builtin(id: &str) -> Result<EditorRow, ApiError> {
    if check_id(id).is_ok()
        && let Some(editor) = row(id)
    {
        return Ok(editor.clone());
    }
    Err(refused("Unknown editor. Choose another editor."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_saved_values_do_not_leak_into_options() {
        let prefs = Preferences {
            command: vec!["not an editor".into(), "x".repeat(10000)],
            default: Some("x".repeat(10000)),
        };
        let list = options(&prefs, None, |_| false);
        assert!(list.arguments.is_empty());
        assert_eq!(list.selected, DEFAULT_EDITOR);
        assert!(!list.configured);
    }

    #[test]
    fn suggestions_are_stable_and_do_not_replace_a_choice() {
        let all = [
            "vscode",
            "cursor",
            "windsurf",
            "zed",
            "jetbrains",
            "sublime",
            "xcode",
            "emacs",
            "visualstudio",
        ];
        for found in [vec![], vec!["zed"], vec!["emacs", "zed", "vscode"]] {
            let probe = |row: &EditorRow| found.contains(&row.id.as_str());
            let list = options(&Preferences::default(), None, probe);
            let mut expected = all;
            expected.sort_by_key(|id| !found.contains(id));
            let ids: Vec<_> = list.choices.iter().map(|c| c.id.as_str()).collect();
            assert_eq!(ids, expected);
            assert_eq!(
                list.choices.iter().filter(|c| c.detected).count(),
                found.len()
            );
            assert!(!list.configured);
            let prefs = Preferences {
                default: Some("cursor".into()),
                ..Default::default()
            };
            let list = options(&prefs, None, probe);
            assert!(list.configured);
            assert_eq!(list.selected, "cursor");
            assert_eq!(options(&prefs, Some("zed"), probe).selected, "zed");
        }
    }
}
