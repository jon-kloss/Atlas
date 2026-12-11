//! Where the index lives (SDD 18.4): the OS cache folder, then a subfolder
//! named by the first 16 hex digits of the BLAKE3 hash of the canonical root.

use std::path::{Path, PathBuf};

use atlas_core::{AtlasError, Result};

/// The file name of the database inside a repository folder.
pub const INDEX_FILE: &str = "index.sqlite";

/// The cache folder for the current OS. `env` looks up an environment
/// variable.
pub fn cache_root(env: impl Fn(&str) -> Option<String>) -> Result<PathBuf> {
    let nonempty = |k: &str| env(k).filter(|v| !v.is_empty());
    let base = if cfg!(target_os = "windows") {
        nonempty("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        nonempty("HOME").map(|h| PathBuf::from(h).join("Library").join("Caches"))
    } else {
        nonempty("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| nonempty("HOME").map(|h| PathBuf::from(h).join(".cache")))
    };
    base.map(|b| b.join("atlas"))
        .ok_or_else(|| AtlasError::Invalid("cannot find a cache folder".into()))
}

/// [`cache_root`] from the process environment.
pub fn cache_root_from_env() -> Result<PathBuf> {
    cache_root(|k| std::env::var(k).ok())
}

/// `cache_root/<first 16 hex digits of blake3(root bytes)>`. `root` must
/// already be canonical; see [`repo_dir_for`].
pub fn repo_dir(cache_root: &Path, root: &Path) -> PathBuf {
    // Unix: the raw bytes. Elsewhere: UTF-8 (lossy), a defined encoding.
    #[cfg(unix)]
    let key = {
        use std::os::unix::ffi::OsStrExt;
        root.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let key = root.to_string_lossy().into_owned().into_bytes();
    let hash = blake3::hash(&key);
    cache_root.join(&hash.to_hex().as_str()[..16])
}

/// Canonicalise `root` (so two spellings of one folder share an index), then
/// [`repo_dir`].
pub fn repo_dir_for(cache_root: &Path, root: &Path) -> Result<PathBuf> {
    let canon = std::fs::canonicalize(root).map_err(|e| AtlasError::io_at(root, &e))?;
    Ok(repo_dir(cache_root, &canon))
}

/// The database file inside a repository folder.
pub fn index_path(repo_dir: &Path) -> PathBuf {
    repo_dir.join(INDEX_FILE)
}
