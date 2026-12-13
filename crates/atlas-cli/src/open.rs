//! `atlas [path]`: start the app on a folder (SDD 18.7, 17.3).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use crate::output::{clean, clean_path};

const USAGE: u8 = 2;
const NOT_FOUND: u8 = 4;

/// The variable that names the app executable.
pub const APP_ENV: &str = "ATLAS_APP";

const EXE: &str = if cfg!(windows) {
    "atlas-app.exe"
} else {
    "atlas-app"
};

/// The places to look for the app, in order (the plan for #84; packaging in
/// M6 may replace it). Nothing here touches the disk.
pub fn candidates(
    env_app: Option<&OsString>,
    own_dir: Option<&Path>,
    path_var: Option<&OsString>,
    macos: bool,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(app) = env_app.filter(|v| !v.is_empty()) {
        out.push(PathBuf::from(app));
    }
    if let Some(dir) = own_dir {
        out.push(dir.join(EXE));
        if macos {
            out.push(dir.join("Atlas.app/Contents/MacOS/atlas-app"));
        }
    }
    if macos {
        out.push(PathBuf::from(
            "/Applications/Atlas.app/Contents/MacOS/atlas-app",
        ));
    }
    if let Some(p) = path_var {
        for dir in std::env::split_paths(p).filter(|d| !d.as_os_str().is_empty()) {
            out.push(dir.join(EXE));
        }
    }
    out
}

pub fn is_executable(p: &Path) -> bool {
    let Ok(m) = std::fs::metadata(p) else {
        return false;
    };
    m.is_file() && has_exec_bit(&m)
}

#[cfg(unix)]
fn has_exec_bit(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn has_exec_bit(_: &std::fs::Metadata) -> bool {
    true
}

fn search_list() -> Vec<PathBuf> {
    let own = std::env::current_exe()
        .ok()
        .and_then(|e| e.canonicalize().ok().or(Some(e)))
        .and_then(|e| e.parent().map(Path::to_path_buf));
    candidates(
        std::env::var_os(APP_ENV).as_ref(),
        own.as_deref(),
        std::env::var_os("PATH").as_ref(),
        cfg!(target_os = "macos"),
    )
}

pub fn run(path: Option<&Path>) -> ExitCode {
    let given = path.unwrap_or_else(|| Path::new("."));
    let root = match std::fs::metadata(given) {
        Ok(m) if m.is_dir() => match std::fs::canonicalize(given) {
            Ok(p) => p,
            Err(e) => return usage(&format!("{}: {e}", clean_path(given))),
        },
        Ok(_) => return usage(&format!("{}: not a folder", clean_path(given))),
        Err(e) => return usage(&format!("{}: {e}", clean_path(given))),
    };
    let tried = search_list();
    let Some(app) = tried.iter().find(|c| is_executable(c)) else {
        eprintln!("atlas: the Atlas app was not found. Places tried, in order:");
        if tried.is_empty() {
            eprintln!("  (none)");
        }
        for t in &tried {
            eprintln!("  {}", clean_path(t));
        }
        eprintln!("Set {APP_ENV} to the path of the atlas-app executable.");
        return ExitCode::from(NOT_FOUND);
    };
    // A new window each time (SDD 17.6 allows several per repository). The
    // child keeps no pipes to this terminal and is not waited for.
    let mut cmd = Command::new(app);
    // Its own process group, so closing the terminal does not close the map.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    match cmd
        .arg(&root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!(
                "atlas: could not start {}: {}",
                clean_path(app),
                clean(&e.to_string())
            );
            ExitCode::from(1)
        }
    }
}

fn usage(msg: &str) -> ExitCode {
    eprintln!("atlas: {}", clean(msg));
    ExitCode::from(USAGE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_is_env_sibling_macos_then_path() {
        let env = OsString::from("/x/app");
        let path = OsString::from("/a:/b");
        let got = candidates(Some(&env), Some(Path::new("/own")), Some(&path), true);
        let want: Vec<PathBuf> = [
            "/x/app",
            "/own/atlas-app",
            "/own/Atlas.app/Contents/MacOS/atlas-app",
            "/Applications/Atlas.app/Contents/MacOS/atlas-app",
            "/a/atlas-app",
            "/b/atlas-app",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        if cfg!(unix) {
            assert_eq!(got, want);
        }
    }

    #[test]
    fn empty_env_and_non_macos_skip_bundle_places() {
        let env = OsString::new();
        let got = candidates(Some(&env), Some(Path::new("/own")), None, false);
        assert_eq!(got, vec![Path::new("/own").join(EXE)]);
    }
}
