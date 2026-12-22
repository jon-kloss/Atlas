//! District explanations (SDD 5.2 and 6.4). Detect the role and the ability
//! to run independently, then apply each exact-root override separately.
//!
//! In `.atlas/atlas.toml`, use a slash-separated unit root or `.` for the
//! repository itself. Either field can be omitted. Accepted archetypes are
//! game, mobile, web, service, cli, data, embedded, infrastructure, library
//! and generic. A deployability edit also updates a library/generic fallback.
//! Explicit libraries never get a wall, even if the manifest names a binary.
//!
//! ```toml
//! [units."apps/api"]
//! archetype = "service"
//! deployable = true
//! ```

mod manifests;
mod rules;

use std::collections::BTreeMap;
use std::sync::LazyLock;

use atlas_core::{Import, ImportForm, Lang, NodeFlags, RepoPath};
use globset::{Candidate, GlobBuilder, GlobSet, GlobSetBuilder};

use crate::units::{bounded_text, candidate_of, unresolved_link};
use crate::{FileEntry, Tree};

use self::rules::RULES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Archetype {
    Game,
    Mobile,
    Web,
    Service,
    Cli,
    Data,
    Embedded,
    Infrastructure,
    Library,
    Generic,
}

impl Archetype {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "library" => Some(Self::Library),
            "generic" => Some(Self::Generic),
            _ => RULES.iter().find(|r| r.name == name).map(|r| r.kind),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnitOverride {
    pub archetype: Option<Archetype>,
    pub deployable: Option<bool>,
}

pub type UnitOverrides = BTreeMap<RepoPath, UnitOverride>;

/// A representative witness. The reason is a shipped pattern, package
/// name or target kind, never arbitrary text copied from a source file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Evidence {
    pub path: RepoPath,
    pub reason: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct District {
    pub root: RepoPath,
    pub archetype: Archetype,
    pub flags: NodeFlags,
    /// Before overrides. A fallback cites the manifest or runnable target.
    pub detected: Archetype,
    pub evidence: Evidence,
    /// Independent of the winning archetype, retained even if overridden.
    pub runnable: Option<Evidence>,
    pub applied: UnitOverride,
}

struct Patterns {
    files: GlobSet,
    keys: Vec<(usize, &'static str)>,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
    let mut files = GlobSetBuilder::new();
    let mut keys = Vec::new();
    for (index, rule) in RULES.iter().enumerate() {
        for &pattern in rule.files {
            let glob = GlobBuilder::new(pattern)
                .literal_separator(true)
                .build()
                .expect("shipped archetype pattern");
            files.add(glob);
            keys.push((index, pattern));
        }
    }
    Patterns {
        files: files.build().expect("shipped archetype rules"),
        keys,
    }
});

#[derive(Default)]
struct Facts {
    matched: Option<(usize, Evidence)>,
    runnable: Option<Evidence>,
    manifest: Option<RepoPath>,
    cargo_auto: bool,
    cargo_bin: Option<RepoPath>,
    go_module: bool,
    go_main: Option<RepoPath>,
}

fn keep_min<T: Ord>(slot: &mut Option<T>, item: T) {
    if slot.as_ref().is_none_or(|old| item < *old) {
        *slot = Some(item);
    }
}

impl Facts {
    fn hit(&mut self, rank: usize, path: &RepoPath, reason: &'static str) {
        let item = Evidence {
            path: path.clone(),
            reason,
        };
        keep_min(&mut self.matched, (rank, item));
    }

    fn package(&mut self, path: &RepoPath, module: &str) {
        self.match_module(path, module, None);
    }

    fn match_module(&mut self, path: &RepoPath, module: &str, separator: Option<&str>) {
        for (rank, rule) in RULES.iter().enumerate() {
            for &name in rule.imports {
                if let Some(tail) = module.strip_prefix(name)
                    && (tail.is_empty() || separator.is_some_and(|sep| tail.starts_with(sep)))
                {
                    self.hit(rank, path, name);
                    return;
                }
            }
        }
    }

    fn runs(&mut self, path: &RepoPath, reason: &'static str) {
        let item = Evidence {
            path: path.clone(),
            reason,
        };
        keep_min(&mut self.runnable, item);
    }

    fn binary(&mut self, path: &RepoPath, reason: &'static str) {
        self.runs(path, reason);
        self.target(Archetype::Cli, path, reason);
    }

    fn target(&mut self, kind: Archetype, path: &RepoPath, reason: &'static str) {
        let rank = RULES.iter().position(|r| r.kind == kind).unwrap();
        self.hit(rank, path, reason);
    }

    fn finish(mut self, root: &RepoPath, applied: UnitOverride) -> District {
        if self.cargo_auto
            && let Some(path) = self.cargo_bin.take()
        {
            self.binary(&path, "Cargo binary");
        }
        if self.go_module
            && let Some(path) = self.go_main.take()
        {
            self.binary(&path, "package main");
        }
        let deployable = applied.archetype != Some(Archetype::Library)
            && applied.deployable.unwrap_or(self.runnable.is_some());
        let fallback = |runs| {
            if runs {
                Archetype::Generic
            } else {
                Archetype::Library
            }
        };
        let (detected, evidence, effective) = match self.matched {
            Some((rank, evidence)) => (RULES[rank].kind, evidence, RULES[rank].kind),
            None => {
                let evidence = self.runnable.clone().unwrap_or_else(|| Evidence {
                    path: self.manifest.unwrap_or_else(|| root.clone()),
                    reason: "no runnable target",
                });
                (
                    fallback(self.runnable.is_some()),
                    evidence,
                    fallback(deployable),
                )
            }
        };
        District {
            root: root.clone(),
            archetype: applied.archetype.unwrap_or(effective),
            flags: if deployable {
                NodeFlags::DEPLOYABLE
            } else {
                NodeFlags::EMPTY
            },
            detected,
            evidence,
            runnable: self.runnable,
            applied,
        }
    }
}

/// One explanation per unit in tree order. Use the same files as build_tree.
/// Supply the parse stage's imports by file index (or |_| &[] before parsing)
/// and a bounded reader such as crate::units::disk_reader. No package manager,
/// build file or script is invoked.
pub fn classify_units<'a>(
    tree: &Tree,
    files: &[FileEntry],
    overrides: &UnitOverrides,
    read: &dyn Fn(&RepoPath) -> Option<Vec<u8>>,
    imports: impl Fn(usize) -> &'a [Import],
) -> Vec<District> {
    let mut facts: Vec<_> = tree.units.iter().map(|_| Facts::default()).collect();
    let mut matches = Vec::new();
    for (i, file) in files.iter().enumerate() {
        let Some(index) = tree.file_unit[i] else {
            continue;
        };
        let skip = NodeFlags::VENDORED | NodeFlags::LFS_POINTER;
        if unresolved_link(file) || !(file.flags & skip).is_empty() {
            continue;
        }
        let Ok(path) = RepoPath::from_rel_os(&file.rel_path) else {
            continue;
        };
        let unit = &tree.units[index];
        let f = &mut facts[index];
        let start = unit.root.as_bytes().len() + usize::from(!unit.root.is_root());
        let rel = &path.as_bytes()[start..];
        // Match the path in this unit, read the target validated by the walk.
        let text = || bounded_text(file.link_target.as_ref().unwrap_or(&path), read);
        if let Some((folder, kind)) = candidate_of(&path)
            && folder == unit.root
        {
            if kind == unit.manifest {
                keep_min(&mut f.manifest, path.clone());
            }
            f.manifest(&path, kind, text);
        }
        if rel == b"Dockerfile" {
            f.runs(&path, "Dockerfile");
        }
        if manifests::cargo_bin(rel) {
            keep_min(&mut f.cargo_bin, path.clone());
        }
        if file.flags.contains(NodeFlags::TEST) {
            continue;
        }
        // Generated sources can still declare the module's main package.
        if file.lang == Lang::Go
            && file.parse
            && !rel.ends_with(b"_test.go")
            && text().is_some_and(|s| manifests::go_main(&s))
        {
            keep_min(&mut f.go_main, path.clone());
        }
        if file.flags.contains(NodeFlags::GENERATED) {
            continue;
        }
        PATTERNS
            .files
            .matches_candidate_into(&Candidate::from_bytes(rel), &mut matches);
        for &m in &matches {
            let (rank, pattern) = PATTERNS.keys[m];
            f.hit(rank, &path, pattern);
        }
        let separator = match file.lang {
            Lang::Rust => Some("::"),
            Lang::Python | Lang::Java | Lang::CSharp => Some("."),
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx | Lang::Go => Some("/"),
            _ => None,
        };
        for import in imports(i) {
            if import.level == 0 && import.form != ImportForm::ModDecl {
                f.match_module(&path, &import.module, separator);
            }
        }
    }
    tree.units
        .iter()
        .zip(facts)
        .map(|(u, f)| f.finish(&u.root, overrides.get(&u.root).copied().unwrap_or_default()))
        .collect()
}
