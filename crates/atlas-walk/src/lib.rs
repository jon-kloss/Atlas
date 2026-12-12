//! Stage 1 of the index pipeline (SDD 18.2): list every file under a root in
//! parallel, honour `.gitignore`, classify the language by extension and hash
//! the content with BLAKE3 (SDD 18.4).
//!
//! `.atlas/atlas.toml` ignore rules are applied through [`WalkRules`]. Still
//! out: watching, git.

pub mod classify;
pub mod config;
pub mod detect;
pub mod gitattributes;
pub mod kinds;
pub mod rules;
pub mod scan;
pub mod tree;
pub mod units;
pub mod watch;

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use ignore::{WalkBuilder, WalkState};

pub use atlas_core::{FileKind, Lang, NodeFlags, RepoConfig};
pub use classify::KindOverrides;
pub use config::{ConfigProblem, Severity, load_config};
pub use rules::WalkRules;
pub use scan::ContentScan;
pub use tree::{Module, Parent, Tree, build_tree};
pub use units::{ManifestKind, Unit, discover_units};
pub use watch::{BATCH_WINDOW, ChangeBatch, WatchError, WatchMode, WatchProblem, Watcher};

#[derive(Clone, Debug)]
pub struct WalkOptions {
    pub root: PathBuf,
    /// Worker threads; 0 lets `ignore` choose.
    pub threads: usize,
    /// Hash file contents with BLAKE3.
    pub hash: bool,
    /// Files larger than this are listed with `parse = false` (SDD 18.2).
    pub max_parse_bytes: u64,
    /// Directory names that are never entered, at any depth: vendored
    /// dependency folders, remembered in `WalkResult::vendored_dirs`.
    pub skip_dirs: Vec<String>,
    /// Repository settings. `None` reads `<root>/.atlas/atlas.toml`. A
    /// `max_parse_bytes` in the config replaces the field above.
    pub config: Option<RepoConfig>,
}

impl WalkOptions {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        WalkOptions {
            root: root.into(),
            threads: 0,
            hash: true,
            max_parse_bytes: 2 * 1024 * 1024,
            skip_dirs: [
                "node_modules",
                "vendor",
                "third_party",
                "bower_components",
                "Pods",
                "site-packages",
            ]
            .map(String::from)
            .to_vec(),
            config: None,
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
    /// Kind of file (SDD 4.1).
    pub kind: FileKind,
    /// Flags set by classification (`TEST`, `STRUCTURE_ONLY`, ...).
    pub flags: NodeFlags,
    /// Content facts from the hashing read; `None` if hashing is off, or for
    /// a symlink, or if the file could not be read.
    pub scan: Option<Box<ContentScan>>,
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
    /// The settings the walk used (the default when none were found).
    pub config: RepoConfig,
    /// Problems and notes from reading and applying `atlas.toml`.
    pub config_problems: Vec<ConfigProblem>,
    /// Folders pruned because their name is in `skip_dirs`, relative to the
    /// root, sorted by path bytes, each once. M2 draws them as docks. Found
    /// inside every folder the walk enters, so a folder `.gitignore` excludes
    /// is listed too (but not one inside an excluded folder).
    pub vendored_dirs: Vec<PathBuf>,
}

fn path_bytes(p: &Path) -> std::borrow::Cow<'_, [u8]> {
    atlas_core::path::os_path_bytes(p)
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
    vendored: Vec<PathBuf>,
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
    let skipped = Arc::new(AtomicU64::new(0));
    let (config, mut config_problems) = match &opts.config {
        Some(c) => (c.clone(), Vec::new()),
        None => load_config(&root),
    };
    let (rules, rule_problems) = WalkRules::new(&root, &opts.skip_dirs, &config);
    config_problems.extend(rule_problems);
    let rules = Arc::new(rules);
    let (overrides, kind_problems) = KindOverrides::new(&config);
    config_problems.extend(kind_problems);
    let overrides = Arc::new(overrides);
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
            let is_dir = e.file_type().is_some_and(|t| t.is_dir());
            let hit = rules.is_pruned_path(e.path(), is_dir);
            if hit {
                skipped_f.fetch_add(1, AtomicOrdering::Relaxed);
            }
            !hit
        });

    let sink: Arc<Mutex<Vec<Local>>> = Arc::new(Mutex::new(Vec::new()));
    let hash = opts.hash;
    let skip_dirs: Arc<[String]> = opts.skip_dirs.clone().into();
    let max_parse = config.index.max_parse_bytes.unwrap_or(opts.max_parse_bytes);
    builder.build_parallel().run(|| {
        let mut c = Collector {
            local: Local::default(),
            sink: Arc::clone(&sink),
        };
        let root = root.clone();
        let overrides = Arc::clone(&overrides);
        let skip_dirs = Arc::clone(&skip_dirs);
        Box::new(move |res| {
            visit(
                &mut c.local,
                &root,
                res,
                hash,
                max_parse,
                &overrides,
                &skip_dirs,
            );
            WalkState::Continue
        })
    });

    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut stats = WalkStats::default();
    let mut hash_ns = 0u128;
    let mut vendored_dirs = Vec::new();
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
        vendored_dirs.extend(l.vendored);
    }
    files.sort_by(|a, b| cmp_path_bytes(&a.rel_path, &b.rel_path));
    apply_gitattributes(&root, &mut files, &overrides, &mut errors);
    vendored_dirs.sort_by(|a, b| cmp_path_bytes(a, b));
    vendored_dirs.dedup();
    errors.sort_by(|a, b| {
        let key = |e: &WalkError| e.path.as_deref().map(|p| path_bytes(p).into_owned());
        key(a).cmp(&key(b)).then_with(|| a.message.cmp(&b.message))
    });
    stats.files = files.len() as u64;
    stats.errors = errors.len() as u64;
    stats.skipped_ignored = skipped.load(AtomicOrdering::Relaxed);
    stats.hash_ms = hash_ns as f64 / 1e6;
    stats.walk_ms = started.elapsed().as_secs_f64() * 1e3;
    WalkResult {
        files,
        stats,
        errors,
        config,
        config_problems,
        vendored_dirs,
    }
}

/// Second pass over the sorted file list (the walk is parallel, so attributes
/// cannot be applied while visiting): read every `.gitattributes`, then
/// classify again the files they mention.
fn apply_gitattributes(
    root: &Path,
    files: &mut [FileEntry],
    overrides: &KindOverrides,
    errors: &mut Vec<WalkError>,
) {
    let mut attrs = gitattributes::GitAttributes::default();
    for f in files.iter() {
        let is_attr_file = f.rel_path.file_name() == Some(std::ffi::OsStr::new(".gitattributes"));
        if !is_attr_file || f.is_symlink {
            continue;
        }
        if f.size > gitattributes::MAX_BYTES {
            errors.push(WalkError {
                path: Some(f.rel_path.clone()),
                message: ".gitattributes over 1 MiB, ignored".into(),
            });
            continue;
        }
        match std::fs::read(root.join(&f.rel_path)) {
            Ok(bytes) => {
                let dir = f.rel_path.parent().unwrap_or(Path::new("")).to_path_buf();
                attrs.insert(
                    dir,
                    gitattributes::AttrFile::parse(&String::from_utf8_lossy(&bytes)),
                );
            }
            Err(e) => errors.push(WalkError {
                path: Some(f.rel_path.clone()),
                message: e.to_string(),
            }),
        }
    }
    if attrs.is_empty() {
        return;
    }
    for f in files.iter_mut().filter(|f| !f.is_symlink) {
        let a = attrs.lookup(&f.rel_path);
        if a != gitattributes::Attrs::default() {
            (f.kind, f.flags) =
                classify::classify_with(&f.rel_path, f.lang, f.scan.as_deref(), overrides, a);
        }
    }
}

/// Remember the vendored folders directly inside `dir`. A folder `.gitignore`
/// excludes never reaches the walk's filter, so each visited folder is asked
/// for its children by name (one `lstat` per name in `skip_dirs`).
fn remember_vendored(local: &mut Local, root: &Path, dir: &Path, skip_dirs: &[String]) {
    for name in skip_dirs {
        let p = dir.join(name);
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
            local
                .vendored
                .push(p.strip_prefix(root).unwrap_or(&p).to_path_buf());
        }
    }
}

fn visit(
    local: &mut Local,
    root: &Path,
    res: Result<ignore::DirEntry, ignore::Error>,
    hash: bool,
    max_parse: u64,
    overrides: &KindOverrides,
    skip_dirs: &[String],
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
    if ft.is_dir() {
        remember_vendored(local, root, entry.path(), skip_dirs);
        if entry.depth() > 0 {
            local.dirs += 1;
        }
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
        // A link is never test or source by its own name: only an override
        // changes its kind.
        let kind = overrides.find(&rel).unwrap_or(FileKind::Source);
        let flags = NodeFlags::EMPTY;
        local.files.push(FileEntry {
            lang: Lang::Other,
            rel_path: rel,
            size: 0,
            hash: None,
            parse: false,
            is_symlink: true,
            kind,
            flags: flags.union(NodeFlags::SYMLINK),
            scan: None,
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
    let mut scan = None;
    if hash && !failed {
        let t = Instant::now();
        // Stream so a huge file never sits in memory whole.
        match scan::hash_and_scan(path) {
            Ok((d, n, sc)) => {
                size = n;
                digest = Some(d);
                scan = Some(Box::new(sc));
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
    let (kind, flags) = classify::classify(&rel, lang, scan.as_deref(), overrides);
    local.files.push(FileEntry {
        rel_path: rel,
        size,
        lang,
        hash: digest,
        parse: !large && !failed,
        is_symlink: false,
        kind,
        flags,
        scan,
    });
}
