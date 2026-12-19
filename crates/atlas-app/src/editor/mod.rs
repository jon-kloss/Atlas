//! "Open in editor" (#146, SDD 13.2): from a file or symbol node to a launch.
//!
//! The page sends a node id (and, from the code panel, a line and column),
//! never a path. The path comes from the graph, is resolved and checked to be
//! inside the repository root ([`crate::files::resolve`], SDD 20), rendered
//! through the editor row (`atlas-bridge`) and handed to a
//! [`Launcher`]. Nothing here starts a program itself: tests hand in the
//! recording launcher.
//!
//! A startup override takes priority over personal settings. The VS Code
//! route stays available even if installation detection is inconclusive.

mod settings;
pub use settings::Settings;

use std::path::PathBuf;
use std::sync::Arc;

use atlas_api::overview::Overview;
use atlas_api::{ApiError, ErrorCode};
use atlas_bridge::{LaunchTemplate, Launcher, SystemLauncher, Target, builtin_rows, render, row};

use crate::api::NodePaths;
use crate::files::resolve::resolve;

/// The environment variable that names the editor.
pub const EDITOR_ENV: &str = "ATLAS_EDITOR";

/// The editor used when nothing names one.
pub const DEFAULT_EDITOR: &str = "vscode";

/// What the page is told when the launch fails (SDD 17.3): one plain
/// sentence and one next step.
#[must_use]
pub fn launch_failed(editor_name: &str) -> String {
    format!("Could not open {editor_name}. Is it installed?")
}

/// A launcher shared by the commands. Tauri's state holds one of these when
/// a test or a later story wants to replace the system launcher.
pub type SharedLauncher = Arc<dyn Launcher + Send + Sync>;

/// The ids Atlas can start, for the message of an unknown id. Rows that need
/// a terminal are not offered before M3.
fn usable_ids() -> Vec<&'static str> {
    builtin_rows()
        .iter()
        .filter(|r| !matches!(r.template, LaunchTemplate::Terminal(_)))
        .map(|r| r.id.as_str())
        .collect()
}

/// `id` if it names a row Atlas can start, else a message that lists the ids.
///
/// # Errors
/// The unknown or unsupported id, with the accepted ids.
pub fn check_id(id: &str) -> Result<String, String> {
    let id = id.trim().to_ascii_lowercase();
    let ok = row(&id).is_some_and(|r| !matches!(r.template, LaunchTemplate::Terminal(_)));
    if ok {
        Ok(id)
    } else {
        Err(format!(
            "unknown editor \"{id}\": expected one of {}",
            usable_ids().join(", ")
        ))
    }
}

/// The editor to use: the flag, else the environment, else VS Code. An empty
/// environment value counts as unset.
///
/// # Errors
/// An id that is not a row, from either source.
pub fn resolve_id(flag: Option<&str>, env: Option<&str>) -> Result<String, String> {
    if let Some(flag) = flag {
        return check_id(flag);
    }
    match env.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => check_id(v).map_err(|e| format!("{EDITOR_ENV}: {e}")),
        None => Ok(DEFAULT_EDITOR.to_owned()),
    }
}

/// The system launcher, for commands that find none in Tauri's state.
#[must_use]
pub fn system_launcher() -> SharedLauncher {
    Arc::new(SystemLauncher)
}

/// A place to open: an absolute path inside the repository and a 1-based
/// line and column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    root: PathBuf,
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
}

/// Without the `\\?\` prefix Windows puts on a resolved path, which no
/// editor's URL or command line takes.
fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

fn refused(m: &str) -> ApiError {
    ApiError::new(ErrorCode::Refused, m)
}

/// Where `node` opens. A file gives its path and line 1; a symbol gives its
/// file and the first line of its span. `line` and `column` from the code
/// panel replace the defaults for a file (1-based, characters).
///
/// # Errors
/// `notFound` for an id that is not in the graph (or while the index is not
/// ready), `refused` for a module or district, for a path that resolves
/// outside the repository root or for a file that is not on disk.
pub fn locate(
    paths: &dyn NodePaths,
    node: atlas_core::NodeId,
    line: Option<u32>,
    column: Option<u32>,
) -> Result<Place, ApiError> {
    let (file, symbol_line) = if paths.file(node).is_some() {
        (node, None)
    } else {
        match paths.overview(node)? {
            Overview::Symbol(s) => (
                s.file
                    .id
                    .parse()
                    .map_err(|_| ApiError::new(ErrorCode::Internal, "bad file id"))?,
                Some(s.start_line),
            ),
            // A module, district, region or the repository: no file to open.
            _ => return Err(refused("only a file or a symbol opens in an editor")),
        }
    };
    if paths.file(file).is_none() {
        return Err(refused("only a file or a symbol opens in an editor"));
    }
    let resolved = resolve(paths, file)?;
    Ok(Place {
        root: resolved.root,
        path: plain(resolved.path),
        // A symbol opens at its own first line; the code panel's cursor
        // belongs to whatever file it shows, so it applies to files only.
        line: symbol_line.or(line).unwrap_or(1).max(1),
        column: if symbol_line.is_some() {
            1
        } else {
            column.unwrap_or(1).max(1)
        },
    })
}

/// Launch only after resolving the node and checking the program against
/// the same canonical root, including when PATH contains a project folder.
pub fn open_in_editor(
    paths: &dyn NodePaths,
    launcher: &dyn Launcher,
    editor: &atlas_bridge::EditorRow,
    node: atlas_core::NodeId,
    line: Option<u32>,
    column: Option<u32>,
) -> Result<(), ApiError> {
    let place = locate(paths, node, line, column)?;
    let mut launch = render(
        editor,
        &Target {
            path: &place.path,
            line: Some(place.line),
            column: Some(place.column),
        },
    )
    .map_err(|_| ApiError::new(ErrorCode::Refused, launch_failed(&editor.name)))?;
    if let atlas_bridge::Launch::Command { program, .. } = &mut launch {
        let path = atlas_bridge::program_path(program, Some(&place.root))
            .ok_or_else(|| refused(&launch_failed(&editor.name)))?;
        // Custom editors are saved by canonical path. A replacement
        // symlink must not redirect the user's trust to a new target.
        if editor.id == "custom" && path != std::path::Path::new(program) {
            return Err(refused("The editor changed. Choose the executable again."));
        }
        *program = path
            .into_os_string()
            .into_string()
            .map_err(|_| refused(&launch_failed(&editor.name)))?;
    }
    launcher
        .launch(&launch)
        .map_err(|_| ApiError::new(ErrorCode::Refused, launch_failed(&editor.name)))
}

#[cfg(test)]
mod tests;
