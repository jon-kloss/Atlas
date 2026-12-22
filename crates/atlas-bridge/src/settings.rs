//! Personal settings only. Never read an editor command from .atlas.
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{BridgeError, Detect, EditorRow, LaunchTemplate, RowStatus, row, template};

fn bad(reason: &str) -> BridgeError {
    BridgeError::BadTemplate {
        row: "custom".into(),
        reason: reason.into(),
    }
}

/// Only literal editor switches and location arguments. The program is
/// chosen separately with the native file picker, never supplied by IPC.
pub fn check_arguments(args: &[String]) -> Result<(), BridgeError> {
    if args.len() > 32 || args.iter().map(String::len).sum::<usize>() > 1024 {
        return Err(bad("too many or too long arguments"));
    }
    let mut paths = 0;
    for arg in args {
        template::validate_placeholders("custom", arg)?;
        match arg.as_str() {
            "{path}" | "{path}:{line}" | "{path}:{line}:{column}" => paths += 1,
            "{line}" | "{column}" | "+{line}" | "+{line}:{column}" | "--line" | "--column"
            | "--goto" | "-g" | "-n" | "--reuse-window" | "--new-window" | "--" | "/Edit" => {}
            _ => return Err(bad("use one supported switch or location per argument")),
        }
    }
    if paths != 1 {
        return Err(bad("include {path} exactly once"));
    }
    Ok(())
}

pub fn custom_editor(program: &Path, args: &[String]) -> Result<EditorRow, BridgeError> {
    check_arguments(args)?;
    let path = program.to_str().ok_or_else(|| bad("invalid editor path"))?;
    if !program.is_absolute() || path.contains(['{', '}', '\0']) {
        return Err(bad("choose an absolute editor path without braces"));
    }
    let name = program
        .file_stem()
        .and_then(|n| n.to_str())
        .ok_or_else(|| bad("choose an editor executable"))?;
    if name.len() > 128 || name.chars().any(char::is_control) {
        return Err(bad("choose an editor with a short, printable name"));
    }
    match name.to_ascii_lowercase().as_str() {
        "sh" | "bash" | "zsh" | "dash" | "fish" | "ksh" | "cmd" | "powershell" | "pwsh" | "env"
        | "python" | "python3" | "node" | "ruby" | "perl" | "wscript" | "cscript" => {
            return Err(bad("choose an editor, not a shell or interpreter"));
        }
        _ => {}
    }
    let mut command = vec![path.to_owned()];
    command.extend_from_slice(args);
    Ok(EditorRow {
        id: "custom".into(),
        name: name.to_owned(),
        detect: Some(Detect::OnPath(path.to_owned())),
        installation: None,
        template: LaunchTemplate::Command(row::checked("custom", command)?),
        status: RowStatus::Unverified,
    })
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub default: Option<String>,
    pub command: Vec<String>,
}

impl Preferences {
    pub fn read(text: &str) -> Result<Self, BridgeError> {
        let mut settings = text
            .parse::<toml::Table>()
            .map_err(|_| bad("invalid settings.toml"))?;
        match settings.remove("editors") {
            Some(value) => value.try_into().map_err(|_| bad("invalid editor settings")),
            None => Ok(Self::default()),
        }
    }

    pub fn custom(&self) -> Result<Option<EditorRow>, BridgeError> {
        match self.command.split_first() {
            Some((path, args)) => custom_editor(Path::new(path), args).map(Some),
            None => Ok(None),
        }
    }

    pub fn update(&self, text: &str) -> Result<String, BridgeError> {
        let mut settings = text
            .parse::<toml::Table>()
            .map_err(|_| bad("invalid settings.toml"))?;
        let mut editors = match settings.remove("editors") {
            Some(toml::Value::Table(table)) => table,
            Some(_) => return Err(bad("invalid editor settings")),
            None => toml::Table::new(),
        };
        let fields = toml::Table::try_from(self).map_err(|_| bad("invalid editor settings"))?;
        editors.extend(fields);
        settings.insert("editors".into(), toml::Value::Table(editors));
        toml::to_string(&settings).map_err(|_| bad("cannot save settings.toml"))
    }
}
