//! Stage 1 of the index pipeline (SDD 18.2): list every file under a root in
//! parallel, honour `.gitignore`, classify the language by extension and hash
//! the content with BLAKE3 (SDD 18.4).
//!
//! M0 scope: no `atlas.toml` rules, no kind-of-file classification, no
//! generated-code detection, no watching, no git.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use ignore::{WalkBuilder, WalkState};

/// Languages recognised by extension. `.h` counts as C in M0 (it is ambiguous
/// with C++; deciding by content is out of scope).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    C,
    Cpp,
    Rust,
    Python,
    TypeScript,
    Tsx,
    JavaScript,
    Other,
}

impl Lang {
    /// Classify a path by its extension (case-sensitive, as on Linux).
    pub fn from_path(path: &Path) -> Lang {
        match path.extension().and_then(|e| e.to_str()) {
            Some("c" | "h") => Lang::C,
            Some("cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx") => Lang::Cpp,
            Some("rs") => Lang::Rust,
            Some("py" | "pyi") => Lang::Python,
            Some("ts" | "mts" | "cts") => Lang::TypeScript,
            Some("tsx") => Lang::Tsx,
            Some("js" | "mjs" | "cjs" | "jsx") => Lang::JavaScript,
            _ => Lang::Other,
        }
    }

    pub const ALL: [Lang; 8] = [
        Lang::C,
        Lang::Cpp,
        Lang::Rust,
        Lang::Python,
        Lang::TypeScript,
        Lang::Tsx,
        Lang::JavaScript,
        Lang::Other,
    ];
}

#[derive(Clone, Debug)]
pub struct WalkOptions {
    pub root: PathBuf,
    /// Worker threads; 0 lets `ignore` choose.
    pub threads: usize,
    /// Hash file contents with BLAKE3.
    pub hash: bool,
    /// Files larger than this are listed with `parse = false` (SDD 18.2).
    pub max_parse_bytes: u64,
    /// Directory names that are never entered, at any depth.
    pub skip_dirs: Vec<String>,
}

impl WalkOptions {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        WalkOptions {
            root: root.into(),
            threads: 0,
            hash: true,
            max_parse_bytes: 2 * 1024 * 1024,
            skip_dirs: ["node_modules", "vendor", "third_party"]
                .map(String::from)
                .to_vec(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// Path relative to the root, as the OS gave it (bytes preserved).
    pub rel_path: PathBuf,
    pub size: u64,
    pub lang: Lang,
    /// BLAKE3 of the file bytes; `None` if hashing is off, or for a symlink,
    /// or if the file could not be read.
    pub hash: Option<[u8; 32]>,
    /// False for files over `max_parse_bytes` and for symlinks.
    pub parse: bool,
    pub is_symlink: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalkError {
    pub path: Option<PathBuf>,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct WalkStats {
    /// Entries in `files` (includes symlinks and unreadable files).
    pub files: u64,
    /// Sum of `size` over `files`.
    pub bytes: u64,
    /// Directories entered, not counting the root.
    pub dirs: u64,
    /// Entries pruned by Atlas itself: `.git` and `skip_dirs`. Entries
    /// excluded by `.gitignore` rules are dropped inside `ignore` and are not
    /// counted.
    pub skipped_ignored: u64,
    /// Files over `max_parse_bytes` (listed, `parse = false`).
    pub skipped_large: u64,
    /// Symlinks recorded (M0: listed, never followed).
    pub symlinks: u64,
    pub errors: u64,
    /// Wall-clock time of the whole walk including hashing.
    pub walk_ms: f64,
    /// Time spent reading and hashing, summed over all threads (so it can
    /// exceed `walk_ms`).
    pub hash_ms: f64,
}

#[derive(Debug)]
pub struct WalkResult {
    /// Sorted by path bytes: identical across runs and thread counts.
    pub files: Vec<FileEntry>,
    pub stats: WalkStats,
    pub errors: Vec<WalkError>,
}

#[cfg(unix)]
fn path_bytes(p: &Path) -> std::borrow::Cow<'_, [u8]> {
    use std::os::unix::ffi::OsStrExt;
    std::borrow::Cow::Borrowed(p.as_os_str().as_bytes())
}

#[cfg(not(unix))]
fn path_bytes(p: &Path) -> std::borrow::Cow<'_, [u8]> {
    // Normalise separators so order matches Unix; lossy for invalid UTF-16.
    std::borrow::Cow::Owned(p.to_string_lossy().replace('\\', "/").into_bytes())
}

/// Compare paths by their bytes (SDD 20: paths are compared by bytes).
pub fn cmp_path_bytes(a: &Path, b: &Path) -> Ordering {
    path_bytes(a).cmp(&path_bytes(b))
}

#[derive(Default)]
struct Local {
    files: Vec<FileEntry>,
    errors: Vec<WalkError>,
    dirs: u64,
    bytes: u64,
    large: u64,
    symlinks: u64,
    hash_ns: u128,
}

struct Collector {
    local: Local,
    sink: Arc<Mutex<Vec<Local>>>,
}

impl Drop for Collector {
    fn drop(&mut self) {
        let local = std::mem::take(&mut self.local);
        if let Ok(mut sink) = self.sink.lock() {
            sink.push(local);
        }
    }
}

/// Walk `opts.root`. Never panics on odd names or unreadable files: those are
/// counted and listed in `errors`.
pub fn walk(opts: &WalkOptions) -> WalkResult {
    let started = Instant::now();
    let root = opts.root.clone();
    let skipped = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let skip_dirs = opts.skip_dirs.clone();
    let skipped_f = Arc::clone(&skipped);

    let mut builder = WalkBuilder::new(&root);
    builder
        .threads(opts.threads)
        .hidden(false) // keep dotfiles
        .git_ignore(true)
        .require_git(false) // honour .gitignore with or without a .git folder
        .parents(false) // a parent folder's ignore files must not matter
        .git_global(false) // nor the machine's global gitignore
        .git_exclude(false)
        .follow_links(false) // M0: symlinks are listed, not followed
        .filter_entry(move |e| {
            if e.depth() == 0 {
                return true;
            }
            let name = e.file_name();
            let is_dir = e.file_type().is_some_and(|t| t.is_dir());
            let hit = name == ".git"
                || (is_dir && skip_dirs.iter().any(|d| name == std::ffi::OsStr::new(d)));
            if hit {
                skipped_f.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            !hit
        });

    let sink: Arc<Mutex<Vec<Local>>> = Arc::new(Mutex::new(Vec::new()));
    let hash = opts.hash;
    let max_parse = opts.max_parse_bytes;
    builder.build_parallel().run(|| {
        let mut c = Collector {
            local: Local::default(),
            sink: Arc::clone(&sink),
        };
        let root = root.clone();
        Box::new(move |res| {
            visit(&mut c.local, &root, res, hash, max_parse);
            WalkState::Continue
        })
    });

    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut stats = WalkStats::default();
    let mut hash_ns = 0u128;
    for l in sink
        .lock()
        .map(|mut s| std::mem::take(&mut *s))
        .unwrap_or_default()
    {
        files.extend(l.files);
        errors.extend(l.errors);
        stats.dirs += l.dirs;
        stats.bytes += l.bytes;
        stats.skipped_large += l.large;
        stats.symlinks += l.symlinks;
        hash_ns += l.hash_ns;
    }
    files.sort_by(|a, b| cmp_path_bytes(&a.rel_path, &b.rel_path));
    errors.sort_by(|a, b| {
        let key = |e: &WalkError| e.path.as_deref().map(|p| path_bytes(p).into_owned());
        key(a).cmp(&key(b)).then_with(|| a.message.cmp(&b.message))
    });
    stats.files = files.len() as u64;
    stats.errors = errors.len() as u64;
    stats.skipped_ignored = skipped.load(std::sync::atomic::Ordering::Relaxed);
    stats.hash_ms = hash_ns as f64 / 1e6;
    stats.walk_ms = started.elapsed().as_secs_f64() * 1e3;
    WalkResult {
        files,
        stats,
        errors,
    }
}

fn visit(
    local: &mut Local,
    root: &Path,
    res: Result<ignore::DirEntry, ignore::Error>,
    hash: bool,
    max_parse: u64,
) {
    let entry = match res {
        Ok(e) => e,
        Err(err) => {
            local.errors.push(WalkError {
                path: None,
                message: err.to_string(),
            });
            return;
        }
    };
    let Some(ft) = entry.file_type() else {
        return;
    };
    if entry.depth() == 0 && ft.is_dir() {
        return;
    }
    if ft.is_dir() {
        local.dirs += 1;
        return;
    }
    let path = entry.path();
    let mut rel = path.strip_prefix(root).unwrap_or(path).to_path_buf();
    if rel.as_os_str().is_empty() {
        // The root itself is a single file.
        rel = path.file_name().map(PathBuf::from).unwrap_or_default();
    }

    if ft.is_symlink() {
        // M0: a symlink is a zero-size, unparsed entry. Following links inside
        // the repository (and never outside it) is an M1 story (SDD 21).
        local.symlinks += 1;
        local.files.push(FileEntry {
            lang: Lang::Other,
            rel_path: rel,
            size: 0,
            hash: None,
            parse: false,
            is_symlink: true,
        });
        return;
    }
    if !ft.is_file() {
        return; // sockets, fifos, devices
    }

    let lang = Lang::from_path(&rel);
    let mut size = 0;
    let mut failed = false;
    match entry.metadata() {
        Ok(m) => size = m.len(),
        Err(err) => {
            failed = true;
            local.errors.push(WalkError {
                path: Some(rel.clone()),
                message: err.to_string(),
            });
        }
    }
    let mut digest = None;
    if hash && !failed {
        let t = Instant::now();
        // Stream so a huge file never sits in memory whole.
        match hash_file(path) {
            Ok((d, n)) => {
                size = n;
                digest = Some(d);
            }
            Err(err) => {
                failed = true;
                local.errors.push(WalkError {
                    path: Some(rel.clone()),
                    message: err.to_string(),
                });
            }
        }
        local.hash_ns += t.elapsed().as_nanos();
    }
    let large = size > max_parse;
    if large {
        local.large += 1;
    }
    local.bytes += size;
    local.files.push(FileEntry {
        rel_path: rel,
        size,
        lang,
        hash: digest,
        parse: !large && !failed,
        is_symlink: false,
    });
}

fn hash_file(path: &Path) -> std::io::Result<([u8; 32], u64)> {
    let mut h = blake3::Hasher::new();
    let n = h.update_reader(std::fs::File::open(path)?)?.count();
    Ok((*h.finalize().as_bytes(), n))
}
