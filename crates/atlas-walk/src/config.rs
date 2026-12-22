//! Reads `.atlas/atlas.toml` (SDD 15.1, 17.5). The file is untrusted input
//! (SDD 20): it is size-capped, never followed through a symlink, and a bad
//! part costs only that part, never the walk.

use std::io::Read;
use std::path::Path;

use atlas_core::{FileKind, IndexConfig, KindOverride, RepoConfig, RepoPath};
use toml::{Spanned, Value};

use crate::archetypes::{Archetype, UnitOverride, UnitOverrides};

/// Largest `atlas.toml` that is read.
pub const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// A part of the file was unusable and its default applies.
    Problem,
    /// Information only, such as an unknown key kept for later versions.
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigProblem {
    /// 1-based line in `atlas.toml`, when known.
    pub line: Option<u32>,
    pub severity: Severity,
    pub message: String,
}

fn problem(line: Option<u32>, message: impl Into<String>) -> ConfigProblem {
    ConfigProblem {
        line,
        severity: Severity::Problem,
        message: message.into(),
    }
}

fn note(line: Option<u32>, message: impl Into<String>) -> ConfigProblem {
    ConfigProblem {
        line,
        severity: Severity::Note,
        message: message.into(),
    }
}

/// Load `<root>/.atlas/atlas.toml`. A missing file is the default config.
/// Never panics.
pub fn load_config(root: &Path) -> (RepoConfig, Vec<ConfigProblem>) {
    load_with_units(root, &mut UnitOverrides::new())
}

pub(crate) fn load_with_units(
    root: &Path,
    units: &mut UnitOverrides,
) -> (RepoConfig, Vec<ConfigProblem>) {
    // A regular atlas.toml can still be outside the repository if its
    // parent is a directory link. Open only under the resolved, checked parent.
    let locate = || {
        let dir = root.join(".atlas").canonicalize()?;
        if !dir.starts_with(root.canonicalize()?) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                ".atlas points outside the repository",
            ));
        }
        let path = dir.join("atlas.toml");
        let meta = std::fs::symlink_metadata(&path)?;
        Ok((path, meta))
    };
    let (path, meta) = match locate() {
        Ok(found) => found,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return (RepoConfig::default(), Vec::new());
        }
        Err(e) => {
            return (
                RepoConfig::default(),
                vec![problem(None, format!("cannot read atlas.toml: {e}"))],
            );
        }
    };
    if !meta.is_file() {
        return (
            RepoConfig::default(),
            vec![problem(
                None,
                "atlas.toml is not a regular file (symlinks are not followed); ignored",
            )],
        );
    }
    let mut buf = Vec::new();
    let read =
        std::fs::File::open(&path).and_then(|f| f.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut buf));
    if let Err(e) = read {
        return (
            RepoConfig::default(),
            vec![problem(None, format!("cannot read atlas.toml: {e}"))],
        );
    }
    if buf.len() as u64 > MAX_CONFIG_BYTES {
        return (
            RepoConfig::default(),
            vec![problem(
                None,
                format!("atlas.toml is larger than {MAX_CONFIG_BYTES} bytes; ignored"),
            )],
        );
    }
    match String::from_utf8(buf) {
        Ok(text) => parse_with_units(&text, units),
        Err(e) => {
            let at = e.utf8_error().valid_up_to();
            let line = e.as_bytes()[..at].iter().filter(|&&b| b == b'\n').count() as u32 + 1;
            (
                RepoConfig::default(),
                vec![problem(
                    Some(line),
                    "atlas.toml is not valid UTF-8; ignored",
                )],
            )
        }
    }
}

fn line_at(text: &str, offset: usize) -> u32 {
    let end = offset.min(text.len());
    text.as_bytes()[..end]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as u32
        + 1
}

/// Line of `key` in the table that starts at `start`: the first matching
/// line before the next table header, else the line where the table starts.
fn key_line(text: &str, start: usize, key: &str) -> u32 {
    let start = start.min(text.len());
    let mut off = start;
    for (i, l) in text
        .get(start..)
        .unwrap_or("")
        .split_inclusive('\n')
        .enumerate()
    {
        let t = l.trim_start();
        if i > 0 && t.starts_with('[') {
            break;
        }
        let t = t.strip_prefix(['"', '\'']).unwrap_or(t);
        if let Some(rest) = t.strip_prefix(key)
            && rest
                .trim_start_matches(['"', '\'', ' ', '\t'])
                .starts_with('=')
        {
            return line_at(text, off);
        }
        off += l.len();
    }
    line_at(text, start)
}

/// Parse the text of an `atlas.toml`. Each unusable part gives a problem and
/// leaves that part at its default; unknown keys give notes.
pub fn parse_config(text: &str) -> (RepoConfig, Vec<ConfigProblem>) {
    parse_with_units(text, &mut UnitOverrides::new())
}

fn parse_with_units(text: &str, units: &mut UnitOverrides) -> (RepoConfig, Vec<ConfigProblem>) {
    let mut out = RepoConfig::default();
    let mut probs = Vec::new();
    let top: std::collections::BTreeMap<String, Spanned<Value>> = match toml::from_str(text) {
        Ok(t) => t,
        Err(e) => {
            let line = e.span().map(|s| line_at(text, s.start));
            return (
                RepoConfig::default(),
                vec![problem(
                    line,
                    format!("atlas.toml is not valid TOML: {}", e.message()),
                )],
            );
        }
    };
    for (key, sv) in &top {
        let span = sv.span();
        let line = Some(line_at(text, span.start));
        match (key.as_str(), sv.as_ref()) {
            ("id", Value::String(s)) => out.id = Some(s.clone()),
            ("id", _) => probs.push(problem(line, "`id` must be a string")),
            ("index", Value::Table(t)) => {
                read_index(text, span.start, t, &mut out.index, &mut probs)
            }
            ("index", _) => probs.push(problem(line, "`index` must be a table")),
            ("kind", Value::Array(items)) => {
                for (n, item) in items.iter().enumerate() {
                    read_kind(text, span.start, n, item, &mut out.kinds, &mut probs);
                }
            }
            ("kind", _) => probs.push(problem(
                line,
                "`kind` must be an array of tables, `[[kind]]`",
            )),
            ("teams", Value::Table(t)) => read_teams(text, span.start, t, &mut out, &mut probs),
            ("teams", _) => probs.push(problem(line, "`teams` must be a table")),
            ("units", Value::Table(t)) => read_units(t, line, units, &mut probs),
            ("units", _) => probs.push(problem(line, "`units` must be a table")),
            (other, _) => probs.push(note(
                line,
                format!("unknown section or key `{other}` kept for later versions"),
            )),
        }
    }
    (out, probs)
}

/// [units."apps/api"] targets exactly one district. "." names the root.
fn read_units(
    table: &toml::Table,
    line: Option<u32>,
    units: &mut UnitOverrides,
    probs: &mut Vec<ConfigProblem>,
) {
    for (path, value) in table {
        let root = match path.as_str() {
            "." => Some(RepoPath::root()),
            "" => None,
            p if p.contains('\\') || p.as_bytes().get(1) == Some(&b':') => None,
            p => RepoPath::try_from(p).ok(),
        };
        let Some(root) = root else {
            probs.push(problem(line, format!("invalid unit path `{path}`")));
            continue;
        };
        let Value::Table(fields) = value else {
            probs.push(problem(line, format!("`units.{path}` must be a table")));
            continue;
        };
        let mut settings = UnitOverride::default();
        for (key, v) in fields {
            match key.as_str() {
                "archetype" => {
                    settings.archetype = v.as_str().and_then(Archetype::parse);
                    if settings.archetype.is_none() {
                        probs.push(problem(line, format!("invalid archetype for `{path}`")));
                    }
                }
                "deployable" => {
                    settings.deployable = v.as_bool();
                    if settings.deployable.is_none() {
                        probs.push(problem(
                            line,
                            format!("`units.{path}.deployable` must be a boolean"),
                        ));
                    }
                }
                _ => probs.push(note(line, format!("unknown key `units.{path}.{key}`"))),
            }
        }
        if settings.archetype == Some(Archetype::Library) && settings.deployable == Some(true) {
            probs.push(problem(
                line,
                format!("library `{path}` cannot be deployable"),
            ));
            settings.deployable = None;
        }
        if settings != UnitOverride::default() {
            units.insert(root, settings);
        }
    }
}

fn read_index(
    text: &str,
    start: usize,
    t: &toml::Table,
    out: &mut IndexConfig,
    probs: &mut Vec<ConfigProblem>,
) {
    for (k, v) in t {
        let line = Some(key_line(text, start, k));
        match (k.as_str(), v) {
            ("ignore", Value::Array(a)) => {
                for p in a {
                    match p.as_str() {
                        Some(s) => out.ignore.push(s.to_string()),
                        None => probs.push(problem(line, "`index.ignore` entries must be strings")),
                    }
                }
            }
            ("ignore", _) => {
                probs.push(problem(line, "`index.ignore` must be an array of strings"))
            }
            ("max_parse_bytes", v) => match non_negative(v) {
                Some(n) => out.max_parse_bytes = Some(n),
                None => probs.push(problem(
                    line,
                    "`index.max_parse_bytes` must be a non-negative integer",
                )),
            },
            ("on_demand_files", v) => match non_negative(v) {
                Some(n) => out.on_demand_files = Some(n),
                None => probs.push(problem(
                    line,
                    "`index.on_demand_files` must be a non-negative integer",
                )),
            },
            (other, _) => probs.push(note(
                line,
                format!("unknown key `index.{other}` kept for later versions"),
            )),
        }
    }
}

fn read_teams(
    text: &str,
    start: usize,
    t: &toml::Table,
    out: &mut RepoConfig,
    probs: &mut Vec<ConfigProblem>,
) {
    for (team, v) in t {
        let line = Some(key_line(text, start, team));
        let Value::Array(items) = v else {
            probs.push(problem(
                line,
                format!("`teams.{team}` must be an array of strings"),
            ));
            continue;
        };
        let mut members = Vec::new();
        for m in items {
            match m.as_str() {
                Some(s) if !s.trim().is_empty() => members.push(s.trim().to_string()),
                _ => probs.push(problem(
                    line,
                    format!("`teams.{team}` entries must be non-empty strings"),
                )),
            }
        }
        if !members.is_empty() {
            out.teams.insert(team.clone(), members);
        }
    }
}

/// Line of the `n`th `[[kind]]` header at or after `start`.
fn nth_header_line(text: &str, start: usize, n: usize) -> u32 {
    let start = start.min(text.len());
    let mut off = start;
    let mut seen = 0;
    for l in text.get(start..).unwrap_or("").split_inclusive('\n') {
        if l.trim_start().starts_with("[[kind]]") {
            if seen == n {
                return line_at(text, off);
            }
            seen += 1;
        }
        off += l.len();
    }
    line_at(text, start)
}

fn non_negative(v: &Value) -> Option<u64> {
    v.as_integer().and_then(|i| u64::try_from(i).ok())
}

fn read_kind(
    text: &str,
    start: usize,
    n: usize,
    item: &Value,
    out: &mut Vec<KindOverride>,
    probs: &mut Vec<ConfigProblem>,
) {
    let line = Some(nth_header_line(text, start, n));
    let Value::Table(t) = item else {
        probs.push(problem(line, "`[[kind]]` entries must be tables"));
        return;
    };
    for k in t.keys().filter(|k| !matches!(k.as_str(), "path" | "kind")) {
        probs.push(note(
            line,
            format!("unknown key `kind.{k}` kept for later versions"),
        ));
    }
    let path = t.get("path").and_then(Value::as_str);
    let kind = t
        .get("kind")
        .and_then(|v| v.clone().try_into::<FileKind>().ok());
    match (path, kind) {
        (Some(p), Some(k)) => out.push(KindOverride { path: p.to_string(), kind: k }),
        (None, _) => probs.push(problem(line, "`[[kind]]` needs a string `path`")),
        (_, None) => probs.push(problem(
            line,
            "`[[kind]]` needs a `kind` such as source, test, data, config, asset, doc, generated or vendored",
        )),
    }
}
