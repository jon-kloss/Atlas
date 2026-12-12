//! Grammars, the per-language queries and the language table.
//!
//! Each language has two queries:
//! - `queries/<lang>/count.scm`, the M0 query, which only counts `@name`
//!   captures. [`crate::parse_file`] and [`crate::parse_all`] (the index
//!   benchmark) use it, so their results do not change.
//! - `queries/<lang>/symbols.scm`, the extraction query, written to the
//!   capture convention below and run by [`crate::extract_file`]. C has none
//!   yet: it stays on the counting path.
//!
//! Capture convention of `symbols.scm`:
//! - the whole definition as `@def.<kind>`, where kind is one of `function`,
//!   `method`, `class`, `struct`, `trait`, `interface`, `enum`, `constant`, `type`;
//! - its name as `@name`;
//! - optionally its body as `@body` (the signature ends where it starts);
//! - nodes that only add a name to qualified names as `@scope`, with `@name`.
//!
//! One definition matched by two patterns is kept once, as the more specific
//! kind (anything over `function`), preferring the match with a `@body`.

mod javascript;
mod python;
mod rust;
mod typescript;

use std::collections::HashMap;

use atlas_core::{Lang, SymbolKind};
use tree_sitter::{Language, Node, Query};
use twox_hash::XxHash3_64;

use crate::Symbol;

/// Version of what [`crate::extract_file`] produces from the same tree. Bump
/// it whenever extraction changes its output for the same query, so cached
/// parses ([`Queries::fingerprint`]) are thrown away.
pub const EXTRACT_FORMAT: u32 = 3;

/// The tree-sitter and grammar crate versions compiled in, as pinned in
/// `Cargo.toml` (a test keeps the two in step). Part of every fingerprint, so
/// a grammar upgrade that changes node shapes invalidates cached parses even
/// when the query and the ABI version stay the same.
pub(crate) const GRAMMAR_VERSIONS: &[(&str, &str)] = &[
    ("tree-sitter", "0.27.2"),
    ("tree-sitter-c", "0.24.2"),
    ("tree-sitter-javascript", "0.25.0"),
    ("tree-sitter-python", "0.25.0"),
    ("tree-sitter-rust", "0.24.2"),
    ("tree-sitter-typescript", "0.23.2"),
];

/// The compiled-in grammar for a language, or `None` where there is none yet.
pub fn language(lang: Lang) -> Option<Language> {
    Some(match lang {
        Lang::C => tree_sitter_c::LANGUAGE.into(),
        Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
        Lang::Python => tree_sitter_python::LANGUAGE.into(),
        Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Lang::Cpp | Lang::Go | Lang::CSharp | Lang::Java | Lang::Other => return None,
    })
}

fn count_query(lang: Lang) -> Option<&'static str> {
    Some(match lang {
        Lang::C => include_str!("../../queries/c/count.scm"),
        Lang::Rust => include_str!("../../queries/rust/count.scm"),
        Lang::Python => include_str!("../../queries/python/count.scm"),
        Lang::JavaScript => include_str!("../../queries/javascript/count.scm"),
        // TSX is a superset of TypeScript: same query, compiled against its own grammar.
        Lang::TypeScript | Lang::Tsx => include_str!("../../queries/typescript/count.scm"),
        Lang::Cpp | Lang::Go | Lang::CSharp | Lang::Java | Lang::Other => return None,
    })
}

/// How a `@scope` contributes to qualified names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeName {
    /// The piece added to the qualified names of what it contains.
    pub display: String,
    /// The qualified name (relative to the scope's own container) of a
    /// symbol in the same file that becomes the parent of the scope's
    /// direct members, if there is one (`Foo` for `impl Foo`).
    pub link: Option<String>,
}

/// What a language adds to the language-neutral extraction.
pub struct LangSpec {
    pub lang: Lang,
    pub language: fn() -> Language,
    /// The extraction query, in the capture convention of this module.
    pub symbols_query: &'static str,
    /// Joins the pieces of a qualified name.
    pub separator: &'static str,
    /// Names a `@scope` match from its node and its `@name` node.
    pub scope_name: fn(scope: Node<'_>, name: Node<'_>, src: &[u8]) -> ScopeName,
    /// Sets `exported`, `test` and `doc` from the definition node, and the
    /// file's test marker in `file`.
    pub decorate: fn(def: Node<'_>, src: &[u8], sym: &mut Symbol, file: &mut FileState),
    /// Whether a matched definition of `kind` is left out. Asked for every
    /// match before duplicates of one node are merged (overload signatures
    /// that an implementation follows, constants whose value is a function).
    pub skip: fn(def: Node<'_>, kind: SymbolKind, src: &[u8]) -> bool,
    /// Runs once per file before the symbols are built: sets the file's test
    /// marker and gathers what `decorate` needs from the whole file.
    pub scan_file: fn(root: Node<'_>, src: &[u8], file: &mut FileState),
}

/// What [`LangSpec::decorate`] keeps across the symbols of one file.
#[derive(Default)]
pub struct FileState {
    /// The file's test marker.
    pub has_test_marker: bool,
    /// Names the file exports by a clause or an assignment elsewhere than
    /// at the definition (`export { a as b }`, `module.exports = a`).
    pub(crate) exported_names: std::collections::HashSet<String>,
    /// Per-file answers about container nodes, keyed by node id, so a
    /// question about a container with many members is answered once per
    /// file rather than once per member (issue #162).
    pub(crate) container_memo: HashMap<usize, bool>,
}

/// The language table: every language [`crate::extract_file`] supports.
pub static SPECS: [&LangSpec; 5] = [
    &rust::SPEC,
    &typescript::TYPESCRIPT,
    &typescript::TSX,
    &javascript::SPEC,
    &python::SPEC,
];

/// The spec for `lang`, if extraction supports it.
pub fn spec(lang: Lang) -> Option<&'static LangSpec> {
    SPECS.iter().copied().find(|s| s.lang == lang)
}

/// The text of `node`, decoded as UTF-8 with replacement.
pub(crate) fn text(node: Node<'_>, src: &[u8]) -> String {
    String::from_utf8_lossy(&src[node.byte_range()]).into_owned()
}

/// The text of `node` with every run of whitespace replaced by one space.
pub(crate) fn text_one_line(node: Node<'_>, src: &[u8]) -> String {
    text(node, src)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Default scope naming: the name's text, no parent link.
pub(crate) fn plain_scope_name(_scope: Node<'_>, name: Node<'_>, src: &[u8]) -> ScopeName {
    ScopeName {
        display: text_one_line(name, src),
        link: None,
    }
}

/// What a capture index of an extraction query stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Def(SymbolKind),
    Scope,
    Name,
    Body,
    Other,
}

fn role(capture: &str) -> Result<Role, String> {
    Ok(match capture {
        "name" => Role::Name,
        "body" => Role::Body,
        "scope" => Role::Scope,
        "def.function" => Role::Def(SymbolKind::Function),
        "def.method" => Role::Def(SymbolKind::Method),
        "def.class" => Role::Def(SymbolKind::Class),
        "def.struct" => Role::Def(SymbolKind::Struct),
        "def.trait" => Role::Def(SymbolKind::Trait),
        "def.interface" => Role::Def(SymbolKind::Interface),
        "def.enum" => Role::Def(SymbolKind::Enum),
        "def.constant" => Role::Def(SymbolKind::Constant),
        "def.type" => Role::Def(SymbolKind::Type),
        c if c.starts_with('_') => Role::Other,
        c => return Err(format!("unknown capture @{c}")),
    })
}

pub(crate) struct Extract {
    pub spec: &'static LangSpec,
    pub query: Query,
    /// Indexed by capture index.
    pub roles: Vec<Role>,
}

pub(crate) struct Support {
    pub language: Language,
    pub query: Query,
    pub name_capture: u32,
    pub extract: Option<Extract>,
    /// Node kind ids of comments in this grammar (see [`crate::lines`]).
    pub comment_ids: Vec<u16>,
    fingerprint: u64,
}

/// Every language's compiled queries. Built once and shared by reference
/// across threads.
pub struct Queries {
    by_lang: Vec<(Lang, Support)>,
}

impl Queries {
    pub fn new() -> Result<Self, String> {
        let mut by_lang = Vec::new();
        for lang in Lang::ALL {
            let (Some(language), Some(src)) = (language(lang), count_query(lang)) else {
                continue;
            };
            let query =
                Query::new(&language, src).map_err(|e| format!("query for {lang:?}: {e}"))?;
            let name_capture = query
                .capture_index_for_name("name")
                .ok_or_else(|| format!("query for {lang:?} has no @name capture"))?;
            let extract = match spec(lang) {
                Some(spec) => Some(compile_extract(spec)?),
                None => None,
            };
            let text = extract.as_ref().map_or(src, |e| e.spec.symbols_query);
            let fingerprint = fingerprint_of(text, language.abi_version());
            let comment_ids = crate::lines::comment_kinds(lang)
                .iter()
                .map(|k| language.id_for_node_kind(k, true))
                .filter(|&id| id != 0)
                .collect();
            by_lang.push((
                lang,
                Support {
                    comment_ids,
                    language,
                    query,
                    name_capture,
                    extract,
                    fingerprint,
                },
            ));
        }
        Ok(Self { by_lang })
    }

    pub(crate) fn get(&self, lang: Lang) -> Option<&Support> {
        self.by_lang
            .iter()
            .find(|(l, _)| *l == lang)
            .map(|(_, s)| s)
    }

    /// Languages that can be parsed.
    pub fn languages(&self) -> impl Iterator<Item = Lang> + '_ {
        self.by_lang.iter().map(|(l, _)| *l)
    }

    /// Whether [`crate::extract_file`] returns symbol records for `lang`
    /// (otherwise it only counts, as in M0).
    pub fn extracts(&self, lang: Lang) -> bool {
        self.get(lang).is_some_and(|s| s.extract.is_some())
    }

    /// A hash that changes whenever extraction for `lang` may give another
    /// result for the same file: xxHash3-64 of the query text in use, the
    /// grammar's ABI version, the pinned tree-sitter and grammar crate
    /// versions and [`EXTRACT_FORMAT`]. 0 for a language
    /// without a grammar. For the parse cache.
    pub fn fingerprint(&self, lang: Lang) -> u64 {
        self.get(lang).map_or(0, |s| s.fingerprint)
    }
}

fn compile_extract(spec: &'static LangSpec) -> Result<Extract, String> {
    let lang = spec.lang;
    let query = Query::new(&(spec.language)(), spec.symbols_query)
        .map_err(|e| format!("symbols query for {lang:?}: {e}"))?;
    let roles = query
        .capture_names()
        .iter()
        .map(|c| role(c).map_err(|e| format!("symbols query for {lang:?}: {e}")))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Extract { spec, query, roles })
}

fn fingerprint_of(query: &str, abi: usize) -> u64 {
    let mut buf = Vec::with_capacity(query.len() + 12);
    buf.extend_from_slice(query.as_bytes());
    buf.extend_from_slice(&(abi as u64).to_le_bytes());
    for (name, version) in GRAMMAR_VERSIONS {
        buf.extend_from_slice(name.as_bytes());
        buf.push(0);
        buf.extend_from_slice(version.as_bytes());
        buf.push(0);
    }
    buf.extend_from_slice(&EXTRACT_FORMAT.to_le_bytes());
    XxHash3_64::oneshot(&buf)
}

#[cfg(test)]
mod tests {
    use super::GRAMMAR_VERSIONS;

    #[test]
    fn grammar_versions_match_cargo_toml() {
        let manifest = include_str!("../../Cargo.toml");
        for (name, version) in GRAMMAR_VERSIONS {
            let line = format!("{name} = \"{version}\"");
            assert!(
                manifest.lines().any(|l| l.trim() == line),
                "Cargo.toml no longer pins {line}: update GRAMMAR_VERSIONS"
            );
        }
    }
}
