//! Reference records: what one file names and imports, before resolution
//! (SDD 6.3, 18.2). The parse stage writes them; the resolver turns them into
//! edges. The binary encoding lives with the parse cache, not here.

use serde::{Deserialize, Serialize};
use twox_hash::XxHash3_64;

use crate::macros::numbered_enum;

numbered_enum! {
    /// What a [`Reference`] does with the name it mentions.
    #[serde(rename_all = "snake_case")]
    pub enum RefKind: u8 {
        /// A call: `f()`, `x.f()`, `new F()`.
        Call = 0,
        /// A type named in a signature, annotation, cast or generic argument.
        TypeUse = 1,
        /// A base class, implemented interface or trait.
        Inherit = 2,
    }
}

numbered_enum! {
    /// The syntactic form of an [`Import`].
    #[serde(rename_all = "snake_case")]
    pub enum ImportForm: u8 {
        /// `import { a, b as c } from "m"`, `from m import a`, `use m::{a, b}`.
        Named = 0,
        /// `import a from "m"`.
        Default = 1,
        /// `import * as ns from "m"`, `import m`, `import m as ns`.
        Namespace = 2,
        /// `from m import *`, `use m::*`.
        Glob = 3,
        /// `import "m"`: run for its effects, binds nothing.
        SideEffect = 4,
        /// Rust `mod m;`.
        ModDecl = 5,
        /// `export { a } from "m"`, `export * from "m"`, `pub use m::a`.
        ReExport = 6,
        /// `require("m")`.
        Require = 7,
    }
}

numbered_enum! {
    /// How a [`TypeBinding`] binds its name.
    #[serde(rename_all = "snake_case")]
    pub enum BindingKind: u8 {
        /// A function or method parameter, `self`, `this` and `cls` included.
        Param = 0,
        /// A local variable: annotated, or with no type written.
        Local = 1,
        /// A field or property of a type (scope is the type).
        Field = 2,
        /// A local initialised by a constructor call (`Foo::new()`,
        /// `Foo { .. }`, `new Foo()`, `Foo()`).
        Constructed = 3,
        /// The declared return type of a function or method (scope is the
        /// function; name is the function's name): the type of a call's
        /// value, for the next link of a chain (`a.b().c()`).
        Return = 4,
        /// The type a call's value has after `?` (`T` of a declared
        /// `Result<T, E>` or `Option<T>`), for `a.b()?.c()`. Scope and name
        /// as [`BindingKind::Return`].
        ReturnTry = 5,
    }
}

/// A name bound in a file with the type written at the binding (SDD 18.3:
/// "the receiver's declared or annotated type"). Nothing here is inferred.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TypeBinding {
    /// Index of the enclosing symbol: the function for parameters and
    /// locals, the type for fields (Python: the method holding `self.x =`);
    /// `None` at the top level of a file (TypeScript `const x = new Foo()`).
    pub scope: Option<u32>,
    /// The bound name (`x`, `self`, `cache`). Empty for a TypeScript and
    /// JavaScript body mark, which binds nothing (`atlas-parse`
    /// `bindings/typescript.rs`).
    pub name: String,
    /// The last segment of the written type, wrappers removed (`Foo` for
    /// `&mut Box<a::Foo<T>>`). Empty when no type is written: the binding
    /// is kept so that a later binding of the same name hides an earlier
    /// typed one.
    pub type_name: String,
    /// The path before [`TypeBinding::type_name`] as written (`a` for
    /// `a::Foo`, `mod` for `mod.Foo`), or empty. A TypeScript indexed
    /// access type `a.A["x"]["y"]` has the base type's whole path here
    /// (`a.A`) and its keys in brackets as the name (`[x][y]`).
    pub type_qualifier: String,
    /// 1-based line of the name. A typed or constructed local holds only
    /// after its statement: its line is the statement's last line, and it
    /// applies to later lines.
    pub line: u32,
    pub kind: BindingKind,
}

/// The longest [`Reference::qualifier`] kept, in bytes. Longer qualifiers are
/// cut at a character boundary by [`cap_qualifier`].
pub const MAX_QUALIFIER_BYTES: usize = 256;

/// `s` cut to at most [`MAX_QUALIFIER_BYTES`], at a character boundary.
pub fn cap_qualifier(s: &str) -> &str {
    if s.len() <= MAX_QUALIFIER_BYTES {
        return s;
    }
    let mut end = MAX_QUALIFIER_BYTES;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// One use of a name in a file.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Reference {
    pub kind: RefKind,
    /// The last segment as written (`get` in `self.cache.get()`).
    pub name: String,
    /// The text before the name as written (`crate::store`, `self.cache`, or
    /// empty). Writers cut it with [`cap_qualifier`] to at most
    /// [`MAX_QUALIFIER_BYTES`]; readers must not rely on the bound.
    pub qualifier: String,
    /// Index of the enclosing symbol in the file's symbol list; `None` at
    /// file top level.
    pub scope: Option<u32>,
    /// 1-based line of the name.
    pub line: u32,
    /// 0-based byte column of the name.
    pub col: u32,
}

/// One name an [`Import`] binds, with its local alias if renamed.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImportedName {
    pub name: String,
    pub alias: Option<String>,
}

/// One import, `use`, `require` or module declaration.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Import {
    /// The module as written (`./util`, `crate::store`, `os.path`).
    pub module: String,
    pub form: ImportForm,
    /// Leading dots of a Python relative import; 0 elsewhere.
    pub level: u8,
    pub names: Vec<ImportedName>,
    /// Index of the enclosing symbol, as [`Reference::scope`].
    pub scope: Option<u32>,
    /// 1-based line.
    pub line: u32,
}

/// Everything one file imports and references.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileRefs {
    pub imports: Vec<Import>,
    pub refs: Vec<Reference>,
    /// Names with written types, in source order.
    #[serde(default)]
    pub bindings: Vec<TypeBinding>,
    /// Inline modules (`mod a { ... }` in Rust), in source order, so the
    /// resolver can tell which module a `use` inside one belongs to (an
    /// inline module is not a symbol). Empty for other languages.
    #[serde(default)]
    pub modules: Vec<ModuleSpan>,
    /// Names that may use a function or method where no reference is
    /// resolved (bug #395): the last segment of a path or name written as a
    /// value outside a call (`.map(Foo::parse)`), and the name of each
    /// method called on a value (`x.f()`). Distinct, ascending. Only the
    /// unused-code rule reads them, through [`mention_key`]; they give no
    /// edge. Empty for languages that do not fill them.
    #[serde(default)]
    pub mentions: Vec<String>,
}

/// The names of the inline modules in `mods` whose lines hold `line`,
/// outermost first, joined by `::`; empty when none does.
pub fn module_path_at(mods: &[ModuleSpan], line: u32) -> String {
    let mut held: Vec<&ModuleSpan> = mods
        .iter()
        .filter(|m| m.line <= line && line <= m.end_line)
        .collect();
    held.sort_by_key(|m| (m.line, std::cmp::Reverse(m.end_line)));
    held.iter()
        .map(|m| m.name.as_str())
        .collect::<Vec<_>>()
        .join("::")
}

/// One inline module and its lines.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModuleSpan {
    pub name: String,
    /// 1-based line of the `mod` keyword's item.
    pub line: u32,
    /// 1-based last line of the item, inclusive.
    pub end_line: u32,
}

/// The key of a name in the reverse index `ref_name`: XXH3-64 of its bytes.
/// Parse, resolve and the store all use this function so they agree. Stored
/// in SQLite as the `i64` bit cast ([`name_key_i64`]).
pub fn name_key(name: &str) -> u64 {
    XxHash3_64::oneshot(name.as_bytes())
}

/// The key under which a [`FileRefs::mentions`] name is kept in the name
/// index: [`name_key`] of the name after a NUL byte, so it never equals the
/// key of a referenced name (no identifier holds a NUL).
pub fn mention_key(name: &str) -> u64 {
    let mut b = Vec::with_capacity(name.len() + 1);
    b.push(0);
    b.extend_from_slice(name.as_bytes());
    XxHash3_64::oneshot(&b)
}

/// [`name_key`] bit-cast to `i64`, as stored.
pub fn name_key_i64(name: &str) -> i64 {
    name_key(name) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ref_kind_values_are_pinned() {
        let pinned = [
            (RefKind::Call, 0),
            (RefKind::TypeUse, 1),
            (RefKind::Inherit, 2),
        ];
        assert_eq!(RefKind::ALL, pinned.map(|(k, _)| k));
        for (k, v) in pinned {
            assert_eq!(k.value(), v);
            assert_eq!(RefKind::from_value(v), Some(k));
        }
        assert_eq!(RefKind::from_value(3), None);
    }

    #[test]
    fn import_form_values_are_pinned() {
        let pinned = [
            (ImportForm::Named, 0),
            (ImportForm::Default, 1),
            (ImportForm::Namespace, 2),
            (ImportForm::Glob, 3),
            (ImportForm::SideEffect, 4),
            (ImportForm::ModDecl, 5),
            (ImportForm::ReExport, 6),
            (ImportForm::Require, 7),
        ];
        assert_eq!(ImportForm::ALL, pinned.map(|(k, _)| k));
        for (k, v) in pinned {
            assert_eq!(k.value(), v);
            assert_eq!(ImportForm::from_value(v), Some(k));
        }
        assert_eq!(ImportForm::from_value(8), None);
    }

    #[test]
    fn binding_kind_values_are_pinned() {
        let pinned = [
            (BindingKind::Param, 0),
            (BindingKind::Local, 1),
            (BindingKind::Field, 2),
            (BindingKind::Constructed, 3),
            (BindingKind::Return, 4),
            (BindingKind::ReturnTry, 5),
        ];
        assert_eq!(BindingKind::ALL, pinned.map(|(k, _)| k));
        for (k, v) in pinned {
            assert_eq!(k.value(), v);
            assert_eq!(BindingKind::from_value(v), Some(k));
        }
        assert_eq!(BindingKind::from_value(6), None);
    }

    #[test]
    fn serde_round_trip() {
        for k in RefKind::ALL {
            let j = serde_json::to_string(&k).unwrap();
            assert_eq!(serde_json::from_str::<RefKind>(&j).unwrap(), k);
        }
        for f in ImportForm::ALL {
            let j = serde_json::to_string(&f).unwrap();
            assert_eq!(serde_json::from_str::<ImportForm>(&j).unwrap(), f);
        }
        assert_eq!(
            serde_json::to_string(&ImportForm::SideEffect).unwrap(),
            "\"side_effect\""
        );
        let refs = FileRefs {
            imports: vec![Import {
                module: "./util".into(),
                form: ImportForm::Named,
                level: 0,
                names: vec![ImportedName {
                    name: "a".into(),
                    alias: Some("b".into()),
                }],
                scope: None,
                line: 1,
            }],
            refs: vec![Reference {
                kind: RefKind::Call,
                name: "get".into(),
                qualifier: "self.cache".into(),
                scope: Some(2),
                line: 10,
                col: 15,
            }],
            bindings: vec![TypeBinding {
                scope: Some(2),
                name: "x".into(),
                type_name: "Foo".into(),
                type_qualifier: "a".into(),
                line: 9,
                kind: BindingKind::Param,
            }],
            modules: vec![ModuleSpan {
                name: "inner".into(),
                line: 3,
                end_line: 8,
            }],
            mentions: vec!["parse".into()],
        };
        let j = serde_json::to_string(&refs).unwrap();
        assert_eq!(serde_json::from_str::<FileRefs>(&j).unwrap(), refs);
        assert_eq!(FileRefs::default().refs.len(), 0);
    }

    #[test]
    fn name_key_is_xxh3_of_the_bytes() {
        // XXH3-64 of the empty input, as pinned in `id.rs`.
        assert_eq!(name_key(""), 0x2d06_8005_38d3_94c2);
        assert_eq!(name_key_i64("get"), name_key("get") as i64);
        assert_ne!(name_key("get"), name_key("set"));
        assert_ne!(mention_key("get"), name_key("get"));
        assert_eq!(mention_key("get"), name_key("\0get"));
    }

    #[test]
    fn qualifier_is_capped_at_a_char_boundary() {
        assert_eq!(cap_qualifier("a.b"), "a.b");
        let long = "é".repeat(MAX_QUALIFIER_BYTES);
        let cut = cap_qualifier(&long);
        assert!(cut.len() <= MAX_QUALIFIER_BYTES);
        assert_eq!(cut.len(), MAX_QUALIFIER_BYTES);
        let odd = format!("x{}", "é".repeat(MAX_QUALIFIER_BYTES));
        assert_eq!(cap_qualifier(&odd).len(), MAX_QUALIFIER_BYTES - 1);
    }
}
