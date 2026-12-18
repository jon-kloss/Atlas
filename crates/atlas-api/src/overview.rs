//! The inspector's Overview answers (#138, SDD 17.1): what Atlas knows about
//! a file or a symbol in M1. Module, district and empty-selection overviews
//! (#139) add variants to [`Overview`].
//!
//! Everything here is repository text or numbers; the interface inserts text
//! as text. Rows for features of later milestones (summary, imports, used
//! by, callers, risk markers) have no field: they are absent, not empty.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{LensId, NodeId, NodeRef};

/// The most symbol rows `get_overview` carries. A file with more answers
/// `symbols_total` and the rest comes from `list_symbols`.
pub const INLINE_SYMBOLS: usize = 200;

/// The most characters of a signature.
pub const SIGNATURE_MAX_CHARS: usize = 300;

/// Kind of file (SDD 4.1), which also names the building's shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Source,
    Test,
    Data,
    Config,
    Asset,
    Doc,
    Generated,
    Vendored,
}

impl From<atlas_core::FileKind> for FileKind {
    fn from(k: atlas_core::FileKind) -> Self {
        use atlas_core::FileKind as C;
        match k {
            C::Source => FileKind::Source,
            C::Test => FileKind::Test,
            C::Data => FileKind::Data,
            C::Config => FileKind::Config,
            C::Asset => FileKind::Asset,
            C::Doc => FileKind::Doc,
            C::Generated => FileKind::Generated,
            C::Vendored => FileKind::Vendored,
        }
    }
}

/// A note about how much Atlas could read of a file (SDD 17.3, 21).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Badge {
    /// The parser recovered from syntax errors.
    ParseProblem,
    /// No grammar for the language: the file is a building, with no floors.
    StructureOnly,
    /// Over 50,000 lines.
    VeryLarge,
    /// Listed but not parsed, for example over the size limit.
    NotParsedTooLarge,
}

/// What a lens reads from this file: its height value (Size: lines of
/// code, or bytes for an asset). The lenses built on the connections are
/// listed once the connections are measured (#444); a class lens also names
/// the file's class, so colour is never the only signal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LensValue {
    pub lens: LensId,
    pub value: f64,
    /// The class the file is in, for a lens that colours by class (Cycles,
    /// Unused).
    pub class: Option<String>,
}

/// One symbol of a file, in source order. Methods follow their class with
/// `depth` one deeper.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SymbolRow {
    pub id: NodeId,
    /// Repository text.
    pub name: String,
    /// The kind of symbol: `function`, `method`, `class`, `struct`,
    /// `trait`, `interface`, `enum`, `constant` or `type`.
    pub subkind: String,
    pub start_line: u32,
    pub end_line: u32,
    /// 0 for a top-level symbol; at most 15.
    pub depth: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileOverview {
    pub node: NodeRef,
    pub kind_of_file: FileKind,
    /// Display name of the language; `None` when Atlas has none for it.
    pub language: Option<String>,
    /// Non-blank, non-comment lines (SDD 4.1). `None` for an asset or a
    /// file Atlas did not count.
    pub lines: Option<u32>,
    /// Size on disk in bytes, when the index recorded it.
    pub bytes: Option<u32>,
    /// Side of the file's plot in cells, from its size bucket (SDD 4.3).
    /// The plot on the map can differ while the file is between buckets.
    pub plot_cells: u8,
    pub badges: Vec<Badge>,
    pub lens_values: Vec<LensValue>,
    /// At most [`INLINE_SYMBOLS`] rows.
    pub symbols: Vec<SymbolRow>,
    pub symbols_total: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SymbolOverview {
    pub node: NodeRef,
    /// As [`SymbolRow::subkind`].
    pub subkind: String,
    /// The source text of the definition up to its body, whitespace
    /// collapsed, at most [`SIGNATURE_MAX_CHARS`] characters; `None` when
    /// the file cannot be read or no longer matches the index.
    pub signature: Option<String>,
    pub file: NodeRef,
    /// The containing class or similar, if any.
    pub parent: Option<NodeRef>,
    pub start_line: u32,
    pub end_line: u32,
}

/// The most child modules a module overview lists.
pub const CHILD_MODULES_MAX: usize = 50;
/// The most rows `list_ranked_files` sends; the frame's `total` says how
/// many the container has.
pub const RANKED_MAX: usize = 10_000;

/// Maximum number of file instances in a requested block map. The frame
/// still reports the full count if the repository is larger.
pub const BLOCK_MAP_MAX: usize = 65_536;

/// One language of a container: files and lines of code. Lines are text
/// (`u64` never crosses the JSON boundary as a number, #121).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LanguageShare {
    /// Display name, or `Other` for files with no grammar.
    pub name: String,
    pub files: u32,
    pub lines: String,
}

/// How many files of one kind a container holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KindCount {
    pub kind: FileKind,
    pub files: u32,
}

/// A module (a directory inside a unit): totals over all files below it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModuleOverview {
    pub node: NodeRef,
    pub files: u32,
    pub lines: String,
    /// At most [`CHILD_MODULES_MAX`], by path.
    pub child_modules: Vec<NodeRef>,
    /// How many child modules there are.
    pub child_modules_total: u32,
}

/// A district (a unit: app, package or crate).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UnitOverview {
    pub node: NodeRef,
    pub files: u32,
    pub lines: String,
    pub modules: u32,
    /// Most lines first.
    pub languages: Vec<LanguageShare>,
}

/// A region (a group of units, shown when a repository has more than 24).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RegionOverview {
    pub node: NodeRef,
    pub units: Vec<NodeRef>,
    pub units_total: u32,
    pub files: u32,
    pub lines: String,
    pub languages: Vec<LanguageShare>,
}

/// With nothing selected: the facts about the whole repository that the
/// index gives (SDD 11.1 row "Shape").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RepoOverview {
    /// The folder's name.
    pub name: String,
    pub files: u32,
    pub lines: String,
    pub units: u32,
    pub languages: Vec<LanguageShare>,
    pub kinds: Vec<KindCount>,
}

/// The overview of a selection, tagged by `kind`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Overview {
    File(FileOverview),
    Symbol(SymbolOverview),
    Module(ModuleOverview),
    Unit(UnitOverview),
    Region(RegionOverview),
    Repo(RepoOverview),
}

/// Packs a symbol row's depth and kind into a `NodeList` row's `flags`:
/// depth in the low four bits, [`symbol_kind_code`] in the high four.
#[must_use]
pub fn pack_symbol_flags(depth: u8, subkind: &str) -> u8 {
    depth.min(15) | (symbol_kind_code(subkind) << 4)
}

/// The names of `SymbolRow::subkind`, in the order of the code.
pub const SYMBOL_KIND_NAMES: [&str; 9] = [
    "function",
    "method",
    "class",
    "struct",
    "trait",
    "interface",
    "enum",
    "constant",
    "type",
];

/// Index of `name` in [`SYMBOL_KIND_NAMES`]; 15 for any other.
#[must_use]
pub fn symbol_kind_code(name: &str) -> u8 {
    SYMBOL_KIND_NAMES
        .iter()
        .position(|n| *n == name)
        .map_or(15, |i| i as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(name: &str) -> NodeRef {
        NodeRef {
            id: NodeId::from(atlas_core::NodeId(7)),
            kind: crate::NodeKind::File,
            name: name.into(),
            path: Some(format!("src/{name}")),
        }
    }

    #[test]
    fn overview_is_tagged_by_kind() {
        let o = Overview::Symbol(SymbolOverview {
            node: node("f"),
            subkind: "function".into(),
            signature: None,
            file: node("a.rs"),
            parent: None,
            start_line: 3,
            end_line: 9,
        });
        let v = serde_json::to_value(&o).unwrap();
        assert_eq!(v["kind"], json!("symbol"));
        assert_eq!(v["startLine"], json!(3));
        assert_eq!(serde_json::from_value::<Overview>(v).unwrap(), o);
    }

    #[test]
    fn file_overview_round_trips() {
        let o = Overview::File(FileOverview {
            node: node("a.rs"),
            kind_of_file: FileKind::Test,
            language: Some("Rust".into()),
            lines: Some(10),
            bytes: Some(200),
            plot_cells: 1,
            badges: vec![Badge::ParseProblem, Badge::VeryLarge],
            lens_values: vec![LensValue {
                lens: LensId::Size,
                value: 10.0,
                class: None,
            }],
            symbols: vec![],
            symbols_total: 0,
        });
        let v = serde_json::to_value(&o).unwrap();
        assert_eq!(v["kind"], json!("file"));
        assert_eq!(v["badges"], json!(["parseProblem", "veryLarge"]));
        assert_eq!(serde_json::from_value::<Overview>(v).unwrap(), o);
    }

    #[test]
    fn symbol_flags_pack_depth_and_kind() {
        for (i, name) in SYMBOL_KIND_NAMES.iter().enumerate() {
            let f = pack_symbol_flags(3, name);
            assert_eq!((f & 15, usize::from(f >> 4)), (3, i));
        }
        assert_eq!(pack_symbol_flags(200, "nope") & 15, 15);
        assert_eq!(pack_symbol_flags(0, "nope") >> 4, 15);
    }

    #[test]
    fn file_kind_mirrors_core() {
        for k in atlas_core::FileKind::ALL {
            assert_eq!(
                serde_json::to_value(FileKind::from(k)).unwrap(),
                json!(match k {
                    atlas_core::FileKind::Source => "source",
                    atlas_core::FileKind::Test => "test",
                    atlas_core::FileKind::Data => "data",
                    atlas_core::FileKind::Config => "config",
                    atlas_core::FileKind::Asset => "asset",
                    atlas_core::FileKind::Doc => "doc",
                    atlas_core::FileKind::Generated => "generated",
                    atlas_core::FileKind::Vendored => "vendored",
                })
            );
        }
    }
}
