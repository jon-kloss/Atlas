//! Golden index snapshots (SDD 23.3): a graph pinned by a small reviewed
//! snapshot instead of a full dump.
//!
//! A snapshot is three text files, none with a path of a machine:
//!
//! - `<name>.summary.toml`: the pinned commit, schema and extractor versions,
//!   counts, and `digest`, the BLAKE3 of the full canonical dump
//!   ([`crate::dump_graph`]).
//! - `<name>.sample.txt`: the dump lines of a fixed sample of files with all
//!   their symbols, for a person to read and for a diff to show.
//! - `<name>.files.txt`: one short digest per path (every file and container,
//!   plus the `#meta`, `#alias`, `#edges` and `#sites` groups), so a failed check can
//!   name each file whose rows changed even when it is not in the sample.
//!
//! The dump covers ids, so a change to id derivation, extraction or
//! classification changes every snapshot. A regenerated snapshot is only
//! worth anything after a person has read the sample.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use atlas_core::{AtlasError, Lang, Result};
use atlas_graph::Store;

use crate::dump::{DUMP_HEADER, dump_graph};

/// Version of the snapshot file format.
pub const GOLDEN_FORMAT: u32 = 2;
/// Files in the sample.
pub const SAMPLE_FILES: usize = 200;
const SAMPLE_SEED: &str = "atlas-golden-sample-1";
/// Hex characters of a per-path digest.
const SHORT: usize = 8;
const SAMPLE_HEADER: &str = "atlas-golden-sample 1";
const FILES_HEADER: &str = "atlas-golden-files 1";

/// A snapshot freshly computed from a store.
pub struct Golden {
    pub summary: String,
    pub sample: String,
    pub files: String,
    /// The full canonical dump the snapshot was computed from.
    pub dump: Vec<u8>,
    /// Hex BLAKE3 of `dump`.
    pub digest: String,
}

/// The three committed texts of a snapshot.
pub struct Committed<'a> {
    pub summary: &'a str,
    pub sample: &'a str,
    pub files: &'a str,
}

/// The result of comparing a fresh snapshot with a committed one.
#[derive(Debug, Default)]
pub struct Diff {
    /// Summary lines that differ, as `committed` and `fresh` pairs.
    pub summary: Vec<String>,
    /// Paths (or `#` groups) whose rows differ, are missing or are new.
    pub paths: Vec<String>,
    /// Sample lines only in the committed (`-`) or only in the fresh (`+`) one.
    pub sample: Vec<String>,
    /// The digest of the full dump differs.
    pub digest_differs: bool,
}

impl Diff {
    pub fn is_empty(&self) -> bool {
        self.summary.is_empty() && self.paths.is_empty() && self.sample.is_empty()
    }
}

fn store_err(e: impl std::fmt::Display) -> AtlasError {
    AtlasError::Store(e.to_string())
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// The quoted path of a `node` line, still escaped, and the text after the
/// closing quote.
fn node_path(line: &str) -> Option<(&str, &str)> {
    let start = line.find(" path=\"")? + " path=\"".len();
    let bytes = line.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some((&line[start..i], &line[i + 1..])),
            _ => i += 1,
        }
    }
    None
}

/// Group of a dump line: the path of its node, or a `#` group.
/// `current` holds the group of the last `node` line, for metrics lines.
fn group_of<'a>(line: &'a str, current: &mut Option<&'a str>) -> Option<&'a str> {
    if line.starts_with("node ") {
        *current = node_path(line).map(|(p, _)| p);
        *current
    } else if line.starts_with("  metrics ") {
        *current
    } else if line.starts_with("meta ") || line == DUMP_HEADER {
        Some("#meta")
    } else if line.starts_with("alias ") {
        Some("#alias")
    } else if line.starts_with("edge ") || line.starts_with("orphan-metrics ") {
        Some("#edges")
    } else if line.starts_with("site ") {
        Some("#sites")
    } else {
        None
    }
}

fn bump(map: &mut BTreeMap<String, u64>, key: &str) {
    *map.entry(key.to_string()).or_insert(0) += 1;
}

fn table(out: &mut String, name: &str, map: &BTreeMap<String, u64>) {
    let _ = writeln!(out, "\n[{name}]");
    for (k, v) in map {
        let _ = writeln!(out, "{k} = {v}");
    }
}

/// Compute the snapshot of the graph in `store`. `commit` is the pinned
/// commit of the repository, when it has one.
pub fn snapshot(store: &Store, name: &str, commit: Option<&str>) -> Result<Golden> {
    let mut dump = Vec::new();
    dump_graph(store, &mut dump)?;
    let text = std::str::from_utf8(&dump).map_err(store_err)?;
    let digest = hex(blake3::hash(&dump).as_bytes());

    let mut groups: BTreeMap<&str, blake3::Hasher> = BTreeMap::new();
    let mut file_keys: Vec<(u64, &str)> = Vec::new();
    let (mut files, mut units, mut modules, mut symbols) = (0u64, 0u64, 0u64, 0u64);
    let (mut edges, mut sites) = (0u64, 0u64);
    let mut by_kind = BTreeMap::new();
    let mut by_lang = BTreeMap::new();
    let mut by_symbol = BTreeMap::new();
    let mut flagged: BTreeMap<String, u64> = BTreeMap::new();
    let mut current = None;
    for line in text.lines() {
        let Some(group) = group_of(line, &mut current) else {
            continue;
        };
        let h = groups.entry(group).or_default();
        h.update(line.as_bytes());
        h.update(b"\n");
        if line.starts_with("edge ") {
            edges += 1;
        } else if line.starts_with("site ") {
            sites += 1;
        }
        if !line.starts_with("node ") {
            continue;
        }
        let mut parts = line.split(' ');
        let kind_sub = parts.nth(2).unwrap_or("");
        let (kind, sub) = kind_sub.split_once('/').unwrap_or((kind_sub, ""));
        let rest = node_path(line).map_or("", |(_, r)| r);
        let lang = rest
            .rfind(" lang=")
            .and_then(|i| rest[i + 6..].split(' ').next())
            .unwrap_or("");
        let flags = rest
            .rfind(" flags=")
            .map_or("", |i| rest[i + 7..].split(' ').next().unwrap_or(""));
        match kind {
            "File" => {
                files += 1;
                bump(&mut by_kind, sub);
                bump(&mut by_lang, lang);
                let key = blake3::hash(format!("{SAMPLE_SEED}\0{group}").as_bytes());
                file_keys.push((
                    u64::from_le_bytes(key.as_bytes()[..8].try_into().unwrap()),
                    group,
                ));
                for f in flags.split('|') {
                    if matches!(
                        f,
                        "GENERATED" | "VENDORED" | "SYMLINK" | "LFS_POINTER" | "MINIFIED"
                    ) {
                        *flagged.entry(f.to_ascii_lowercase()).or_insert(0) += 1;
                    }
                }
            }
            "Unit" => units += 1,
            "Module" => modules += 1,
            "Symbol" => {
                symbols += 1;
                bump(&mut by_symbol, sub);
            }
            _ => {}
        }
    }
    let mut problems = BTreeMap::new();
    for p in store.parse_problems()? {
        bump(&mut problems, &format!("{:?}", p.problem));
    }

    // The sample: the files with the smallest keys, with every row of them.
    file_keys.sort();
    let chosen: BTreeSet<&str> = file_keys
        .iter()
        .take(SAMPLE_FILES)
        .map(|(_, p)| *p)
        .collect();
    let mut sample = format!("{SAMPLE_HEADER}\n");
    let mut current = None;
    for line in text.lines() {
        if let Some(g) = group_of(line, &mut current)
            && chosen.contains(g)
        {
            sample.push_str(line);
            sample.push('\n');
        }
    }

    let mut files_txt = format!("{FILES_HEADER}\n");
    for (g, h) in &groups {
        let d = hex(h.finalize().as_bytes());
        let _ = writeln!(files_txt, "{} {}", &d[..SHORT], g);
    }

    let mut s = String::new();
    let _ = writeln!(
        s,
        "# Atlas golden index snapshot. Regenerate only after reading the sample;\n\
         # see docs/reports/m1/golden-index.md."
    );
    let _ = writeln!(s, "golden_format = {GOLDEN_FORMAT}");
    let _ = writeln!(s, "name = \"{name}\"");
    let _ = writeln!(s, "commit = \"{}\"", commit.unwrap_or(""));
    let _ = writeln!(s, "atlas_version = \"{}\"", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(s, "dump_format = \"{DUMP_HEADER}\"");
    let _ = writeln!(s, "extract_format = {}", atlas_parse::EXTRACT_FORMAT);
    let _ = writeln!(s, "digest = \"blake3:{digest}\"");
    let _ = writeln!(s, "dump_lines = {}", text.lines().count());
    let _ = writeln!(s, "dump_bytes = {}", dump.len());
    let _ = writeln!(s, "sample_files = {}", chosen.len());
    let _ = writeln!(s, "\n[counts]");
    let _ = writeln!(s, "files = {files}");
    let _ = writeln!(s, "units = {units}");
    let _ = writeln!(s, "modules = {modules}");
    let _ = writeln!(s, "symbols = {symbols}");
    let _ = writeln!(s, "edges = {edges}");
    let _ = writeln!(s, "sites = {sites}");
    // Derived and not dumped (story #315): only its size is pinned.
    let _ = writeln!(s, "text_rows = {}", store.text_rows()?);
    for k in [
        "generated",
        "vendored",
        "symlink",
        "lfs_pointer",
        "minified",
    ] {
        let _ = writeln!(s, "{k} = {}", flagged.get(k).copied().unwrap_or(0));
    }
    table(&mut s, "files_by_kind", &by_kind);
    table(&mut s, "files_by_language", &by_lang);
    table(&mut s, "symbols_by_kind", &by_symbol);
    table(&mut s, "problem_files_by_kind", &problems);
    let _ = writeln!(s, "\n[extractor_fingerprints]");
    if let Ok(q) = atlas_parse::Queries::new() {
        for lang in Lang::ALL {
            let f = q.fingerprint(lang);
            if f != 0 {
                let _ = writeln!(s, "{lang:?} = \"{f:016x}\"");
            }
        }
    }

    Ok(Golden {
        summary: s,
        sample,
        files: files_txt,
        dump,
        digest,
    })
}

fn same_text(l: &str) -> bool {
    !l.starts_with("atlas_version")
}

/// Compare a fresh snapshot with the committed texts. The `atlas_version`
/// line is informational and ignored.
pub fn compare(fresh: &Golden, committed: &Committed<'_>) -> Diff {
    let mut d = Diff::default();
    let a: Vec<&str> = committed.summary.lines().filter(|l| same_text(l)).collect();
    let b: Vec<&str> = fresh.summary.lines().filter(|l| same_text(l)).collect();
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied(), b.get(i).copied());
        if x != y {
            d.summary.push(format!(
                "committed: {}\n         fresh: {}",
                x.unwrap_or("(none)"),
                y.unwrap_or("(none)")
            ));
        }
    }
    d.digest_differs = !committed
        .summary
        .contains(&format!("digest = \"blake3:{}\"", fresh.digest));

    let parse = |t: &'_ str| -> BTreeMap<String, String> {
        t.lines()
            .skip(1)
            .filter_map(|l| l.split_once(' '))
            .map(|(h, p)| (p.to_string(), h.to_string()))
            .collect()
    };
    let (old, new) = (parse(committed.files), parse(&fresh.files));
    let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for k in keys {
        match (old.get(k), new.get(k)) {
            (Some(x), Some(y)) if x == y => {}
            (Some(_), Some(_)) => d.paths.push(format!("changed  {k}")),
            (Some(_), None) => d.paths.push(format!("missing  {k}")),
            (None, _) => d.paths.push(format!("new      {k}")),
        }
    }

    let old_s: BTreeSet<&str> = committed.sample.lines().collect();
    let new_s: BTreeSet<&str> = fresh.sample.lines().collect();
    for l in committed.sample.lines() {
        if !new_s.contains(l) {
            d.sample.push(format!("- {l}"));
        }
    }
    for l in fresh.sample.lines() {
        if !old_s.contains(l) {
            d.sample.push(format!("+ {l}"));
        }
    }
    d
}
