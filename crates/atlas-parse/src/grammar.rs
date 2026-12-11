//! Grammar loading and the per-language symbol queries.

use atlas_walk::Lang;
use tree_sitter::{Language, Query};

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

fn query_source(lang: Lang) -> Option<&'static str> {
    Some(match lang {
        Lang::C => include_str!("../queries/c/symbols.scm"),
        Lang::Rust => include_str!("../queries/rust/symbols.scm"),
        Lang::Python => include_str!("../queries/python/symbols.scm"),
        Lang::JavaScript => include_str!("../queries/javascript/symbols.scm"),
        // TSX is a superset of TypeScript: same query, compiled against its own grammar.
        Lang::TypeScript | Lang::Tsx => include_str!("../queries/typescript/symbols.scm"),
        Lang::Cpp | Lang::Go | Lang::CSharp | Lang::Java | Lang::Other => return None,
    })
}

pub(crate) struct Support {
    pub language: Language,
    pub query: Query,
    pub name_capture: u32,
}

/// Every language's compiled symbol query. Built once and shared by reference
/// across threads.
pub struct Queries {
    by_lang: Vec<(Lang, Support)>,
}

impl Queries {
    pub fn new() -> Result<Self, String> {
        let mut by_lang = Vec::new();
        for lang in Lang::ALL {
            let (Some(language), Some(src)) = (language(lang), query_source(lang)) else {
                continue;
            };
            let query =
                Query::new(&language, src).map_err(|e| format!("query for {lang:?}: {e}"))?;
            let name_capture = query
                .capture_index_for_name("name")
                .ok_or_else(|| format!("query for {lang:?} has no @name capture"))?;
            by_lang.push((
                lang,
                Support {
                    language,
                    query,
                    name_capture,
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
}
