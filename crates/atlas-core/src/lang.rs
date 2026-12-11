//! Source languages (SDD 18.4 `node.lang`), recognised by file extension.

use std::path::Path;

use crate::macros::numbered_enum;

numbered_enum! {
    /// Languages recognised by extension. `.h` counts as C (it is ambiguous
    /// with C++; deciding by content is out of scope).
    #[serde(rename_all = "lowercase")]
    pub enum Lang: u8 {
        Other = 0,
        C = 1,
        Cpp = 2,
        Rust = 3,
        Python = 4,
        TypeScript = 5,
        Tsx = 6,
        JavaScript = 7,
        Go = 8,
        CSharp = 9,
        Java = 10,
    }
}

impl Lang {
    /// Classify a path by its extension (case-sensitive, as on Linux).
    pub fn from_path(path: &Path) -> Lang {
        match path.extension().and_then(|e| e.to_str()) {
            Some("c" | "h") => Lang::C,
            Some("cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx") => Lang::Cpp,
            Some("rs") => Lang::Rust,
            Some("py" | "pyi") => Lang::Python,
            Some("ts" | "mts" | "cts") => Lang::TypeScript,
            Some("tsx") => Lang::Tsx,
            Some("js" | "mjs" | "cjs" | "jsx") => Lang::JavaScript,
            Some("go") => Lang::Go,
            Some("cs") => Lang::CSharp,
            Some("java") => Lang::Java,
            _ => Lang::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_pinned() {
        let pinned = [
            (Lang::Other, 0),
            (Lang::C, 1),
            (Lang::Cpp, 2),
            (Lang::Rust, 3),
            (Lang::Python, 4),
            (Lang::TypeScript, 5),
            (Lang::Tsx, 6),
            (Lang::JavaScript, 7),
            (Lang::Go, 8),
            (Lang::CSharp, 9),
            (Lang::Java, 10),
        ];
        assert_eq!(Lang::ALL, pinned.map(|(l, _)| l));
        for (l, v) in pinned {
            assert_eq!(l.value(), v);
            assert_eq!(Lang::from_value(v), Some(l));
        }
        assert_eq!(Lang::from_value(11), None);
    }

    #[test]
    fn from_path_by_extension() {
        for (n, l) in [
            ("a.c", Lang::C),
            ("a.h", Lang::C),
            ("a.cc", Lang::Cpp),
            ("a.hpp", Lang::Cpp),
            ("a.rs", Lang::Rust),
            ("a.pyi", Lang::Python),
            ("a.mts", Lang::TypeScript),
            ("a.tsx", Lang::Tsx),
            ("a.cjs", Lang::JavaScript),
            ("a.go", Lang::Go),
            ("a.cs", Lang::CSharp),
            ("A.java", Lang::Java),
            ("Makefile", Lang::Other),
            ("a.RS", Lang::Other),
            ("dir.rs/file", Lang::Other),
        ] {
            assert_eq!(Lang::from_path(Path::new(n)), l, "{n}");
        }
    }

    #[test]
    fn serde_round_trip() {
        for l in Lang::ALL {
            let j = serde_json::to_string(&l).unwrap();
            assert_eq!(serde_json::from_str::<Lang>(&j).unwrap(), l);
        }
        assert_eq!(serde_json::to_string(&Lang::CSharp).unwrap(), "\"csharp\"");
        assert_eq!(
            serde_json::to_string(&Lang::TypeScript).unwrap(),
            "\"typescript\""
        );
    }
}
