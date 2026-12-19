use std::{
    process::{Command, Stdio},
    sync::Mutex,
};

use crate::{BridgeError, Launch};

/// Starts a rendered launch. Callers and tests use this, never a real program.
pub trait Launcher {
    fn launch(&self, launch: &Launch) -> Result<(), BridgeError>;
}

/// Opens URLs with the system handler and starts commands directly
/// (no shell, no stdio, not waited on by the caller).
pub struct SystemLauncher;

impl Launcher for SystemLauncher {
    fn launch(&self, launch: &Launch) -> Result<(), BridgeError> {
        match launch {
            Launch::Url(u) => open_url(u).map_err(|e| BridgeError::Launch(e.to_string())),
            Launch::Command { program, args } => {
                let mut child = Command::new(program)
                    .args(args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| BridgeError::Launch(format!("{program}: {e}")))?;
                // Reap the child so it does not stay a zombie.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                Ok(())
            }
        }
    }
}

// open 5.4.5 defaults to PowerShell on Windows and looks up helpers on
// PATH on Linux. Use OS launchers directly, never a repository's helper.
#[cfg(windows)]
fn open_url(url: &str) -> std::io::Result<()> {
    let root = std::env::var_os("SystemRoot").ok_or(std::io::ErrorKind::NotFound)?;
    let explorer = std::path::PathBuf::from(root).join("explorer.exe");
    if !explorer.is_absolute() {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    let mut child = Command::new(explorer).arg(url).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(target_os = "linux")]
fn open_url(url: &str) -> std::io::Result<()> {
    let mut command = if std::path::Path::new("/usr/bin/gio").is_file() {
        let mut gio = Command::new("/usr/bin/gio");
        gio.arg("open");
        gio
    } else {
        Command::new("/usr/bin/xdg-open")
    };
    let status = command
        .arg(url)
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::ErrorKind::NotFound.into())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn open_url(url: &str) -> std::io::Result<()> {
    open::that_detached(url)
}

/// Records launches instead of starting anything.
#[derive(Default)]
pub struct RecordingLauncher {
    pub launched: Mutex<Vec<Launch>>,
}

impl Launcher for RecordingLauncher {
    fn launch(&self, launch: &Launch) -> Result<(), BridgeError> {
        self.launched.lock().unwrap().push(launch.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{Target, render, row};

    #[test]
    fn recording_launcher_records() {
        let l = RecordingLauncher::default();
        let t = Target {
            path: Path::new("/a/b.rs"),
            line: Some(4),
            column: None,
        };
        l.launch(&render(row("sublime").unwrap(), &t).unwrap())
            .unwrap();
        assert_eq!(
            *l.launched.lock().unwrap(),
            [Launch::Command {
                program: "subl".into(),
                args: vec!["/a/b.rs:4:1".into()]
            }]
        );
    }

    #[cfg(unix)]
    #[test]
    fn system_launcher_passes_exact_arguments() {
        use std::{
            fs,
            os::unix::fs::PermissionsExt,
            time::{Duration, Instant},
        };
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out.txt");
        let script = dir.path().join("fake-editor");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{o}.tmp' && mv '{o}.tmp' '{o}'\n",
                o = out.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let pwned = dir.path().join("pwned");
        let hostile = format!("/a/b c;$(touch {})'\".rs:1:1", pwned.display());
        let launch = Launch::Command {
            program: "/bin/sh".into(),
            args: vec![
                script.to_string_lossy().into_owned(),
                "--x".into(),
                hostile.clone(),
            ],
        };
        SystemLauncher.launch(&launch).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        // The script writes a temporary file and renames it, so the output
        // appears whole or not at all (a plain redirect shows partial lines).
        while !out.exists() {
            assert!(Instant::now() < end, "script did not run");
            std::thread::sleep(Duration::from_millis(20));
        }
        let received = fs::read_to_string(&out).unwrap();
        assert_eq!(
            received,
            format!("--x\n{hostile}\n"),
            "arguments received by the script: {received:?}"
        );
        assert!(!pwned.exists());
    }

    #[test]
    fn missing_program_is_an_error() {
        let l = Launch::Command {
            program: "atlas-no-such-program-xyz".into(),
            args: vec![],
        };
        assert!(matches!(
            SystemLauncher.launch(&l),
            Err(BridgeError::Launch(_))
        ));
    }
}
