//! Reads one commit of a repository the way the live pipeline would read the
//! same files on disk: which files are indexed, their kind, their measure and
//! their content hash, all from git objects with nothing checked out.
//!
//! - Left out, as the walk leaves them out (SDD 21, `atlas-walk`): `.git`,
//!   `.atlas`, every folder named in the walk's `skip_dirs` (vendored code),
//!   the `[index] ignore` patterns of `.atlas/atlas.toml`, and paths matched
//!   by the `.gitignore` and `.ignore` files of the tree. Submodules are
//!   left out (the walk sees an empty folder).
//! - Kind: `atlas-walk` classification with the tree's `.gitattributes`.
//! - Measure (SDD 4.1): assets by stored bytes; every other file by its code
//!   lines (`atlas-parse`: non-blank, non-comment where the language has a
//!   grammar, non-blank otherwise and for files over the parse limit);
//!   symbolic links measure 0 lines.
//! - Content hash: BLAKE3 of the stored blob bytes (SDD 18.4).
//!
//! Blob bytes are the stored bytes: no line-ending conversion and no
//! filters (see `atlas_git::list_tree`).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow};
use atlas_core::{FileKind, Lang, NodeFlags, RepoConfig, RepoPath};
use atlas_git::{FileMode, GitRepo, TreeFile};
use atlas_layout::Measure;
use atlas_parse::{LineCounts, Queries, ThreadCtx, count_lines_unparsed, extract_file};
use atlas_walk::gitattributes::{self, AttrFile, GitAttributes};
use atlas_walk::scan::scan_bytes;
use atlas_walk::{ContentScan, FileEntry, KindOverrides, WalkOptions, WalkRules};
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// A git object id.
pub type Oid = [u8; 20];

/// One indexed file of a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Indexed {
    pub path: RepoPath,
    pub blob: Oid,
    pub symlink: bool,
    pub size: u64,
    pub kind: FileKind,
    pub measure: Measure,
    /// `None` for a symbolic link, as the walk leaves it.
    pub hash: Option<[u8; 32]>,
}

/// Facts about a blob that do not depend on its path, apart from its
/// language.
#[derive(Clone)]
struct Blob {
    scan: ContentScan,
    /// The real size named by a Git LFS pointer.
    lfs: Option<u64>,
    lines: LineCounts,
    hash: [u8; 32],
}

/// Counts of what [`Reader::index`] left out, for the report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    /// `.git`, `.atlas`, `skip_dirs` and `[index] ignore`.
    pub walk_rules: usize,
    /// `.gitignore` and `.ignore` files of the tree.
    pub ignore_files: usize,
    pub submodules: usize,
}

/// Reads commits of one repository, caching blob facts across commits.
pub struct Reader<'q> {
    pub repo: GitRepo,
    gix: gix::Repository,
    ctx: ThreadCtx<'q>,
    blobs: HashMap<(Oid, Lang, bool), Blob>,
    /// Text of the rule files (`.gitignore`, `.ignore`, `.gitattributes`,
    /// `.atlas/atlas.toml`) by blob.
    texts: HashMap<Oid, String>,
    buf: Vec<u8>,
}

/// The ignore files of one folder: `.ignore` before `.gitignore`, as the
/// `ignore` crate ranks them.
struct DirIgnores {
    dir: Vec<u8>,
    matchers: Vec<Gitignore>,
}

impl<'q> Reader<'q> {
    pub fn open(root: &Path, queries: &'q Queries) -> Result<Reader<'q>> {
        let repo = atlas_git::open(root)
            .map_err(|e| anyhow!("{e}"))?
            .with_context(|| format!("no git repository at {}", root.display()))?;
        if !repo.prefix().is_root() {
            anyhow::bail!("--repo must be the top folder of a git checkout");
        }
        let gix = gix::open_opts(root, gix::open::Options::isolated())
            .with_context(|| format!("opening {}", root.display()))?;
        Ok(Reader {
            repo,
            gix,
            ctx: ThreadCtx::new(queries),
            blobs: HashMap::new(),
            texts: HashMap::new(),
            buf: Vec::new(),
        })
    }

    /// Author time of a commit, Unix seconds (the time `atlas-git` uses for
    /// first commits).
    pub fn author_time(&self, id: Oid) -> Result<i64> {
        let c = self
            .gix
            .find_commit(gix::ObjectId::from(id))
            .context("reading a commit")?;
        Ok(c.author().context("reading a commit author")?.seconds())
    }

    /// Whether a commit names a parent (in a shallow history, the oldest
    /// fetched commit does, though the parent is not there).
    pub fn has_parents(&self, id: Oid) -> Result<bool> {
        let c = self
            .gix
            .find_commit(gix::ObjectId::from(id))
            .context("reading a commit")?;
        Ok(c.parent_ids().next().is_some())
    }

    fn text(&mut self, blob: Oid) -> Result<String> {
        if let Some(t) = self.texts.get(&blob) {
            return Ok(t.clone());
        }
        atlas_git::read_blob(&self.repo, blob, &mut self.buf).map_err(|e| anyhow!("{e}"))?;
        let t = String::from_utf8_lossy(&self.buf).into_owned();
        self.texts.insert(blob, t.clone());
        Ok(t)
    }

    /// The bytes of a blob.
    pub fn bytes(&mut self, blob: Oid) -> Result<Vec<u8>> {
        atlas_git::read_blob(&self.repo, blob, &mut self.buf).map_err(|e| anyhow!("{e}"))?;
        Ok(self.buf.clone())
    }

    /// Every indexed file of `commit`, sorted by path.
    pub fn index(&mut self, commit: Oid) -> Result<(Vec<Indexed>, Skipped)> {
        let listing = atlas_git::list_tree(&self.repo, commit).map_err(|e| anyhow!("{e}"))?;
        let mut skipped = Skipped::default();

        // The walk's own rules and `.atlas/atlas.toml`.
        let config = match listing
            .iter()
            .find(|f| f.path.as_bytes() == b".atlas/atlas.toml" && f.mode != FileMode::Symlink)
        {
            Some(f) => atlas_walk::config::parse_config(&self.text(f.blob)?).0,
            None => RepoConfig::default(),
        };
        let defaults = WalkOptions::new("");
        let (rules, _) = WalkRules::new(Path::new(""), &defaults.skip_dirs, &config);
        let (overrides, _) = KindOverrides::new(&config);
        let max_parse = config
            .index
            .max_parse_bytes
            .unwrap_or(defaults.max_parse_bytes);

        // Ignore files, by folder.
        let mut ignores: BTreeMap<Vec<u8>, Vec<(u8, Gitignore)>> = BTreeMap::new();
        for f in &listing {
            let name = f.path.file_name().unwrap_or_default();
            let rank = match name {
                b".ignore" => 0u8,
                b".gitignore" => 1,
                _ => continue,
            };
            if f.mode == FileMode::Symlink || f.mode == FileMode::Submodule {
                continue;
            }
            let text = self.text(f.blob)?;
            let mut b = GitignoreBuilder::new("");
            for line in text.lines() {
                // A line that does not parse is skipped, as the walk does.
                let _ = b.add_line(None, line);
            }
            if let Ok(g) = b.build() {
                let dir = f.path.parent().unwrap_or_default().as_bytes().to_vec();
                ignores.entry(dir).or_default().push((rank, g));
            }
        }
        let ignores: Vec<DirIgnores> = ignores
            .into_iter()
            .map(|(dir, mut v)| {
                v.sort_by_key(|(r, _)| *r);
                DirIgnores {
                    dir,
                    matchers: v.into_iter().map(|(_, g)| g).collect(),
                }
            })
            .collect();
        let by_dir: HashMap<&[u8], &DirIgnores> =
            ignores.iter().map(|d| (d.dir.as_slice(), d)).collect();

        let mut kept: Vec<&TreeFile> = Vec::with_capacity(listing.len());
        let mut dir_memo: HashMap<Vec<u8>, Exclusion> = HashMap::new();
        for f in &listing {
            if f.mode == FileMode::Submodule {
                skipped.submodules += 1;
                continue;
            }
            let p = f.path.as_bytes();
            let parent = f.path.parent().unwrap_or_default();
            let ex = match dir_excluded(parent.as_bytes(), &rules, &by_dir, &mut dir_memo) {
                Exclusion::No => excluded(p, false, &rules, &by_dir),
                e => e,
            };
            match ex {
                Exclusion::No => kept.push(f),
                Exclusion::WalkRules => skipped.walk_rules += 1,
                Exclusion::IgnoreFile => skipped.ignore_files += 1,
            }
        }

        // `.gitattributes` of the indexed files, as the walk's second pass.
        let mut attrs = GitAttributes::default();
        for f in &kept {
            if f.path.file_name() == Some(b".gitattributes".as_slice())
                && f.mode != FileMode::Symlink
                && f.size <= gitattributes::MAX_BYTES
            {
                let dir = os(&f.path.parent().unwrap_or_default());
                let text = self.text(f.blob)?;
                attrs.insert(dir, AttrFile::parse(&text));
            }
        }

        let mut out = Vec::with_capacity(kept.len());
        for f in kept {
            let rel = os(&f.path);
            if f.mode == FileMode::Symlink {
                // As the walk: zero size, unparsed, source unless overridden.
                let kind = overrides.find(&rel).unwrap_or(FileKind::Source);
                out.push(Indexed {
                    path: f.path.clone(),
                    blob: f.blob,
                    symlink: true,
                    size: 0,
                    kind,
                    measure: Measure::Lines(0),
                    hash: None,
                });
                continue;
            }
            let lang = Lang::from_path(&rel);
            let blob = self.blob(f.blob, lang, f.size > max_parse)?;
            let a = if attrs.is_empty() {
                gitattributes::Attrs::default()
            } else {
                attrs.lookup(&rel)
            };
            let (mut kind, _flags) =
                atlas_walk::classify::classify_with(&rel, lang, Some(&blob.scan), &overrides, a);
            // A Git LFS pointer is an asset of the size it names, as the
            // walk reads it (#69), unless an override names its kind.
            let size = blob.lfs.unwrap_or(f.size);
            if blob.lfs.is_some() && overrides.find(&rel).is_none() {
                kind = FileKind::Asset;
            }
            let measure = if kind == FileKind::Asset {
                Measure::AssetBytes(size)
            } else {
                Measure::Lines(blob.lines.code)
            };
            out.push(Indexed {
                path: f.path.clone(),
                blob: f.blob,
                symlink: false,
                size: f.size,
                kind,
                measure,
                hash: Some(blob.hash),
            });
        }
        Ok((out, skipped))
    }

    fn blob(&mut self, id: Oid, lang: Lang, large: bool) -> Result<Blob> {
        if let Some(b) = self.blobs.get(&(id, lang, large)) {
            return Ok(b.clone());
        }
        atlas_git::read_blob(&self.repo, id, &mut self.buf).map_err(|e| anyhow!("{e}"))?;
        let scan = scan_bytes(&self.buf);
        let lines = if large {
            count_lines_unparsed(&scan)
        } else {
            extract_file(&mut self.ctx, lang, &self.buf).lines
        };
        let lfs = (self.buf.len() < atlas_walk::lfs::MAX_POINTER_BYTES as usize
            && atlas_walk::lfs::looks_like_pointer(scan.head()))
        .then(|| atlas_walk::lfs::parse_pointer(&self.buf))
        .flatten();
        let b = Blob {
            lfs,
            scan,
            lines,
            hash: *blake3::hash(&self.buf).as_bytes(),
        };
        self.blobs.insert((id, lang, large), b.clone());
        Ok(b)
    }
}

/// The relative path on this system.
pub fn os(p: &RepoPath) -> PathBuf {
    p.to_os(Path::new(""))
}

/// A [`FileEntry`] with what unit discovery reads (path, symlink).
pub fn entry(f: &Indexed) -> FileEntry {
    FileEntry {
        rel_path: os(&f.path),
        size: f.size,
        lang: Lang::Other,
        hash: f.hash,
        parse: false,
        is_symlink: f.symlink,
        kind: f.kind,
        flags: NodeFlags::EMPTY,
        scan: None,
        link_target: None,
        logical_size: f.size,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exclusion {
    No,
    WalkRules,
    IgnoreFile,
}

/// Whether the folder `dir` (or a folder above it) is left out.
fn dir_excluded(
    dir: &[u8],
    rules: &WalkRules,
    ignores: &HashMap<&[u8], &DirIgnores>,
    memo: &mut HashMap<Vec<u8>, Exclusion>,
) -> Exclusion {
    if dir.is_empty() {
        return Exclusion::No;
    }
    if let Some(e) = memo.get(dir) {
        return *e;
    }
    let e = match dir_excluded(up(dir), rules, ignores, memo) {
        Exclusion::No => excluded(dir, true, rules, ignores),
        e => e,
    };
    memo.insert(dir.to_vec(), e);
    e
}

/// Whether `path` itself is left out, given that no folder above it is.
fn excluded(
    path: &[u8],
    is_dir: bool,
    rules: &WalkRules,
    ignores: &HashMap<&[u8], &DirIgnores>,
) -> Exclusion {
    let rel = PathBuf::from(String::from_utf8_lossy(path).into_owned());
    if rules.is_pruned(&rel, is_dir) {
        return Exclusion::WalkRules;
    }
    // The deepest ignore file with an opinion decides; `.ignore` before
    // `.gitignore` in one folder.
    let mut dir = up(path);
    loop {
        if let Some(di) = ignores.get(dir) {
            let below = if dir.is_empty() {
                path
            } else {
                &path[dir.len() + 1..]
            };
            let below = Path::new(std::str::from_utf8(below).unwrap_or(""));
            for g in &di.matchers {
                match g.matched(below, is_dir) {
                    Match::Ignore(_) => return Exclusion::IgnoreFile,
                    Match::Whitelist(_) => return Exclusion::No,
                    Match::None => {}
                }
            }
        }
        if dir.is_empty() {
            return Exclusion::No;
        }
        dir = up(dir);
    }
}

/// The folder holding `path`; empty for a top-level entry.
fn up(path: &[u8]) -> &[u8] {
    path.iter()
        .rposition(|&b| b == b'/')
        .map_or(&[][..], |i| &path[..i])
}
