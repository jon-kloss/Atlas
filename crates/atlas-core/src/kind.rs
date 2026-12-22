//! Node kinds (SDD 18.4 `node.kind`) and subkinds (`node.subkind`).

use serde::{Deserialize, Serialize};

use crate::macros::numbered_enum;

numbered_enum! {
    /// What a node is (SDD 5.1, 18.4), in the order of the 18.4 comment.
    #[serde(rename_all = "snake_case")]
    pub enum NodeKind: u8 {
        /// A group of units shown first when a repository has more than 24.
        Region = 0,
        /// An app, service, package or crate.
        Unit = 1,
        /// A directory, namespace or package inside a unit.
        Module = 2,
        File = 3,
        Symbol = 4,
        /// An entry point.
        Entry = 5,
        /// A third-party package or outside service.
        External = 6,
        /// A table, topic, environment variable or feature flag.
        Resource = 7,
    }
}

numbered_enum! {
    /// Kind of file (SDD 4.1), stored in `node.subkind` for file nodes.
    /// Test, generated and vendored files also set their flag bit.
    #[serde(rename_all = "snake_case")]
    pub enum FileKind: u8 {
        Source = 0,
        Test = 1,
        /// Data definitions: schemas, models, migrations.
        Data = 2,
        /// Configuration and manifests.
        Config = 3,
        Asset = 4,
        Doc = 5,
        Generated = 6,
        Vendored = 7,
    }
}

numbered_enum! {
    /// Kind of symbol (SDD 5.1, 4.1), stored in `node.subkind` for symbol
    /// nodes. Unions count as `Struct`; `Type` is a type alias.
    #[serde(rename_all = "snake_case")]
    pub enum SymbolKind: u8 {
        Function = 0,
        Method = 1,
        Class = 2,
        Struct = 3,
        Trait = 4,
        Interface = 5,
        Enum = 6,
        Constant = 7,
        Type = 8,
    }
}

numbered_enum! {
    /// Entry evidence (SDD 7.2, 18.4). All three are HTTP routes.
    #[serde(rename_all = "snake_case")]
    pub enum EntryKind: u8 {
        /// Existing HTTP registrations with a method in the declaration.
        HttpRoute = 0,
        /// The page convention implies GET.
        HttpRouteInferredMethod = 1,
        /// The exported handler name supplies the method.
        HttpRouteExportedMethod = 2,
    }
}

/// The raw `node.subkind` column. Its meaning depends on the node's
/// [`NodeKind`]: [`FileKind`], [`SymbolKind`] or [`EntryKind`].
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Subkind(pub u16);

impl Subkind {
    /// The kind of file, if `kind` is [`NodeKind::File`] and the value is known.
    pub fn file_kind(self, kind: NodeKind) -> Option<FileKind> {
        if kind != NodeKind::File {
            return None;
        }
        u8::try_from(self.0).ok().and_then(FileKind::from_value)
    }

    /// The kind of symbol, if `kind` is [`NodeKind::Symbol`] and the value is known.
    pub fn symbol_kind(self, kind: NodeKind) -> Option<SymbolKind> {
        if kind != NodeKind::Symbol {
            return None;
        }
        u8::try_from(self.0).ok().and_then(SymbolKind::from_value)
    }

    pub fn entry_kind(self, kind: NodeKind) -> Option<EntryKind> {
        if kind != NodeKind::Entry {
            return None;
        }
        u8::try_from(self.0).ok().and_then(EntryKind::from_value)
    }
}

impl From<EntryKind> for Subkind {
    fn from(k: EntryKind) -> Self {
        Subkind(u16::from(k.value()))
    }
}

impl From<FileKind> for Subkind {
    fn from(k: FileKind) -> Self {
        Subkind(u16::from(k.value()))
    }
}

impl From<SymbolKind> for Subkind {
    fn from(k: SymbolKind) -> Self {
        Subkind(u16::from(k.value()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_kind_values_are_pinned() {
        let pinned = [
            (EntryKind::HttpRoute, 0),
            (EntryKind::HttpRouteInferredMethod, 1),
            (EntryKind::HttpRouteExportedMethod, 2),
        ];
        assert_eq!(EntryKind::ALL, pinned.map(|(k, _)| k));
        for (kind, value) in pinned {
            let sub = Subkind::from(kind);
            assert_eq!(sub.0, value);
            assert_eq!(sub.entry_kind(NodeKind::Entry), Some(kind));
            assert_eq!(sub.entry_kind(NodeKind::Symbol), None);
        }
        assert_eq!(Subkind(3).entry_kind(NodeKind::Entry), None);
        assert_eq!(Subkind(256).entry_kind(NodeKind::Entry), None);
    }

    #[test]
    fn node_kind_values_are_pinned() {
        let pinned = [
            (NodeKind::Region, 0),
            (NodeKind::Unit, 1),
            (NodeKind::Module, 2),
            (NodeKind::File, 3),
            (NodeKind::Symbol, 4),
            (NodeKind::Entry, 5),
            (NodeKind::External, 6),
            (NodeKind::Resource, 7),
        ];
        // Exactly the eight kinds of SDD 18.4.
        assert_eq!(NodeKind::ALL.len(), 8);
        assert_eq!(NodeKind::ALL, pinned.map(|(k, _)| k));
        for (k, v) in pinned {
            assert_eq!(k.value(), v);
            assert_eq!(NodeKind::from_value(v), Some(k));
        }
        assert_eq!(NodeKind::from_value(8), None);
        assert!(NodeKind::try_from(200u8).is_err());
    }

    #[test]
    fn file_kind_values_are_pinned() {
        let pinned = [
            (FileKind::Source, 0),
            (FileKind::Test, 1),
            (FileKind::Data, 2),
            (FileKind::Config, 3),
            (FileKind::Asset, 4),
            (FileKind::Doc, 5),
            (FileKind::Generated, 6),
            (FileKind::Vendored, 7),
        ];
        assert_eq!(FileKind::ALL, pinned.map(|(k, _)| k));
        for (k, v) in pinned {
            assert_eq!(u8::from(k), v);
            assert_eq!(FileKind::try_from(v).ok(), Some(k));
        }
        assert_eq!(FileKind::from_value(8), None);
    }

    #[test]
    fn symbol_kind_values_are_pinned() {
        let pinned = [
            (SymbolKind::Function, 0),
            (SymbolKind::Method, 1),
            (SymbolKind::Class, 2),
            (SymbolKind::Struct, 3),
            (SymbolKind::Trait, 4),
            (SymbolKind::Interface, 5),
            (SymbolKind::Enum, 6),
            (SymbolKind::Constant, 7),
            (SymbolKind::Type, 8),
        ];
        assert_eq!(SymbolKind::ALL, pinned.map(|(k, _)| k));
        for (k, v) in pinned {
            assert_eq!(k.value(), v);
            assert_eq!(SymbolKind::from_value(v), Some(k));
        }
        assert_eq!(SymbolKind::from_value(9), None);
    }

    #[test]
    fn subkind_round_trips_by_node_kind() {
        for k in FileKind::ALL {
            let s = Subkind::from(k);
            assert_eq!(s.0, u16::from(k.value()));
            assert_eq!(s.file_kind(NodeKind::File), Some(k));
            assert_eq!(s.file_kind(NodeKind::Symbol), None);
        }
        for k in SymbolKind::ALL {
            let s = Subkind::from(k);
            assert_eq!(s.symbol_kind(NodeKind::Symbol), Some(k));
            assert_eq!(s.symbol_kind(NodeKind::File), None);
        }
        assert_eq!(Subkind(8).file_kind(NodeKind::File), None);
        assert_eq!(Subkind(256).symbol_kind(NodeKind::Symbol), None);
    }

    #[test]
    fn serde_round_trip() {
        for k in NodeKind::ALL {
            let j = serde_json::to_string(&k).unwrap();
            assert_eq!(serde_json::from_str::<NodeKind>(&j).unwrap(), k);
        }
        for k in FileKind::ALL {
            let j = serde_json::to_string(&k).unwrap();
            assert_eq!(serde_json::from_str::<FileKind>(&j).unwrap(), k);
        }
        for k in SymbolKind::ALL {
            let j = serde_json::to_string(&k).unwrap();
            assert_eq!(serde_json::from_str::<SymbolKind>(&j).unwrap(), k);
        }
        assert_eq!(
            serde_json::to_string(&NodeKind::External).unwrap(),
            "\"external\""
        );
        assert_eq!(serde_json::to_string(&Subkind(5)).unwrap(), "5");
        assert_eq!(serde_json::from_str::<Subkind>("5").unwrap(), Subkind(5));
    }
}
