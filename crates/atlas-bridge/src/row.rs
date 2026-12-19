use std::sync::OnceLock;

use serde::Deserialize;

use crate::{BridgeError, template::validate_placeholders};

/// How an editor is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchTemplate {
    /// A URL with placeholders.
    Url(String),
    /// A program and its arguments, one placeholder-bearing string each.
    Command(Vec<String>),
    /// As `Command`, but to run inside the user's terminal (M3).
    Terminal(Vec<String>),
}

/// Whether the row has been tried against the real editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowStatus {
    Confirmed,
    Unverified,
}

/// A detection rule. Only a hint, never a launch.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Detect {
    OnPath(String),
    UrlScheme(String),
    MacApp(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    pub cli: String,
    pub mac_app: String,
    pub windows_folder: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorRow {
    pub id: String,
    pub name: String,
    pub detect: Option<Detect>,
    pub installation: Option<Installation>,
    pub template: LaunchTemplate,
    pub status: RowStatus,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    editor: Vec<Raw>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    id: String,
    name: String,
    status: RowStatus,
    detect: Option<Detect>,
    installation: Option<Installation>,
    url: Option<String>,
    command: Option<Vec<String>>,
    terminal: Option<Vec<String>>,
}

fn bad(row: &str, reason: &str) -> BridgeError {
    BridgeError::BadTemplate {
        row: row.to_string(),
        reason: reason.to_string(),
    }
}

/// Parse and validate a rows file. Errors name the row.
pub fn parse_rows(text: &str) -> Result<Vec<EditorRow>, BridgeError> {
    let file: File = toml::from_str(text).map_err(|e| bad("(file)", &e.to_string()))?;
    let mut rows: Vec<EditorRow> = Vec::new();
    for raw in file.editor {
        if rows.iter().any(|r| r.id == raw.id) {
            return Err(bad(&raw.id, "duplicate id"));
        }
        let template = match (raw.url, raw.command, raw.terminal) {
            (Some(u), None, None) => {
                if u.is_empty() {
                    return Err(bad(&raw.id, "empty url"));
                }
                validate_placeholders(&raw.id, &u)?;
                LaunchTemplate::Url(u)
            }
            (None, Some(c), None) => LaunchTemplate::Command(checked(&raw.id, c)?),
            (None, None, Some(c)) => LaunchTemplate::Terminal(checked(&raw.id, c)?),
            _ => {
                return Err(bad(
                    &raw.id,
                    "exactly one of url, command, terminal is required",
                ));
            }
        };
        rows.push(EditorRow {
            id: raw.id,
            name: raw.name,
            detect: raw.detect,
            installation: raw.installation,
            template,
            status: raw.status,
        });
    }
    Ok(rows)
}

pub(crate) fn checked(id: &str, args: Vec<String>) -> Result<Vec<String>, BridgeError> {
    match args.first() {
        None => return Err(bad(id, "empty command")),
        Some(p) if p.is_empty() => return Err(bad(id, "empty program")),
        Some(p) if p.contains('{') => return Err(bad(id, "program may not contain a placeholder")),
        _ => {}
    }
    for a in &args {
        validate_placeholders(id, a)?;
    }
    Ok(args)
}

/// The rows shipped inside Atlas.
pub fn builtin_rows() -> &'static [EditorRow] {
    static ROWS: OnceLock<Vec<EditorRow>> = OnceLock::new();
    ROWS.get_or_init(|| {
        parse_rows(include_str!("../data/editors.toml"))
            .unwrap_or_else(|e| panic!("embedded editors.toml is invalid: {e}"))
    })
}

pub fn row(id: &str) -> Option<&'static EditorRow> {
    builtin_rows().iter().find(|r| r.id == id)
}
