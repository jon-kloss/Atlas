//! Stage 1 of the index pipeline (SDD 18.2): list every file under a root in
//! parallel, honour `.gitignore`, classify the language by extension and hash
//! the content with BLAKE3 (SDD 18.4).
//!
//! `.atlas/atlas.toml` ignore rules are applied through [`WalkRules`]. Still
//! out: watching, git.

pub mod archetypes;
pub mod classify;
pub mod config;
pub mod detect;
pub mod gitattributes;
pub mod kinds;
pub mod lfs;
pub mod rules;
pub mod scan;
pub mod tree;
pub mod units;
pub mod watch;

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use atlas_core::RepoPath;
use ignore::{WalkBuilder, WalkState};

pub use atlas_core::{FileKind, Lang, NodeFlags, RepoConfig};
pub use classify::KindOverrides;
pub use config::{ConfigProblem, Severity, load_config};
pub use rules::WalkRules;
pub use scan::ContentScan;
pub use tree::{Module, Parent, Tree, build_tree};
pub use units::{ManifestKind, Unit, discover_units, discover_units_with};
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
    /// For a file symlink followed inside the repository: the file it points
    /// at, relative to the root. A followed folder link has no entry of its
    /// own: the files found through it are listed under the link's path, carry
    /// `VIA_LINK`, and name the real file here (read it with `is_symlink` or
    /// `VIA_LINK`; it is `None` for a `VIA_LINK` file only if its real path
    /// cannot be resolved). `None` for other entries and for
    /// links that were not followed (outside the root, missing, looping,
    /// pruned).
    pub link_target: Option<RepoPath>,
    /// For a Git LFS pointer: the size of the real content, from the
    /// pointer. Otherwise equal to `size`.
    pub logical_size: u64,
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
    /// Symlink entries (followed inside the repository or listed unfollowed).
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
    /// Exact-root district overrides from the same config read.
    pub unit_overrides: archetypes::UnitOverrides,
    /// Problems and notes from reading and applying `atlas.toml`.
    pub config_problems: Vec<ConfigProblem>,
    /// Folders pruned because their name is in `skip_dirs`, relative to the
    /// root, sorted by path bytes, each once. M2 draws them as docks. Found
    /// inside every folder the walk enters, so a folder `.gitignore` excludes
    /// is listed too (but not one inside an excluded folder).
    pub vendored_dirs: Vec<PathBuf>,
    /// Folders below the root that hold a `.git` file or folder (submodules
    /// and nested repositories), relative to the root, sorted by path bytes.
    /// They are walked like any other folder. Found by looking in each folder
    /// the walk enters, so one inside an excluded folder is not listed.
    pub submodule_roots: Vec<PathBuf>,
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
    hash_ns: u128,
    vendored: Vec<PathBuf>,
    submodules: Vec<PathBuf>,
    routed: Vec<Routed>,
}

/// An entry reached through a symlink: it only stands if the real path it
/// resolves to was also walked directly (so ignored and pruned targets are
/// never smuggled in).
struct Routed {
    rel: PathBuf,
    /// Canonical path of what it resolves to, relative to the canonical root.
    real: Option<PathBuf>,
    kind: RoutedKind,
}

#[derive(PartialEq, Eq)]
enum RoutedKind {
    /// A followed link to a file: demoted to an unfollowed link if absent.
    FileLink,
    /// A followed link to a folder: dropped (its contents stand for it) when
    /// something under the target was walked, else listed as an unfollowed link.
    DirLink,
    /// A file found inside a followed folder link: dropped if absent.
    Inside,
}

/// Everything `visit` needs that does not change during a walk.
struct Ctx {
    root: PathBuf,
    canon_root: PathBuf,
    hash: bool,
    max_parse: u64,
    overrides: Arc<KindOverrides>,
    skip_dirs: Arc<[String]>,
    rules: Arc<WalkRules>,
    skipped: Arc<AtomicU64>,
    /// For [`walk_paths`]: the only paths the walk enters or lists.
    scope: Option<Arc<Scope>>,
}

/// The part of the tree a [`walk_paths`] call covers, relative to the root.
struct Scope {
    targets: HashSet<PathBuf>,
    /// Every folder above a target, the root (empty path) included.
    above: HashSet<PathBuf>,
}

impl Scope {
    fn new(targets: &[PathBuf]) -> Scope {
        let mut above = HashSet::new();
        for t in targets {
            let mut cur = t.parent();
            while let Some(p) = cur {
                if !above.insert(p.to_path_buf()) {
                    break;
                }
                cur = p.parent();
            }
        }
        Scope {
            targets: targets.iter().cloned().collect(),
            above,
        }
    }

    /// Whether `rel` is a target or lies below one.
    fn under_target(&self, rel: &Path) -> bool {
        rel.ancestors().any(|a| self.targets.contains(a))
    }

    /// Whether the walk goes into or lists `rel`: a target, anything under
    /// one, a folder above one, or the `.gitattributes` file of such a
    /// folder (the second pass needs every file that applies to a target).
    fn admits(&self, rel: &Path, is_dir: bool) -> bool {
        if self.under_target(rel) || (is_dir && self.above.contains(rel)) {
            return true;
        }
        !is_dir
            && rel.file_name() == Some(std::ffi::OsStr::new(".gitattributes"))
            && self.above.contains(rel.parent().unwrap_or(Path::new("")))
    }
}

/// How many folder links may be followed one inside another.
///
/// Kept small because every followed folder is walked and hashed again, so
/// cross-linked folders cost one walk per ordered path of links.
const MAX_LINK_DEPTH: usize = 3;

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
    walk_scoped(opts, None)
}

/// The walk of `opts.root` restricted to `targets` (paths relative to the
/// root, files or folders, existing or not): the result lists exactly the
/// files a full [`walk`] lists at or under a target, with the same entries,
/// plus the `.gitattributes` files of the folders above each target. Used
/// to bring an index up to date after a watcher batch (story #82).
///
/// The same rules apply as in a full walk: `.gitignore` files of the folders
/// on the way down, [`WalkRules`], classification and `.gitattributes`. Two
/// things depend on files outside the targets and are not exact here:
/// entries reached through symlinks (a link is settled against every file
/// the walk lists) and `vendored_dirs` and `submodule_roots`, which only
/// cover the folders entered. Callers walk everything when a link is
/// involved. An empty `targets` lists nothing.
pub fn walk_paths(opts: &WalkOptions, targets: &[PathBuf]) -> WalkResult {
    walk_scoped(opts, Some(Arc::new(Scope::new(targets))))
}

fn walk_scoped(opts: &WalkOptions, scope: Option<Arc<Scope>>) -> WalkResult {
    let started = Instant::now();
    let root = opts.root.clone();
    let skipped = Arc::new(AtomicU64::new(0));
    let mut unit_overrides = archetypes::UnitOverrides::new();
    let (config, mut config_problems) = match &opts.config {
        Some(c) => (c.clone(), Vec::new()),
        None => config::load_with_units(&root, &mut unit_overrides),
    };
    let (rules, rule_problems) = WalkRules::new(&root, &opts.skip_dirs, &config);
    config_problems.extend(rule_problems);
    let rules = Arc::new(rules);
    let (overrides, kind_problems) = KindOverrides::new(&config);
    config_problems.extend(kind_problems);
    let overrides = Arc::new(overrides);
    let canon_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
    let ctx = Arc::new(Ctx {
        root: root.clone(),
        canon_root,
        hash: opts.hash,
        max_parse: config.index.max_parse_bytes.unwrap_or(opts.max_parse_bytes),
        overrides: Arc::clone(&overrides),
        skip_dirs: opts.skip_dirs.clone().into(),
        rules,
        skipped: Arc::clone(&skipped),
        scope,
    });

    let mut builder = walk_builder(&ctx, &root);
    builder.threads(opts.threads);
    let sink: Arc<Mutex<Vec<Local>>> = Arc::new(Mutex::new(Vec::new()));
    builder.build_parallel().run(|| {
        let mut c = Collector {
            local: Local::default(),
            sink: Arc::clone(&sink),
        };
        let ctx = Arc::clone(&ctx);
        Box::new(move |res| {
            visit(&mut c.local, &ctx, res, &[]);
            WalkState::Continue
        })
    });

    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut stats = WalkStats::default();
    let mut hash_ns = 0u128;
    let mut vendored_dirs = Vec::new();
    let mut submodule_roots = Vec::new();
    let mut routed = Vec::new();
    for l in sink
        .lock()
        .map(|mut s| std::mem::take(&mut *s))
        .unwrap_or_default()
    {
        files.extend(l.files);
        errors.extend(l.errors);
        stats.dirs += l.dirs;
        hash_ns += l.hash_ns;
        vendored_dirs.extend(l.vendored);
        submodule_roots.extend(l.submodules);
        routed.extend(l.routed);
    }
    let gone = resolve_routed(&mut files, routed, &ctx.overrides);
    errors.retain(|e| e.path.as_ref().is_none_or(|p| !gone.contains(p)));
    files.sort_by(|a, b| cmp_path_bytes(&a.rel_path, &b.rel_path));
    apply_gitattributes(&root, &mut files, &overrides, &mut errors);
    vendored_dirs.sort_by(|a, b| cmp_path_bytes(a, b));
    vendored_dirs.dedup();
    submodule_roots.sort_by(|a, b| cmp_path_bytes(a, b));
    submodule_roots.dedup();
    errors.sort_by(|a, b| {
        let key = |e: &WalkError| e.path.as_deref().map(|p| path_bytes(p).into_owned());
        key(a).cmp(&key(b)).then_with(|| a.message.cmp(&b.message))
    });
    stats.files = files.len() as u64;
    stats.errors = errors.len() as u64;
    stats.bytes = files.iter().map(|f| f.size).sum();
    stats.skipped_large = files.iter().filter(|f| f.size > ctx.max_parse).count() as u64;
    stats.symlinks = files.iter().filter(|f| f.is_symlink).count() as u64;
    stats.skipped_ignored = skipped.load(AtomicOrdering::Relaxed);
    stats.hash_ms = hash_ns as f64 / 1e6;
    stats.walk_ms = started.elapsed().as_secs_f64() * 1e3;
    WalkResult {
        files,
        stats,
        errors,
        config,
        unit_overrides,
        config_problems,
        vendored_dirs,
        submodule_roots,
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
    for f in files
        .iter_mut()
        .filter(|f| !f.is_symlink && !f.flags.contains(NodeFlags::LFS_POINTER))
    {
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

fn walk_builder(ctx: &Arc<Ctx>, root: &Path) -> WalkBuilder {
    let rules = Arc::clone(&ctx.rules);
    let skipped = Arc::clone(&ctx.skipped);
    let scope = ctx.scope.clone();
    let walk_root = ctx.root.clone();
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false) // keep dotfiles
        .git_ignore(true)
        .require_git(false) // honour .gitignore with or without a .git folder
        .parents(false) // a parent folder's ignore files must not matter
        .git_global(false) // nor the machine's global gitignore
        .git_exclude(false)
        .follow_links(false) // Atlas decides which links to follow (SDD 21)
        .filter_entry(move |e| {
            if e.depth() == 0 {
                return true;
            }
            let is_dir = e.file_type().is_some_and(|t| t.is_dir());
            if let Some(sc) = &scope {
                let rel = e.path().strip_prefix(&walk_root).unwrap_or(e.path());
                if !sc.admits(rel, is_dir) {
                    return false;
                }
            }
            let hit = rules.is_pruned_path(e.path(), is_dir);
            if hit {
                skipped.fetch_add(1, AtomicOrdering::Relaxed);
            }
            !hit
        });
    builder
}

/// True if `rel` or any folder above it is pruned.
fn target_pruned(rules: &WalkRules, rel: &Path, is_dir: bool) -> bool {
    let mut prefix = PathBuf::new();
    let n = rel.components().count();
    for (i, c) in rel.components().enumerate() {
        prefix.push(c);
        if rules.is_pruned(&prefix, is_dir || i + 1 < n) {
            return true;
        }
    }
    false
}

/// Settle the entries reached through links, once every direct file is known:
/// a link stands only if what it resolves to was walked directly.
fn resolve_routed(
    files: &mut Vec<FileEntry>,
    routed: Vec<Routed>,
    overrides: &KindOverrides,
) -> HashSet<PathBuf> {
    if routed.is_empty() {
        return HashSet::new();
    }
    let routed_rels: HashSet<&Path> = routed.iter().map(|r| r.rel.as_path()).collect();
    let direct: HashSet<PathBuf> = files
        .iter()
        .filter(|f| !f.is_symlink && !routed_rels.contains(f.rel_path.as_path()))
        .map(|f| f.rel_path.clone())
        .collect();
    let mut dirs: Option<HashSet<PathBuf>> = None;
    let mut drop_rel: HashSet<PathBuf> = HashSet::new();
    let mut demote: HashSet<PathBuf> = HashSet::new();
    let mut unlink: HashSet<PathBuf> = HashSet::new();
    for r in &routed {
        let ok = |real: &Option<PathBuf>| real.as_ref().is_some_and(|p| direct.contains(p));
        match r.kind {
            RoutedKind::Inside if !ok(&r.real) => {
                drop_rel.insert(r.rel.clone());
            }
            RoutedKind::FileLink if !ok(&r.real) => {
                demote.insert(r.rel.clone());
            }
            RoutedKind::DirLink => {
                let d = dirs.get_or_insert_with(|| {
                    let mut set = HashSet::new();
                    for p in &direct {
                        let mut cur = p.parent();
                        while let Some(c) = cur {
                            if !set.insert(c.to_path_buf()) {
                                break;
                            }
                            cur = c.parent();
                        }
                    }
                    set
                });
                if r.real.as_ref().is_some_and(|p| d.contains(p)) {
                    // Its contents stand for it: a file entry at the folder's
                    // own path would clash with the folder in the tree.
                    drop_rel.insert(r.rel.clone());
                } else {
                    unlink.insert(r.rel.clone());
                }
            }
            _ => {}
        }
    }
    if drop_rel.is_empty() && demote.is_empty() && unlink.is_empty() {
        return HashSet::new();
    }
    files.retain(|f| !drop_rel.contains(&f.rel_path));
    for f in files.iter_mut() {
        if demote.contains(&f.rel_path) {
            let kind = overrides.find(&f.rel_path).unwrap_or(FileKind::Source);
            *f = unfollowed_link(f.rel_path.clone(), kind);
        } else if unlink.contains(&f.rel_path) {
            f.link_target = None;
        }
    }
    // Read errors of entries that no longer stand are not reported.
    drop_rel.extend(demote);
    drop_rel
}

fn unfollowed_link(rel: PathBuf, kind: FileKind) -> FileEntry {
    FileEntry {
        lang: Lang::Other,
        rel_path: rel,
        size: 0,
        hash: None,
        parse: false,
        is_symlink: true,
        kind,
        flags: NodeFlags::SYMLINK,
        scan: None,
        link_target: None,
        logical_size: 0,
    }
}
fn visit(
    local: &mut Local,
    ctx: &Arc<Ctx>,
    res: Result<ignore::DirEntry, ignore::Error>,
    chain: &[PathBuf],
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
    if entry.depth() == 0 && !chain.is_empty() {
        return; // the link itself, already listed by the walk that found it
    }
    let Some(ft) = entry.file_type() else {
        return;
    };
    let root = ctx.root.as_path();
    if ft.is_dir() {
        if chain.is_empty() {
            remember_vendored(local, root, entry.path(), &ctx.skip_dirs);
        }
        // A folder with its own `.git` (file or folder) is a submodule or a
        // nested repository. Folders reached through a link are counted at
        // their real place.
        if entry.depth() > 0
            && chain.is_empty()
            && std::fs::symlink_metadata(entry.path().join(".git")).is_ok()
        {
            let p = entry.path();
            local
                .submodules
                .push(p.strip_prefix(root).unwrap_or(p).to_path_buf());
        }
        if entry.depth() > 0 && chain.is_empty() {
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
        follow_link(local, ctx, path, rel, chain);
        return;
    }
    if !ft.is_file() {
        return; // sockets, fifos, devices
    }
    let mut file = make_file(local, ctx, rel.clone(), path, entry.metadata());
    if !chain.is_empty() {
        let real = std::fs::canonicalize(path)
            .ok()
            .and_then(|c| c.strip_prefix(&ctx.canon_root).ok().map(Path::to_path_buf));
        file.flags = file.flags.union(NodeFlags::VIA_LINK);
        file.link_target = real.as_deref().and_then(|r| RepoPath::from_rel_os(r).ok());
        local.routed.push(Routed {
            rel,
            real,
            kind: RoutedKind::Inside,
        });
    }
    local.files.push(file);
}

/// A symlink (SDD 21): followed only to something inside the repository.
/// Links that leave it, point at nothing, loop or point at something the walk
/// leaves out are listed as zero-size, unparsed `SYMLINK` entries and never
/// read.
fn follow_link(local: &mut Local, ctx: &Arc<Ctx>, path: &Path, rel: PathBuf, chain: &[PathBuf]) {
    let plain = |local: &mut Local, rel: PathBuf| {
        // A link is never test or source by its own name: only an override
        // changes its kind.
        let kind = ctx.overrides.find(&rel).unwrap_or(FileKind::Source);
        local.files.push(unfollowed_link(rel, kind));
    };
    let Ok(canon) = std::fs::canonicalize(path) else {
        return plain(local, rel);
    };
    let target_rel = match canon.strip_prefix(&ctx.canon_root) {
        Ok(t) if !t.as_os_str().is_empty() => t.to_path_buf(),
        _ => return plain(local, rel), // outside the root, or the root itself
    };
    let Ok(meta) = std::fs::metadata(&canon) else {
        return plain(local, rel);
    };
    if target_pruned(&ctx.rules, &target_rel, meta.is_dir()) {
        return plain(local, rel);
    }
    let link_target = RepoPath::from_rel_os(&target_rel).ok();
    if meta.is_file() {
        let mut f = make_file(local, ctx, rel.clone(), path, std::fs::metadata(path));
        f.is_symlink = true;
        f.flags = f.flags.union(NodeFlags::SYMLINK);
        if !chain.is_empty() {
            f.flags = f.flags.union(NodeFlags::VIA_LINK);
        }
        f.link_target = link_target;
        local.routed.push(Routed {
            rel,
            real: Some(target_rel),
            kind: RoutedKind::FileLink,
        });
        local.files.push(f);
    } else if meta.is_dir() {
        // Loop guards: never into a folder that holds the link, never into
        // one already being walked through a link, never deeper than 8.
        let holds_link = path
            .parent()
            .and_then(|p| std::fs::canonicalize(p).ok())
            .is_none_or(|p| p.starts_with(&canon));
        if holds_link || chain.contains(&canon) || chain.len() >= MAX_LINK_DEPTH {
            return plain(local, rel);
        }
        let mut f = unfollowed_link(
            rel.clone(),
            ctx.overrides.find(&rel).unwrap_or(FileKind::Source),
        );
        f.link_target = link_target;
        local.routed.push(Routed {
            rel,
            real: Some(target_rel),
            kind: RoutedKind::DirLink,
        });
        local.files.push(f);
        let mut next = chain.to_vec();
        next.push(canon);
        let mut b = walk_builder(ctx, path);
        b.threads(1);
        for res in b.build() {
            visit(local, ctx, res, &next);
        }
    } else {
        plain(local, rel);
    }
}

/// Read and classify one regular file (or the file a link resolves to).
fn make_file(
    local: &mut Local,
    ctx: &Ctx,
    rel: PathBuf,
    path: &Path,
    meta: Result<std::fs::Metadata, impl std::fmt::Display>,
) -> FileEntry {
    let lang = Lang::from_path(&rel);
    let mut size = 0;
    let mut failed = false;
    match meta {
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
    if ctx.hash && !failed {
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
    let (mut kind, mut flags) = classify::classify(&rel, lang, scan.as_deref(), &ctx.overrides);
    let mut logical_size = size;
    if size < lfs::MAX_POINTER_BYTES
        && scan
            .as_deref()
            .is_some_and(|s| lfs::looks_like_pointer(s.head()))
        && let Some(n) = std::fs::read(path)
            .ok()
            .and_then(|b| lfs::parse_pointer(&b))
    {
        logical_size = n;
        flags.insert(NodeFlags::LFS_POINTER);
        if ctx.overrides.find(&rel).is_none() {
            kind = FileKind::Asset;
            flags = NodeFlags::LFS_POINTER;
        }
    }
    FileEntry {
        rel_path: rel,
        size,
        lang,
        hash: digest,
        parse: size <= ctx.max_parse && !failed && !flags.contains(NodeFlags::LFS_POINTER),
        is_symlink: false,
        kind,
        flags,
        scan,
        link_target: None,
        logical_size,
    }
}
