//! Golden spans per language (story #140). Each fixture in `tests/highlight/`
//! has a `.golden` file listing `start end class text` per span, where the
//! offsets are editor offsets (UTF-16 units). Regenerate with
//! `UPDATE_GOLDEN=1 cargo test -p atlas-parse --test highlight` and review
//! the diff by eye.

use std::path::Path;

use atlas_core::Lang;
use atlas_parse::highlight::{CLASS_NAMES, highlight};

fn render(file: &str) -> (String, String) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/highlight");
    let path = dir.join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    let lang = Lang::from_path(&path);
    let r = highlight(lang, &text, None);
    assert!(r.skipped.is_none(), "{file}: {:?}", r.skipped);
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = String::new();
    for s in &r.spans {
        let t = String::from_utf16(&units[s.start as usize..s.end as usize]).unwrap();
        out.push_str(&format!(
            "{} {} {} {:?}\n",
            s.start, s.end, CLASS_NAMES[s.class as usize], t
        ));
    }
    (
        out,
        dir.join(format!("{file}.golden")).display().to_string(),
    )
}

fn check(file: &str) {
    let (got, golden) = render(file);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&golden).unwrap_or_default();
    assert_eq!(got, want, "{file}: spans differ from {golden}");
}

#[test]
fn typescript() {
    check("sample.ts");
}
#[test]
fn tsx() {
    check("sample.tsx");
}
#[test]
fn javascript() {
    check("sample.js");
}
#[test]
fn python() {
    check("sample.py");
}
#[test]
fn rust() {
    check("sample.rs");
}

/// What the goldens must contain, so a regenerated golden that lost the
/// meaning is caught: these pairs are checked by hand once and pinned here.
#[test]
fn goldens_mark_the_expected_things() {
    let want: &[(&str, &[(&str, &str)])] = &[
        (
            "sample.ts",
            &[
                ("keyword", "interface"),
                ("keyword", "export"),
                ("function", "greet"),
                ("type", "Greeter"),
                ("string", "\"node:fs\""),
                ("comment", "// Greets a user."),
                ("number", "42"),
            ],
        ),
        (
            "sample.tsx",
            &[
                ("tag", "div"),
                ("keyword", "export"),
                ("string", "\"card\""),
            ],
        ),
        (
            "sample.js",
            &[
                ("keyword", "function"),
                ("function", "add"),
                ("comment", "/* sum */"),
                ("tag", "span"),
                ("number", "3.5"),
            ],
        ),
        (
            "sample.py",
            &[
                ("keyword", "class"),
                ("keyword", "def"),
                ("function", "greet"),
                ("comment", "# A greeter."),
                ("number", "42"),
            ],
        ),
        (
            "sample.rs",
            &[
                ("keyword", "struct"),
                ("keyword", "pub"),
                ("function", "new"),
                ("type", "Point"),
                ("comment", "//! Crate docs."),
                ("string", "\"é😀"),
                ("escape", "\\n"),
            ],
        ),
    ];
    for (file, pairs) in want {
        let (got, _) = render(file);
        for (class, text) in *pairs {
            assert!(
                got.lines().any(|l| l.contains(&format!(" {class} ")) && l.ends_with(&format!("{text:?}"))),
                "{file}: no {class} span {text:?}\n{got}"
            );
        }
    }
}
