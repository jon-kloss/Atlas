//! Where test repositories live, and the rule that it is never inside this repository.

use anyhow::{Result, bail};
use std::path::{Component, Path, PathBuf};

/// Default folder under the OS cache location. `env` looks up an environment variable.
pub fn default_dir(env: impl Fn(&str) -> Option<String>) -> Result<PathBuf> {
    let nonempty = |k: &str| env(k).filter(|v| !v.is_empty());
    let base = if cfg!(target_os = "windows") {
        nonempty("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        nonempty("HOME").map(|h| PathBuf::from(h).join("Library").join("Caches"))
    } else {
        nonempty("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| nonempty("HOME").map(|h| PathBuf::from(h).join(".cache")))
    };
    match base {
        Some(b) => Ok(b.join("atlas-test-repos")),
        None => bail!("cannot find a cache folder; pass --dir or set ATLAS_TEST_REPOS"),
    }
}

/// `--dir`, else `$ATLAS_TEST_REPOS`, else the default cache folder.
pub fn resolve_dir(flag: Option<&Path>, env: impl Fn(&str) -> Option<String>) -> Result<PathBuf> {
    if let Some(p) = flag {
        return Ok(p.to_path_buf());
    }
    if let Some(p) = env("ATLAS_TEST_REPOS").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    default_dir(env)
}

/// Make a path absolute and resolve symlinks in its existing part, without needing it to exist.
pub fn absolutize(path: &Path) -> Result<PathBuf> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    // Drop `.` and resolve `..` lexically first, so every later step sees plain names.
    let mut abs = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                abs.pop();
            }
            other => abs.push(other),
        }
    }
    // Canonicalise the longest existing prefix (resolves symlinks such as /var on macOS),
    // then re-append the part that does not exist yet.
    let mut existing = abs.clone();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        match existing.file_name() {
            Some(name) => rest.push(name.to_owned()),
            None => break,
        }
        if !existing.pop() {
            break;
        }
    }
    let mut out = existing.canonicalize().unwrap_or(existing);
    out.extend(rest.into_iter().rev());
    Ok(out)
}

/// True if `target` is `root` or lies beneath it.
pub fn is_inside(target: &Path, root: &Path) -> Result<bool> {
    Ok(absolutize(target)?.starts_with(absolutize(root)?))
}

/// Refuse a target inside any of the given repository roots.
pub fn refuse_inside(target: &Path, roots: &[PathBuf]) -> Result<()> {
    for root in roots {
        if is_inside(target, root)? {
            bail!(
                "refusing to use {} as the test-repository folder: it is inside the repository at {}. \
                 Test repositories are never kept in the repository; choose a folder outside it with --dir.",
                target.display(),
                absolutize(root)?.display()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn flag_beats_env_beats_default() {
        let env = env_of(&[("ATLAS_TEST_REPOS", "/from/env"), ("HOME", "/h")]);
        assert_eq!(
            resolve_dir(Some(Path::new("/from/flag")), &env).unwrap(),
            Path::new("/from/flag")
        );
        assert_eq!(resolve_dir(None, &env).unwrap(), Path::new("/from/env"));
    }

    #[test]
    fn default_is_under_the_os_cache_folder() {
        let env = env_of(&[
            ("LOCALAPPDATA", "/local"),
            ("XDG_CACHE_HOME", "/xdg"),
            ("HOME", "/home/u"),
        ]);
        let got = default_dir(&env).unwrap();
        assert!(got.ends_with("atlas-test-repos"));
        if cfg!(target_os = "windows") {
            assert!(got.starts_with("/local"));
        } else if cfg!(target_os = "macos") {
            assert!(got.starts_with("/home/u/Library/Caches"));
        } else {
            assert!(got.starts_with("/xdg"));
            let no_xdg = env_of(&[("HOME", "/home/u")]);
            assert!(default_dir(&no_xdg).unwrap().starts_with("/home/u/.cache"));
        }
        assert!(default_dir(env_of(&[])).is_err());
    }

    #[test]
    fn refuses_a_folder_inside_the_repository() {
        let root = tempfile::tempdir().unwrap();
        let inside = root.path().join("testdata").join("repos"); // does not exist yet
        let dotted = root.path().join("a").join("..").join("b");
        let roots = vec![root.path().to_path_buf()];
        assert!(refuse_inside(root.path(), &roots).is_err());
        assert!(refuse_inside(&inside, &roots).is_err());
        assert!(refuse_inside(&dotted, &roots).is_err());
        let outside = tempfile::tempdir().unwrap();
        assert!(refuse_inside(outside.path(), &roots).is_ok());
        // A sibling whose name merely starts with the same text is outside.
        let sibling = PathBuf::from(format!("{}-other", root.path().display()));
        assert!(refuse_inside(&sibling, &roots).is_ok());
    }
}
