//! Grammars, the per-language queries and the language table.
//!
//! Each language has two queries:
//! - `queries/<lang>/count.scm`, the M0 query, which only counts `@name`
//!   captures. [`crate::parse_file`] and [`crate::parse_all`] (the index
//!   benchmark) use it, so their results do not change.
//! - `queries/<lang>/symbols.scm`, the extraction query, written to the
//!   capture convention below and run by [`crate::extract_file`].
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
//!
//! A language may also have `queries/<lang>/refs.scm`, the references query,
//! run by [`crate::extract_file`] only when [`crate::ThreadCtx::refs`] is on.
//! Its capture convention:
//! - the whole reference as `@ref.call`, `@ref.type` or `@ref.inherit`
//!   ([`atlas_core::RefKind`]);
//! - the last segment of the name as `@name`;
//! - optionally what precedes the name as `@qualifier` (`a::b` in `a::b::c()`,
//!   `self.x` in `self.x.f()`);
//! - an import, `use`, `require` or module declaration node as `@import`,
//!   handed whole to [`LangSpec::imports`];
//! - a macro invocation as `@macro`: counted, and its arguments handed to
//!   [`LangSpec::macro_refs`] where the language has one (SDD 21: read as
//!   written, never expanded); a macro definition as `@macro.def`: its
//!   bodies handed to the same hook, not counted;
//! - captures starting with `_` are ignored.
//!
//! [`LangSpec::refine`] then drops a match or sets its qualifier. The same
//! node matched twice with the same kind is kept once.

mod c;
mod javascript;
mod python;
mod rust;
mod typescript;

use std::collections::HashMap;

use atlas_core::refs::{MAX_QUALIFIER_BYTES, cap_qualifier};
use atlas_core::{Import, Lang, RefKind, Reference, SymbolKind};
use tree_sitter::{Language, Node, Query};
use twox_hash::XxHash3_64;

use crate::Symbol;

/// Version of what [`crate::extract_file`] produces from the same tree. Bump
/// it whenever extraction changes its output for the same query, so cached
/// parses ([`Queries::fingerprint`]) are thrown away.
pub const EXTRACT_FORMAT: u32 = 17;

/// The tree-sitter and grammar crate versions compiled in, as pinned in
/// `Cargo.toml` (a test keeps the two in step). Part of every fingerprint, so
/// a grammar upgrade that changes node shapes invalidates cached parses even
/// when the query and the ABI version stay the same.
pub const GRAMMAR_VERSIONS: &[(&str, &str)] = &[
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
    /// The references query, in the capture convention of this module;
    /// `None` where references are not extracted yet.
    pub refs_query: Option<&'static str>,
    /// Turns one `@import` node into imports, in source order. `scope` is
    /// left `None`: the caller sets it from [`RawImport::at`].
    pub imports: fn(node: Node<'_>, src: &[u8], out: &mut Vec<RawImport>),
    /// Asked for every reference match: `None` drops it, otherwise the
    /// qualifier to keep (cut to [`MAX_QUALIFIER_BYTES`] by the caller).
    pub refine: fn(m: &RefMatch<'_>, src: &[u8], state: &mut RefState) -> Option<String>,
    /// Reads the references a `@macro` node's arguments hold as written
    /// (SDD 21: not expanded), each with the byte offset of its name and
    /// `scope` left `None`; `None` where macro arguments are not read.
    pub macro_refs: Option<MacroRefs>,
}

/// See [`LangSpec::macro_refs`].
pub type MacroRefs =
    fn(node: Node<'_>, src: &[u8], state: &mut RefState, out: &mut Vec<(usize, Reference)>);

/// One import found by [`LangSpec::imports`], with the byte offset its scope
/// is found from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawImport {
    pub at: usize,
    pub import: Import,
}

/// One match of a references query, as [`LangSpec::refine`] sees it.
#[derive(Clone, Copy, Debug)]
pub struct RefMatch<'t> {
    pub kind: RefKind,
    /// The node captured as `@ref.<kind>`.
    pub node: Node<'t>,
    /// The node captured as `@name`.
    pub name: Node<'t>,
    /// The node captured as `@qualifier`, if any.
    pub qualifier: Option<Node<'t>>,
}

/// What [`LangSpec::refine`] keeps across the references of one file.
#[derive(Default)]
pub struct RefState {
    /// The generic parameters a file declares, gathered once per file on
    /// first use (Rust).
    pub(crate) generics: Option<Generics>,
    /// Set by `refine` to replace the reference's name: the new name and the
    /// byte offset of it inside the `@name` node (a dotted name inside a
    /// string annotation). Taken by the caller after each `refine`.
    pub(crate) rename: Option<(String, u32)>,
    /// Mentions found by `macro_refs` in token trees (bug #395), taken by
    /// the caller at the end of the file: method names and path ends, then
    /// bare names (dropped when a local of that name is bound).
    pub(crate) mentions: Vec<String>,
    pub(crate) bare_mentions: Vec<(usize, String)>,
}

/// Every generic parameter list of a file: the names, and for each list the
/// byte range of the item it belongs to.
#[derive(Default)]
pub(crate) struct Generics {
    pub names: std::collections::HashSet<String>,
    pub owners: Vec<(usize, usize, Vec<String>)>,
    /// Every `type` alias of the file (Rust, bug #414): its name and the
    /// byte range of the block, module body or file that declares it.
    pub aliases: Vec<(String, usize, usize)>,
    /// The byte range of every inline module body (Rust): an alias outside
    /// one is not in scope inside it.
    pub modules: Vec<(usize, usize)>,
}

/// Default [`LangSpec::refine`]: keep every match, qualifier as written.
pub fn plain_refine(m: &RefMatch<'_>, src: &[u8], _state: &mut RefState) -> Option<String> {
    Some(
        m.qualifier
            .map_or_else(String::new, |q| qualifier_text(q, src)),
    )
}

/// A language without references yet: no imports.
pub fn no_imports(_node: Node<'_>, _src: &[u8], _out: &mut Vec<RawImport>) {}

/// The text of a qualifier node as written, on one line: whitespace that
/// holds a line break next to a joining token (`.`, `::`, brackets, `?`,
/// `,`) is dropped (`a\n    .b` is `a.b`); other whitespace runs become one
/// space. Reads no more of the node than the qualifier cap
/// can keep.
pub(crate) fn qualifier_text(node: Node<'_>, src: &[u8]) -> String {
    one_line_capped(&src[node.byte_range()])
}

/// [`qualifier_text`] of bytes already cut out of the source.
pub(crate) fn one_line_capped(raw: &[u8]) -> String {
    // Past the cap by more than one UTF-8 sequence, so a character cut at
    // the limit is always beyond what the cap keeps.
    let out = one_line(raw, MAX_QUALIFIER_BYTES + 4);
    cap_qualifier(&String::from_utf8_lossy(&out)).to_owned()
}

/// `raw` on one line, as [`qualifier_text`], up to about `limit` bytes of
/// output (it stops once `limit` is reached).
pub(crate) fn one_line(raw: &[u8], limit: usize) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(raw.len().min(limit));
    let mut i = 0;
    while i < raw.len() && out.len() < limit {
        let b = raw[i];
        if b.is_ascii_whitespace() {
            let start = i;
            while i < raw.len() && raw[i].is_ascii_whitespace() {
                i += 1;
            }
            // A line break before or after a joining token (`.`, `::`,
            // brackets) is dropped: `a\n    .b` is `a.b`. Anything else
            // becomes one space, so `x as\n Foo` stays `x as Foo`.
            let prev = out.last().copied();
            let next = raw.get(i).copied();
            let joins = matches!(prev, Some(b'.' | b':' | b'(' | b'<' | b'[' | b'{'))
                || matches!(
                    next,
                    Some(b'.' | b':' | b')' | b'>' | b']' | b'}' | b'?' | b',')
                );
            if !(raw[start..i].contains(&b'\n') && joins) && prev.is_some() && next.is_some() {
                out.push(b' ');
            }
            continue;
        }
        out.push(b);
        i += 1;
    }
    out
}

/// What [`LangSpec::decorate`] keeps across the symbols of one file.
#[derive(Default)]
pub struct FileState {
    /// The file's test marker.
    pub has_test_marker: bool,
    /// Names the file exports by a clause or an assignment elsewhere than
    /// at the definition (`export { a as b }`, `module.exports = a`).
    pub(crate) exported_names: std::collections::HashSet<String>,
    /// End offset of each preceding C function's internal linkage.
    c_statics: HashMap<String, usize>,
    /// Per-file answers about container nodes, keyed by node id, so a
    /// question about a container with many members is answered once per
    /// file rather than once per member (issue #162).
    container_memo: HashMap<usize, rust::TestCfg>,
}

/// The language table: every language [`crate::extract_file`] supports.
pub static SPECS: [&LangSpec; 6] = [
    &c::SPEC,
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

/// What a capture index of a references query stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefRole {
    Ref(RefKind),
    Name,
    Qualifier,
    Import,
    Macro,
    MacroDef,
    /// An inline module item (`@module`): its name and lines.
    Module,
    /// A name that may use a function or method (`@mention`), or a bare
    /// name that does unless a local of that name is bound
    /// (`@mention.bare`).
    Mention {
        bare: bool,
    },
    /// A name bound in code (`@local`).
    Local,
    Other,
}

fn ref_role(capture: &str) -> Result<RefRole, String> {
    Ok(match capture {
        "name" => RefRole::Name,
        "qualifier" => RefRole::Qualifier,
        "import" => RefRole::Import,
        "macro" => RefRole::Macro,
        "macro.def" => RefRole::MacroDef,
        "module" => RefRole::Module,
        "mention" => RefRole::Mention { bare: false },
        "mention.bare" => RefRole::Mention { bare: true },
        "local" => RefRole::Local,
        "ref.call" => RefRole::Ref(RefKind::Call),
        "ref.type" => RefRole::Ref(RefKind::TypeUse),
        "ref.inherit" => RefRole::Ref(RefKind::Inherit),
        c if c.starts_with('_') => RefRole::Other,
        c => return Err(format!("unknown capture @{c}")),
    })
}

pub(crate) struct Extract {
    pub spec: &'static LangSpec,
    pub query: Query,
    /// Indexed by capture index.
    pub roles: Vec<Role>,
    /// The references query and its roles, where the language has one.
    pub refs: Option<(Query, Vec<RefRole>)>,
}

pub(crate) struct Support {
    pub language: Language,
    pub query: Query,
    pub name_capture: u32,
    pub extract: Option<Extract>,
    /// Node kind ids of comments in this grammar (see [`crate::lines`]).
    pub comment_ids: Vec<u16>,
    /// Node kind ids the full-text words come from (see [`crate::text`]).
    pub text_kinds: crate::text::TextKinds,
    fingerprint: u64,
    fingerprint_refs: u64,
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
            let (fingerprint, fingerprint_refs) = fingerprints_of(&language, src, spec(lang));
            let comment_ids = crate::lines::comment_kinds(lang)
                .iter()
                .map(|k| language.id_for_node_kind(k, true))
                .filter(|&id| id != 0)
                .collect();
            let text_kinds = crate::text::TextKinds::new(lang, &language);
            by_lang.push((
                lang,
                Support {
                    comment_ids,
                    text_kinds,
                    language,
                    query,
                    name_capture,
                    extract,
                    fingerprint,
                    fingerprint_refs,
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

    /// The parse cache fingerprint for extraction with references on
    /// ([`crate::ThreadCtx::refs`]): like [`Queries::fingerprint`], with the
    /// references query hashed in, and never equal to it, so an entry
    /// cached without references is not served to a caller that wants them.
    /// 0 for a language without a grammar.
    pub fn fingerprint_with_refs(&self, lang: Lang) -> u64 {
        self.get(lang).map_or(0, |s| s.fingerprint_refs)
    }

    /// Whether [`crate::extract_file`] can return references for `lang`.
    pub fn extracts_refs(&self, lang: Lang) -> bool {
        self.get(lang)
            .and_then(|s| s.extract.as_ref())
            .is_some_and(|e| e.refs.is_some())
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
    let refs = match spec.refs_query {
        None => None,
        Some(text) => {
            let q = Query::new(&(spec.language)(), text)
                .map_err(|e| format!("refs query for {lang:?}: {e}"))?;
            let roles = q
                .capture_names()
                .iter()
                .map(|c| ref_role(c).map_err(|e| format!("refs query for {lang:?}: {e}")))
                .collect::<Result<Vec<_>, _>>()?;
            Some((q, roles))
        }
    };
    Ok(Extract {
        spec,
        query,
        roles,
        refs,
    })
}

/// The parse cache fingerprints of `lang`, [`Queries::fingerprint`] and
/// [`Queries::fingerprint_with_refs`], without compiling its queries (which
/// takes about 0.2 s for all languages): for a reader of the cache that
/// wants a stored parse and nothing else, such as the doc ranges of a full-
/// text hit's symbols (#608). `None` for a language without a grammar.
pub fn fingerprints(lang: Lang) -> Option<(u64, u64)> {
    Some(fingerprints_of(
        &language(lang)?,
        count_query(lang)?,
        spec(lang),
    ))
}

fn fingerprints_of(
    language: &Language,
    count: &str,
    spec: Option<&'static LangSpec>,
) -> (u64, u64) {
    let text = spec.map_or(count, |s| s.symbols_query);
    let fingerprint = fingerprint_of(text, language.abi_version());
    // With references: the refs query joins the symbols query, and a
    // marker keeps the key apart from the symbols-only one even for a
    // language with no refs query yet.
    let refs_text = format!(
        "{text}\0refs\0{}",
        spec.and_then(|s| s.refs_query).unwrap_or("")
    );
    (
        fingerprint,
        fingerprint_of(&refs_text, language.abi_version()),
    )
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
