//! Probe installation hints without starting an editor. A suggestion is
//! advisory. Re-resolve commands against the actual repository at launch.
use std::path::{Path, PathBuf};

use crate::{Detect, EditorRow, LaunchTemplate};

fn executable(path: &Path, root: Option<&Path>) -> Option<PathBuf> {
    let path = path.canonicalize().ok()?;
    if root.is_some_and(|r| path.starts_with(r)) {
        return None;
    }
    let meta = path.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    #[cfg(windows)]
    if !path.extension()?.eq_ignore_ascii_case("exe") {
        return None;
    }
    Some(path)
}

/// No implicit working directory, PATHEXT scripts or relative search paths.
/// The returned absolute path is the program handed to Command::new.
pub fn program_path(program: &str, root: Option<&Path>) -> Option<PathBuf> {
    let path = Path::new(program);
    if path.is_absolute() {
        return executable(path, root);
    }
    if program.contains(['/', '\\', ':']) {
        return None;
    }
    let search = std::env::var_os("PATH")?;
    std::env::split_paths(&search)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| {
            let mut path = dir.join(program);
            if cfg!(windows) {
                path.set_extension("exe");
            }
            executable(&path, root)
        })
}

fn mac_app(name: &str) -> bool {
    let app = format!("{name}.app");
    cfg!(target_os = "macos")
        && (Path::new("/Applications").join(&app).is_dir()
            || std::env::var_os("HOME")
                .is_some_and(|h| Path::new(&h).join("Applications").join(&app).is_dir()))
}

fn url_editor(scheme: &str) -> bool {
    let (cli, app) = match scheme {
        "vscode" => ("code", "Visual Studio Code"),
        "cursor" => ("cursor", "Cursor"),
        "windsurf" => ("windsurf", "Windsurf"),
        _ => return false,
    };
    if program_path(cli, None).is_some() || mac_app(app) {
        return true;
    }
    #[cfg(windows)]
    {
        let folder = if scheme == "vscode" {
            "Microsoft VS Code"
        } else {
            app
        };
        ["LOCALAPPDATA", "ProgramFiles"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .flat_map(|dir| [dir.join("Programs"), dir])
            .any(|dir| dir.join(folder).join(format!("{cli}.exe")).is_file())
    }
    #[cfg(not(windows))]
    {
        let handler = format!("applications/{cli}-url-handler.desktop");
        ["/usr/share", "/usr/local/share"]
            .iter()
            .any(|dir| Path::new(dir).join(&handler).is_file())
            || std::env::var_os("HOME")
                .is_some_and(|h| Path::new(&h).join(".local/share").join(handler).is_file())
    }
}

pub fn detected(row: &EditorRow) -> bool {
    match &row.detect {
        Some(Detect::OnPath(name)) => program_path(name, None).is_some(),
        Some(Detect::UrlScheme(scheme)) => url_editor(scheme),
        Some(Detect::MacApp(name)) => {
            mac_app(name)
                && matches!(&row.template, LaunchTemplate::Command(c) if program_path(&c[0], None).is_some())
        }
        None => false,
    }
}
