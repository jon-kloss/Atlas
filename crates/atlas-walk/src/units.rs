//! Units from manifests (SDD 5.2): a unit is any folder that holds a package,
//! crate or project manifest. Manifests are read as data, never run.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use atlas_core::RepoPath;

use crate::FileEntry;

/// Manifests larger than this are not read; the unit takes its folder name.
pub const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
/// Unit names are cut to this many bytes.
pub const MAX_NAME_BYTES: usize = 200;

/// The kinds of manifest, in the order that picks the one naming a folder
/// holding several.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ManifestKind {
    PackageJson,
    CargoToml,
    GoMod,
    CsProj,
    PomXml,
    BuildGradle,
    PyProject,
    SetupPy,
    CMake,
    GodotProject,
    UnityProject,
    UnrealProject,
    /// A folder with its own `.git`, found by the walk (`WalkResult::submodule_roots`)
    /// and not already a unit by a manifest. Only [`discover_units_with`] produces it.
    Submodule,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    /// The unit's folder; the empty path for the repository root.
    pub root: RepoPath,
    pub manifest: ManifestKind,
    /// Untrusted text, at most [`MAX_NAME_BYTES`] bytes.
    pub name: String,
}

struct Candidate {
    kind: ManifestKind,
    /// File name (for `.csproj` and `.uproject`, the stem source).
    path: RepoPath,
}

fn ends_with_ci(name: &[u8], ext: &[u8]) -> bool {
    name.len() > ext.len() && name[name.len() - ext.len()..].eq_ignore_ascii_case(ext)
}

/// The folder and candidate a file stands for, if it is a manifest by name.
pub(crate) fn candidate_of(path: &RepoPath) -> Option<(RepoPath, ManifestKind)> {
    let name = path.file_name()?;
    let kind = match name {
        b"package.json" => ManifestKind::PackageJson,
        b"Cargo.toml" => ManifestKind::CargoToml,
        b"go.mod" => ManifestKind::GoMod,
        b"pom.xml" => ManifestKind::PomXml,
        b"build.gradle" | b"build.gradle.kts" => ManifestKind::BuildGradle,
        b"pyproject.toml" => ManifestKind::PyProject,
        b"setup.py" => ManifestKind::SetupPy,
        b"CMakeLists.txt" => ManifestKind::CMake,
        b"project.godot" => ManifestKind::GodotProject,
        b"ProjectVersion.txt" => {
            let dir = path.parent()?;
            if dir.file_name() != Some(b"ProjectSettings") {
                return None;
            }
            return Some((dir.parent()?, ManifestKind::UnityProject));
        }
        _ if ends_with_ci(name, b".csproj") => ManifestKind::CsProj,
        _ if ends_with_ci(name, b".uproject") => ManifestKind::UnrealProject,
        _ => return None,
    };
    Some((path.parent()?, kind))
}

fn clean(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s.chars().any(char::is_control) {
        return None;
    }
    let mut end = s.len().min(MAX_NAME_BYTES);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    Some(s[..end].to_string())
}

fn stem(file: &RepoPath) -> Option<String> {
    let name = String::from_utf8_lossy(file.file_name()?).into_owned();
    let dot = name.rfind('.')?;
    clean(&name[..dot])
}

fn folder_name(root: &RepoPath, repo_name: &str) -> String {
    match root.file_name() {
        Some(n) => clean(&String::from_utf8_lossy(n)),
        None => clean(repo_name),
    }
    .unwrap_or_else(|| "unnamed".to_string())
}

pub(crate) fn bounded_text(
    path: &RepoPath,
    read: &dyn Fn(&RepoPath) -> Option<Vec<u8>>,
) -> Option<String> {
    read(path)
        .filter(|b| b.len() <= MAX_MANIFEST_BYTES)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// `None`: the manifest does not make a unit. `Some(name)`: it does, with
/// that name when one could be read.
fn resolve(c: &Candidate, read: &dyn Fn(&RepoPath) -> Option<Vec<u8>>) -> Option<Option<String>> {
    let text = || bounded_text(&c.path, read);
    match c.kind {
        ManifestKind::CsProj | ManifestKind::UnrealProject => Some(stem(&c.path)),
        ManifestKind::PackageJson => {
            let name = text().and_then(|t| {
                let v: serde_json::Value =
                    serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()?;
                clean(v.get("name")?.as_str()?)
            });
            Some(name)
        }
        ManifestKind::CargoToml => match text().and_then(|t| t.parse::<toml::Table>().ok()) {
            // A parsed manifest without [package] is a virtual workspace.
            Some(t) => t
                .get("package")
                .and_then(|p| p.as_table())
                .map(|p| p.get("name").and_then(|n| n.as_str()).and_then(clean)),
            None => Some(None),
        },
        ManifestKind::PyProject => {
            let name = text().and_then(|t| {
                let t = t.parse::<toml::Table>().ok()?;
                let from = |a: &str, b: Option<&str>| {
                    let mut v = t.get(a)?;
                    if let Some(b) = b {
                        v = v.get(b)?;
                    }
                    clean(v.get("name")?.as_str()?)
                };
                from("project", None).or_else(|| from("tool", Some("poetry")))
            });
            Some(name)
        }
        ManifestKind::GoMod => Some(text().and_then(|t| go_module_name(&t))),
        ManifestKind::PomXml => Some(text().and_then(|t| pom_artifact_id(&t))),
        ManifestKind::GodotProject => Some(text().and_then(|t| godot_name(&t))),
        ManifestKind::CMake => match text() {
            Some(t) => cmake_target(&t).map(|(name, _)| name),
            None => Some(None),
        },
        ManifestKind::BuildGradle
        | ManifestKind::SetupPy
        | ManifestKind::UnityProject
        | ManifestKind::Submodule => Some(None),
    }
}

fn go_module_name(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("").trim();
        if let Some(rest) = line.strip_prefix("module")
            && rest.starts_with(|c: char| c.is_whitespace() || c == '"' || c == '`')
        {
            let path = rest.trim().trim_matches(|c| c == '"' || c == '`');
            if path.starts_with('(') {
                return None;
            }
            let mut segs = path.rsplit('/');
            let last = segs.next().unwrap_or(path);
            // A major-version suffix (`/v3`) is not a name; use the segment before it.
            let is_major = last.len() > 1
                && last.starts_with('v')
                && last[1..].bytes().all(|b| b.is_ascii_digit());
            return clean(if is_major {
                segs.next().unwrap_or(last)
            } else {
                last
            });
        }
    }
    None
}

/// First `<artifactId>` that is a direct child of `<project>`, found by a
/// plain scan of tags (comments, CDATA and the `<parent>` block are skipped
/// because they are not direct children).
fn pom_artifact_id(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &text[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").map_or(rest.len(), |e| e + 3);
        } else if rest.starts_with("<![CDATA[") {
            i += rest.find("]]>").map_or(rest.len(), |e| e + 3);
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            i += rest.find('>').map_or(rest.len(), |e| e + 1);
        } else {
            let end = rest.find('>')?;
            let tag = &rest[1..end];
            i += end + 1;
            if tag.starts_with('/') {
                depth = depth.saturating_sub(1);
            } else if !tag.ends_with('/') {
                depth += 1;
                let name = tag.split(|c: char| c.is_whitespace()).next().unwrap_or("");
                if depth == 2 && name == "artifactId" {
                    let close = text[i..].find('<')?;
                    return clean(&text[i..i + close]);
                }
            }
        }
    }
    None
}

fn godot_name(text: &str) -> Option<String> {
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix("config/name")
            && let Some(v) = rest.trim_start().strip_prefix('=')
        {
            return clean(v.trim().trim_matches('"'));
        }
    }
    None
}

/// `None`: no `add_executable(` or `add_library(`, so not a unit.
pub(crate) fn cmake_target(text: &str) -> Option<(Option<String>, bool)> {
    let code: String = text
        .lines()
        .map(|l| l.split('#').next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    let lower = code.to_ascii_lowercase();
    let call = |cmd: &str, mut from: usize| -> Option<usize> {
        while let Some(p) = lower[from..].find(cmd) {
            let at = from + p;
            let before_ok = at == 0
                || !(lower.as_bytes()[at - 1].is_ascii_alphanumeric()
                    || lower.as_bytes()[at - 1] == b'_');
            let after = lower[at + cmd.len()..].trim_start();
            if before_ok && after.starts_with('(') {
                return Some(lower.len() - after.len() + 1);
            }
            from = at + cmd.len();
        }
        None
    };
    let first = call("add_executable", 0);
    if first.is_none() && call("add_library", 0).is_none() {
        return None;
    }
    // Imported and alias targets name executables built elsewhere.
    let executable = std::iter::successors(first, |p| call("add_executable", *p)).any(|p| {
        let mut args = lower[p..]
            .split(')')
            .next()
            .unwrap_or("")
            .split_whitespace();
        args.next().is_some() && !matches!(args.next(), Some("imported" | "alias"))
    });
    // Arguments are taken from `code`, so the case of the name is kept.
    let name = call("project", 0).and_then(|p| {
        let arg = code[p..].trim_start();
        let arg = match arg.strip_prefix('"') {
            Some(q) => q.split('"').next()?,
            None => arg.split(|c: char| c.is_whitespace() || c == ')').next()?,
        };
        if arg.contains('$') {
            return None;
        }
        clean(arg)
    });
    Some((name, executable))
}

/// Whether `path` is a manifest by its name: a change to it can change the
/// units [`discover_units`] finds.
pub fn is_manifest(path: &RepoPath) -> bool {
    candidate_of(path).is_some()
}

/// Every unit in `files`, sorted by root. `read` returns the bytes of a
/// manifest (it is only called for manifests); `repo_name` names a unit at
/// the repository root that has no name of its own. The result does not
/// depend on the order of `files`.
pub fn discover_units(
    files: &[FileEntry],
    repo_name: &str,
    read: &dyn Fn(&RepoPath) -> Option<Vec<u8>>,
) -> Vec<Unit> {
    discover_units_with(files, &[], repo_name, read)
}

/// [`discover_units`] plus one `Submodule` unit for each of `submodule_roots`
/// (relative to the repository root, as in `WalkResult::submodule_roots`)
/// that no manifest already makes a unit.
pub fn discover_units_with(
    files: &[FileEntry],
    submodule_roots: &[std::path::PathBuf],
    repo_name: &str,
    read: &dyn Fn(&RepoPath) -> Option<Vec<u8>>,
) -> Vec<Unit> {
    let mut folders: BTreeMap<RepoPath, Vec<Candidate>> = BTreeMap::new();
    for f in files {
        if f.is_symlink {
            continue;
        }
        let Ok(path) = RepoPath::from_rel_os(&f.rel_path) else {
            continue;
        };
        if let Some((folder, kind)) = candidate_of(&path) {
            folders
                .entry(folder)
                .or_default()
                .push(Candidate { kind, path });
        }
    }
    let mut units = Vec::new();
    for (root, mut cands) in folders {
        cands.sort_by(|a, b| (a.kind, &a.path).cmp(&(b.kind, &b.path)));
        for c in &cands {
            if let Some(name) = resolve(c, read) {
                let name = name.unwrap_or_else(|| folder_name(&root, repo_name));
                units.push(Unit {
                    root,
                    manifest: c.kind,
                    name,
                });
                break;
            }
        }
    }
    for r in submodule_roots {
        let Ok(root) = RepoPath::from_rel_os(r) else {
            continue;
        };
        if root.is_root() || units.iter().any(|u| u.root == root) {
            continue;
        }
        let name = folder_name(&root, repo_name);
        units.push(Unit {
            root,
            manifest: ManifestKind::Submodule,
            name,
        });
    }
    if !submodule_roots.is_empty() {
        units.sort_by(|a, b| a.root.cmp(&b.root));
    }
    units
}

/// A reader for [`discover_units`] over a folder on disk: no symlinks, at
/// most one byte more than [`MAX_MANIFEST_BYTES`], nothing outside `root`.
pub fn disk_reader(root: &Path) -> impl Fn(&RepoPath) -> Option<Vec<u8>> + '_ {
    move |p| {
        let full = p.to_os(root);
        if std::fs::symlink_metadata(&full)
            .ok()?
            .file_type()
            .is_symlink()
        {
            return None;
        }
        let mut buf = Vec::new();
        std::fs::File::open(full)
            .ok()?
            .take(MAX_MANIFEST_BYTES as u64 + 1)
            .read_to_end(&mut buf)
            .ok()?;
        Some(buf)
    }
}
