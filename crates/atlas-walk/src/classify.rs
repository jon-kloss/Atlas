//! Kind of file (SDD 4.1), decided in the SDD's order:
//!
//! 1. an override in `atlas.toml`;
//! 2. generated, minified or vendored: `.gitattributes`, then lock files,
//!    header markers and line length (see `detect`);
//! 3. test, by path;
//! 4. documentation, configuration, data definition or asset, by extension
//!    and file name;
//! 5. otherwise source.
//!
//! A test found from attributes or imports is set later by the parse stories.

use std::path::Path;

use atlas_core::{FileKind, Lang, NodeFlags, RepoConfig};
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::config::{ConfigProblem, Severity};
use crate::detect;
use crate::gitattributes::Attrs;
use crate::kinds::{ASSET_EXT, CONFIG_EXT, CONFIG_NAMES, DATA_DIRS, DATA_EXT, DOC_EXT, DOC_NAMES};
use crate::scan::ContentScan;

/// Compiled `[[kind]]` overrides, in file order.
#[derive(Debug, Default)]
pub struct KindOverrides {
    list: Vec<(Gitignore, FileKind)>,
}

impl KindOverrides {
    /// A pattern that does not parse gives a problem and is left out.
    pub fn new(config: &RepoConfig) -> (Self, Vec<ConfigProblem>) {
        let mut list = Vec::new();
        let mut probs = Vec::new();
        for k in &config.kinds {
            let mut b = GitignoreBuilder::new("");
            let built = match b.add_line(None, &k.path) {
                Ok(_) => b.build(),
                Err(e) => Err(e),
            };
            match built {
                Ok(g) if g.num_ignores() > 0 => list.push((g, k.kind)),
                Ok(_) => probs.push(ConfigProblem {
                    line: None,
                    severity: Severity::Problem,
                    message: format!("kind pattern `{}` skipped: it matches nothing", k.path),
                }),
                Err(e) => probs.push(ConfigProblem {
                    line: None,
                    severity: Severity::Problem,
                    message: format!("kind pattern `{}` skipped: {e}", k.path),
                }),
            }
        }
        (KindOverrides { list }, probs)
    }

    /// The first override that matches `rel`, in file order.
    pub fn find(&self, rel: &Path) -> Option<FileKind> {
        self.list
            .iter()
            .find(|(g, _)| g.matched_path_or_any_parents(rel, false).is_ignore())
            .map(|(_, k)| *k)
    }
}

fn lower(s: &std::ffi::OsStr) -> String {
    s.to_string_lossy().to_ascii_lowercase()
}

/// SDD 4.1 rule 3 by path: `test`, `tests`, `__tests__` or `spec` folders
/// (whole names), `*_test.*`, `*.test.*`, `*.spec.*`, `test_*.py`.
pub fn is_test_path(rel: &Path) -> bool {
    let comps: Vec<_> = rel.components().collect();
    let Some((last, dirs)) = comps.split_last() else {
        return false;
    };
    let in_test_dir = dirs.iter().any(|c| {
        matches!(
            c.as_os_str().to_str(),
            Some("test" | "tests" | "__tests__" | "spec")
        )
    });
    if in_test_dir {
        return true;
    }
    let name = last.as_os_str().to_string_lossy();
    // `*_test.*` needs a dot after `_test`; likewise for `.test.` and `.spec.`.
    if name.contains("_test.") || name.contains(".test.") || name.contains(".spec.") {
        return true;
    }
    name.starts_with("test_") && name.ends_with(".py")
}

/// pip dependency lists (decision 0034): `requirements.txt`,
/// `requirements-*.txt`, `requirements_*.txt`, and `.txt` files directly
/// inside a folder named `requirements`. The name rule does not look at the
/// folder, so `docs/requirements-overview.txt` counts too.
fn is_requirements_list(rel: &Path, name: &str) -> bool {
    if !name.ends_with(".txt") {
        return false;
    }
    if name == "requirements.txt"
        || name.starts_with("requirements-")
        || name.starts_with("requirements_")
    {
        return true;
    }
    rel.parent()
        .and_then(|p| p.file_name())
        .is_some_and(|d| lower(d) == "requirements")
}

fn by_extension(rel: &Path) -> Option<FileKind> {
    let name = rel.file_name().map(lower).unwrap_or_default();
    let ext = rel.extension().map(lower);
    if is_requirements_list(rel, &name) {
        return Some(FileKind::Config);
    }
    if let Some(e) = ext.as_deref() {
        if DOC_EXT.contains(&e) && name != "cmakelists.txt" {
            return Some(FileKind::Doc);
        }
        if CONFIG_EXT.contains(&e) {
            return Some(FileKind::Config);
        }
        if DATA_EXT.contains(&e) {
            return Some(FileKind::Data);
        }
        if ASSET_EXT.contains(&e) {
            return Some(FileKind::Asset);
        }
    }
    if CONFIG_NAMES.contains(&name.as_str()) {
        return Some(FileKind::Config);
    }
    if ext.is_none() {
        if DOC_NAMES.iter().any(|d| name.starts_with(d)) {
            return Some(FileKind::Doc);
        }
        // Dotfiles such as `.gitignore` and `.editorconfig`: Path sees no
        // extension for them.
        if name.starts_with('.') {
            return Some(FileKind::Config);
        }
    }
    // Under a migrations folder: a data definition.
    let in_data_dir = rel
        .parent()
        .into_iter()
        .flat_map(|p| p.components())
        .any(|c| DATA_DIRS.contains(&lower(c.as_os_str()).as_str()));
    if in_data_dir {
        return Some(FileKind::Data);
    }
    None
}

/// Rule 2: `Some((kind, minified))` when the file is vendored or generated.
/// An explicit `linguist-generated` off switches content detection off.
fn rule2(
    rel: &Path,
    scan: Option<&ContentScan>,
    attrs: Attrs,
    header: bool,
) -> Option<(FileKind, bool)> {
    if attrs.vendored == Some(true) {
        return Some((FileKind::Vendored, false));
    }
    match attrs.generated {
        Some(true) => Some((FileKind::Generated, detect::minified(rel, scan))),
        Some(false) => None,
        None => {
            let d = detect::detect(rel, scan, header);
            d.generated.then_some((FileKind::Generated, d.minified))
        }
    }
}

/// Decide the kind of file and the flags it sets. With `scan == None` (hashing
/// off or unreadable) an unknown-language binary file cannot be told from text,
/// so it is source with `STRUCTURE_ONLY`. `rel` is relative to the
/// repository root. `scan` is `None` when the file could not be read.
pub fn classify(
    rel: &Path,
    lang: Lang,
    scan: Option<&ContentScan>,
    overrides: &KindOverrides,
) -> (FileKind, NodeFlags) {
    classify_with(rel, lang, scan, overrides, Attrs::default())
}

/// [`classify`] with the `.gitattributes` of the file.
pub fn classify_with(
    rel: &Path,
    lang: Lang,
    scan: Option<&ContentScan>,
    overrides: &KindOverrides,
    attrs: Attrs,
) -> (FileKind, NodeFlags) {
    let mut minified = false;
    let kind = if let Some(k) = overrides.find(rel) {
        k
    } else if let Some((k, m)) = rule2(rel, scan, attrs, by_extension(rel) != Some(FileKind::Doc)) {
        minified = m;
        k
    } else if is_test_path(rel) {
        FileKind::Test
    } else if let Some(k) = by_extension(rel) {
        k
    // Unknown language with binary content is an asset.
    } else if lang == Lang::Other && scan.is_some_and(|s| s.binary) {
        FileKind::Asset
    } else {
        FileKind::Source
    };
    let mut flags = NodeFlags::EMPTY;
    match kind {
        FileKind::Test => flags.insert(NodeFlags::TEST),
        FileKind::Generated => {
            flags.insert(NodeFlags::GENERATED);
            if minified {
                flags.insert(NodeFlags::MINIFIED);
            }
        }
        FileKind::Vendored => flags.insert(NodeFlags::VENDORED),
        FileKind::Source if lang == Lang::Other => flags.insert(NodeFlags::STRUCTURE_ONLY),
        _ => {}
    }
    (kind, flags)
}
