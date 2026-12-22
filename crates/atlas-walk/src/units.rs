//! Units from manifests (SDD 5.2): a unit is any folder that holds a package,
//! crate or project manifest. Manifests are read as data, never run.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use atlas_core::{NodeFlags, RepoPath};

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
    /// A link resolved to a directly walked file, never the alias for reads.
    target: Option<RepoPath>,
}

/// Only links settled by the walk against directly visited files can count.
pub(crate) fn unresolved_link(file: &FileEntry) -> bool {
    (file.is_symlink || file.flags.contains(NodeFlags::VIA_LINK)) && file.link_target.is_none()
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
    let text = || bounded_text(c.target.as_ref().unwrap_or(&c.path), read);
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

/// Consumed bytes and literal value of a CMake bracket argument or comment.
/// The closing delimiter must have the same number of '=' characters.
fn bracket_argument(s: &str) -> Option<(usize, &str)> {
    let open = s.strip_prefix('[')?;
    let equals = open.len() - open.trim_start_matches('=').len();
    let content = open[equals..].strip_prefix('[')?;
    let close = format!("]{}]", &open[..equals]);
    let Some(end) = content.find(&close) else {
        return Some((s.len(), content));
    };
    // CMake ignores a single newline immediately after the opening bracket.
    let literal = &content[..end];
    let value = literal
        .strip_prefix("\r\n")
        .or_else(|| literal.strip_prefix('\n'))
        .unwrap_or(literal);
    Some((end + close.len() * 2, value))
}

/// Keep quoted and bracket arguments whole, including any command-looking
/// text. Only a parenthesis outside an argument changes the nesting depth.
fn cmake_token<'a>(input: &mut &'a str) -> Option<&'a str> {
    loop {
        let s = input.trim_start();
        let first = s.as_bytes().first()?;
        if let Some(comment) = s.strip_prefix('#') {
            *input = match bracket_argument(comment) {
                Some((n, _)) => &comment[n..],
                None => comment.split_once('\n').map_or("", |(_, rest)| rest),
            };
            continue;
        }
        let n = if matches!(first, b'(' | b')') {
            1
        } else if let Some((n, _)) = bracket_argument(s) {
            n
        } else {
            let mut quoted = false;
            let mut chars = s.char_indices();
            let mut end = s.len();
            while let Some((i, c)) = chars.next() {
                if c == '\\' {
                    chars.next();
                } else if c == '"' {
                    quoted = !quoted;
                } else if !quoted && (c.is_whitespace() || matches!(c, '(' | ')' | '#')) {
                    end = i;
                    break;
                }
            }
            end
        };
        *input = &s[n..];
        return Some(&s[..n]);
    }
}

/// Only command invocations count. Imported and alias targets name
/// executables built elsewhere, so they do not make the unit runnable.
pub(crate) fn cmake_target(text: &str) -> Option<(Option<String>, bool)> {
    let mut input = text.trim_start_matches('\u{feff}');
    let mut name = None;
    let mut target = false;
    let mut executable = false;
    while let Some(cmd) = cmake_token(&mut input) {
        if cmake_token(&mut input) != Some("(") {
            continue;
        }
        let mut depth = 1;
        let mut args = [None, None];
        let mut slots = args.iter_mut();
        while let Some(token) = cmake_token(&mut input) {
            match token {
                "(" => depth += 1,
                ")" => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ if depth == 1 => {
                    if let Some(slot) = slots.next() {
                        let value = bracket_argument(token)
                            .map_or_else(|| token.trim_matches('"'), |(_, value)| value);
                        *slot = Some(value);
                    }
                }
                _ => {}
            }
        }
        let Some(first) = args[0] else {
            continue;
        };
        if depth != 0 {
            break;
        }
        if cmd.eq_ignore_ascii_case("project") && name.is_none() && !first.contains('$') {
            name = clean(first);
        } else if cmd.eq_ignore_ascii_case("add_library") {
            target = true;
        } else if cmd.eq_ignore_ascii_case("add_executable") {
            target = true;
            executable |= !args[1].is_some_and(|kind| {
                kind.eq_ignore_ascii_case("imported") || kind.eq_ignore_ascii_case("alias")
            });
        }
    }
    target.then_some((name, executable))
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
        if unresolved_link(f) {
            continue;
        }
        let Ok(path) = RepoPath::from_rel_os(&f.rel_path) else {
            continue;
        };
        if let Some((folder, kind)) = candidate_of(&path) {
            folders.entry(folder).or_default().push(Candidate {
                kind,
                path,
                target: f.link_target.clone(),
            });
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
    let canonical_root = root.canonicalize().ok();
    move |p| {
        let root = canonical_root.as_ref()?;
        let full = p.to_os(root);
        if !std::fs::symlink_metadata(&full).ok()?.is_file() {
            return None;
        }
        // An ancestor may have been replaced by a link since the walk.
        let full = full.canonicalize().ok()?;
        if !full.starts_with(root) {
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
