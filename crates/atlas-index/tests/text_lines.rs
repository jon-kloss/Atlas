//! The lines of full-text hits against the words in their rows (#608): the
//! lines a hit is counted over are the ones whose words are in its row, doc
//! comments included, in every language.
//!
//! The property: for seeded files per language, the sum over the hits of
//! one word of their matching lines equals a count of the lines holding the
//! word made here, without the index's code. Then the cases of #608 as fixed
//! fixtures.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use atlas_graph::text::TextQuery;
use atlas_graph::{Store, TextHit};
use atlas_index::{IndexOptions, index_cold, text};

fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn index(root: &Path, parse_cache: bool) -> Store {
    let mut s = Store::in_memory().unwrap();
    let opts = IndexOptions {
        threads: 2,
        text: true,
        parse_cache,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, &mut s, &|_| {}, &AtomicBool::new(false)).expect("index");
    s
}

fn path_of(store: &Store, h: &TextHit) -> String {
    let n = store.node(h.node).unwrap().unwrap();
    String::from_utf8_lossy(n.path.as_bytes()).into_owned()
}

/// Sum of matching lines per file, over every hit of `q`, and the hits that
/// show no line.
fn counted(store: &Store, root: &Path, q: &str) -> (HashMap<String, u32>, Vec<String>) {
    let mut sums = HashMap::new();
    let mut empty = Vec::new();
    for h in text::search(store, root, &TextQuery::new(q, 100_000)).unwrap() {
        let p = path_of(store, &h);
        if h.matching_lines == 0 {
            let n = store.node(h.node).unwrap().unwrap();
            empty.push(format!("{p}: {}", n.name));
        }
        *sums.entry(p).or_insert(0) += h.matching_lines;
    }
    (sums, empty)
}

// ---------------------------------------------------------------------------
// The independent count.

/// Lines of `src` holding `word` as a token or one of its sub-words: case
/// does not matter, and the match must start and end at a word boundary,
/// where a boundary is anything but a letter or digit, or a lower-case
/// letter followed by a capital (`getWombat`, `wombatCount`).
fn lines_with(src: &str, word: &str) -> u32 {
    let w: Vec<char> = word.chars().collect();
    let mut n = 0;
    for line in src.split('\n') {
        let c: Vec<char> = line.chars().collect();
        let found = (0..c.len().saturating_sub(w.len() - 1)).any(|i| {
            let same = (0..w.len()).all(|k| c[i + k].to_lowercase().eq(w[k].to_lowercase()));
            if !same {
                return false;
            }
            let before = i == 0
                || !c[i - 1].is_alphanumeric()
                || (c[i - 1].is_lowercase() && c[i].is_uppercase());
            let j = i + w.len();
            let after = j == c.len()
                || !c[j].is_alphanumeric()
                || (c[j - 1].is_lowercase() && c[j].is_uppercase());
            before && after
        });
        n += u32::from(found);
    }
    n
}

#[test]
fn the_independent_count_splits_words_like_the_index() {
    let src = "wombat\ngetWombat\nwombatCount\nbig_wombat\nwombats\nmywombat\nWOMBAT x\n";
    assert_eq!(lines_with(src, "wombat"), 5);
}

// ---------------------------------------------------------------------------
// Seeded files.

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn chance(&mut self, pct: u64) -> bool {
        self.next() % 100 < pct
    }

    /// A word slot: the seeded word in one of its written forms, or another
    /// word.
    fn w(&mut self) -> &'static str {
        const FORMS: &[&str] = &[
            "wombat",
            "Wombat",
            "wombatCount",
            "getWombat",
            "wombat_size",
            "big_wombat",
        ];
        const OTHER: &[&str] = &["koala", "dingo", "quokka", "emuCount", "numbat_size"];
        if self.chance(45) {
            FORMS[self.below(FORMS.len())]
        } else {
            OTHER[self.below(OTHER.len())]
        }
    }
}

/// Doc comment, attribute and comment lines before a Rust item, indented.
fn rust_head(r: &mut Rng, ind: &str, out: &mut String, attr: &str) {
    for _ in 0..r.below(4) {
        out.push_str(&format!("{ind}/// doc {} here\n", r.w()));
    }
    if r.chance(30) {
        out.push('\n');
    }
    if r.chance(25) {
        out.push_str(&format!("{ind}// plain {}\n", r.w()));
    }
    if r.chance(40) {
        out.push_str(&format!("{ind}{attr}\n"));
    }
    if r.chance(30) {
        out.push_str(&format!(
            "{ind}#[deprecated(\n{ind}    since = \"1.0\",\n{ind}    note = \"old\"\n{ind})]\n"
        ));
    }
}

fn rust(r: &mut Rng) -> String {
    let mut s = format!("//! crate {} notes\n// top {}\n", r.w(), r.w());
    s.push_str(&format!("const NAME: &str = \"a {} b\";\n\n", r.w()));
    for k in 0..3 + r.below(4) {
        if r.chance(50) {
            rust_head(r, "", &mut s, "#[inline]");
            s.push_str(&format!("pub fn f{k}({}: u32) -> u32 {{\n", r.w()));
            s.push_str(&format!("    // inner {}\n", r.w()));
            s.push_str(&format!("    let m = \"say {}\";\n", r.w()));
            if r.chance(40) {
                rust_head(r, "    ", &mut s, "#[inline]");
                s.push_str(&format!(
                    "    fn inner{k}() {{\n        // {}\n    }}\n",
                    r.w()
                ));
            }
            s.push_str("    0\n}\n\n");
        } else {
            rust_head(r, "", &mut s, "#[derive(Debug, Clone)]");
            s.push_str(&format!("pub struct S{k} {{\n"));
            s.push_str(&format!("    /// field {}\n", r.w()));
            s.push_str(&format!("    pub {}: u32,\n}}\n\n", r.w()));
            if r.chance(30) {
                s.push_str(&format!("// between {}\n", r.w()));
            }
            s.push_str(&format!("impl S{k} {{\n"));
            for j in 0..1 + r.below(3) {
                rust_head(r, "    ", &mut s, "#[must_use]");
                s.push_str(&format!("    pub fn m{j}(&self) -> u32 {{\n"));
                s.push_str(&format!("        // {}\n", r.w()));
                s.push_str(&format!(
                    "        let {} = 1;\n        0\n    }}\n\n",
                    r.w()
                ));
            }
            s.push_str("}\n\n");
        }
    }
    s
}

fn python(r: &mut Rng) -> String {
    let mut s = format!(
        "# module {}\nimport os\n\nCONST = \"x {} y\"\n\n",
        r.w(),
        r.w()
    );
    for k in 0..2 + r.below(4) {
        if r.chance(30) {
            s.push_str(&format!("# above {}\n", r.w()));
        }
        if r.chance(50) {
            if r.chance(40) {
                s.push_str(&format!("@{}\n", r.w()));
            }
            s.push_str(&format!("def f{k}({}):\n", r.w()));
            if r.chance(50) {
                s.push_str(&format!("    \"\"\"Doc {}.\"\"\"\n", r.w()));
            }
            s.push_str(&format!("    # {}\n    return \"{}\"\n\n\n", r.w(), r.w()));
        } else {
            s.push_str(&format!(
                "class C{k}:\n    \"\"\"A {} class.\"\"\"\n\n",
                r.w()
            ));
            for j in 0..1 + r.below(3) {
                s.push_str(&format!("    # {}\n", r.w()));
                s.push_str(&format!("    def m{j}(self, {}):\n", r.w()));
                s.push_str(&format!("        \"\"\"Doc {}.\"\"\"\n", r.w()));
                s.push_str(&format!("        return \"{}\"\n\n", r.w()));
            }
            s.push('\n');
        }
    }
    s
}

/// JavaScript, or TypeScript with types.
fn script(r: &mut Rng, ts: bool) -> String {
    let ty = |t: &str| if ts { format!(": {t}") } else { String::new() };
    let mut s = format!("// file {}\nconst label = \"x {} y\";\n\n", r.w(), r.w());
    for k in 0..2 + r.below(4) {
        if r.chance(60) {
            s.push_str(&format!(
                "/**\n * Doc {}.\n * @param p {}\n */\n",
                r.w(),
                r.w()
            ));
        }
        if r.chance(30) {
            s.push('\n');
        }
        if r.chance(35) {
            s.push_str(&format!("// TODO {} later\n", r.w()));
        }
        if r.chance(50) {
            s.push_str(&format!(
                "export function f{k}({}{}){} {{\n",
                r.w(),
                ty("number"),
                ty("string")
            ));
            s.push_str(&format!("  // {}\n  return \"{}\";\n}}\n\n", r.w(), r.w()));
        } else {
            s.push_str(&format!("export class C{k} {{\n"));
            for j in 0..1 + r.below(3) {
                if r.chance(60) {
                    s.push_str(&format!("  /** Method {}. */\n", r.w()));
                }
                s.push_str(&format!("  m{j}({}{}) {{\n", r.w(), ty("number")));
                s.push_str(&format!(
                    "    // {}\n    return \"{}\";\n  }}\n",
                    r.w(),
                    r.w()
                ));
            }
            s.push_str("}\n\n");
        }
    }
    s
}

fn c(r: &mut Rng) -> String {
    let mut s = format!("/* file {} */\n#include <stdio.h>\n\n", r.w());
    s.push_str(&format!(
        "static const char *label = \"x {} y\";\n\n",
        r.w()
    ));
    for k in 0..2 + r.below(4) {
        if r.chance(50) {
            s.push_str(&format!("/* Doc {}. */\n", r.w()));
        }
        if r.chance(30) {
            s.push_str(&format!("// {}\n", r.w()));
        }
        if r.chance(60) {
            s.push_str(&format!("int f{k}(int {}) {{\n", r.w()));
            s.push_str(&format!("    /* {} */\n    return 0;\n}}\n\n", r.w()));
        } else {
            s.push_str(&format!("struct s{k} {{\n    int {};\n}};\n\n", r.w()));
        }
    }
    s
}

fn go(r: &mut Rng) -> String {
    format!(
        "package main\n\n// F says {}.\nfunc F() string {{\n\treturn \"{}\"\n}}\n",
        r.w(),
        r.w()
    )
}

const SEEDS: u64 = 12;

fn seeded(root: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for seed in 0..SEEDS {
        let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed + 1).wrapping_mul(0x1000_0001));
        files.push((format!("s{seed}/lib.rs"), rust(&mut r)));
        files.push((format!("s{seed}/mod.py"), python(&mut r)));
        files.push((format!("s{seed}/app.ts"), script(&mut r, true)));
        files.push((format!("s{seed}/app.js"), script(&mut r, false)));
        files.push((format!("s{seed}/lib.c"), c(&mut r)));
        files.push((format!("s{seed}/main.go"), go(&mut r)));
    }
    for (p, body) in &files {
        put(root, p, body);
    }
    files
}

fn tmp() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    (tmp, root)
}

fn check_seeded(parse_cache: bool) {
    let (_t, root) = tmp();
    let files = seeded(&root);
    let store = index(&root, parse_cache);
    let (sums, empty) = counted(&store, &root, "wombat");
    assert!(empty.is_empty(), "hits with no line: {empty:?}");
    let mut wrong = Vec::new();
    let mut total = 0;
    for (p, body) in &files {
        let want = if p.ends_with(".go") {
            // No grammar for Go: its files have no rows, so no hits.
            0
        } else {
            lines_with(body, "wombat")
        };
        total += want;
        let got = sums.get(p).copied().unwrap_or(0);
        if got != want {
            wrong.push(format!("{p}: {got} counted, {want} lines\n{body}"));
        }
    }
    assert!(total > 100, "the seeds place the word: {total}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn matching_lines_add_up_to_the_lines_holding_the_word() {
    check_seeded(true);
}

#[test]
fn matching_lines_add_up_without_the_parse_cache() {
    check_seeded(false);
}

#[test]
fn go_files_hold_the_word_and_give_no_hits() {
    let (_t, root) = tmp();
    seeded(&root);
    let store = index(&root, true);
    let (sums, _) = counted(&store, &root, "wombat");
    assert!(sums.keys().all(|p| !p.ends_with(".go")));
}

// ---------------------------------------------------------------------------
// The cases of #608.

/// (qualified name or `(file)`, lines, matching lines) of the hits of `q` in
/// `rel`.
fn hits_in(store: &Store, root: &Path, q: &str, rel: &str) -> Vec<(String, Vec<u32>, u32)> {
    text::search(store, root, &TextQuery::new(q, 1000))
        .unwrap()
        .into_iter()
        .filter(|h| path_of(store, h) == rel)
        .map(|h| {
            let n = store.node(h.node).unwrap().unwrap();
            let name = if n.file.is_some_and(|f| f != n.id) {
                n.name
            } else {
                "(file)".to_owned()
            };
            (name, h.lines, h.matching_lines)
        })
        .collect()
}

fn fixed(root: &Path) {
    // ripgrep crates/pcre2/src/matcher.rs:233: a doc, then an attribute
    // over several lines.
    put(
        root,
        "rs/deprecated.rs",
        "pub struct B;\n\
         impl B {\n    \
             /// This is now deprecated and is a no-op.\n    \
             ///\n    \
             /// Previously it could cause undefined behavior.\n    \
             #[deprecated(\n        \
                 since = \"0.2.4\",\n        \
                 note = \"now a no-op\"\n    \
             )]\n    \
             pub fn disable_utf_check(&mut self) -> &mut B {\n        \
                 self\n    \
             }\n\
         }\n",
    );
    // ripgrep crates/printer/src/json.rs:118: a blank line between the doc
    // and `#[derive]`.
    put(
        root,
        "rs/blank.rs",
        "/// The JSON printer.\n\
         ///\n\
         /// Every message is one line.\n\
         \n\
         #[derive(Clone, Debug)]\n\
         pub struct JSON {\n    \
             wtr: u32,\n\
         }\n",
    );
    // excalidraw packages/math/point.ts:145: a JSDoc, then a plain comment,
    // then the function: the parser gives it no doc.
    put(
        root,
        "ts/point.ts",
        "/**\n\
         \x20* Translate a point.\n\
         \x20* WARNING: account for rotation on base coordinates.\n\
         \x20*/\n\
         // TODO most use is between global and local coords\n\
         export function pointTranslate(p: number): number {\n  \
             return p;\n\
         }\n",
    );
    // Camel case: `asref` finds the token `AsRef`; `AsRef` finds `AsRef` and
    // `as_ref`, not `as` or `ref` alone.
    put(
        root,
        "rs/camel.rs",
        "pub fn convert<T: AsRef<str>>(v: T) -> usize {\n    \
             let n = v.as_ref().len();\n    \
             let r = &n;\n    \
             let k = n as u64;\n    \
             *r\n\
         }\n",
    );
    put(
        root,
        "ts/hooks.ts",
        "import { useRef } from \"react\";\nconst ref = 1;\nexport const x = useRef(ref);\n",
    );
}

#[test]
fn doc_lines_before_a_multi_line_attribute_are_the_symbol_s() {
    let (_t, root) = tmp();
    fixed(&root);
    for cache in [true, false] {
        let s = index(&root, cache);
        assert_eq!(
            hits_in(&s, &root, "undefined", "rs/deprecated.rs"),
            [("B::disable_utf_check".to_owned(), vec![5], 1)],
            "parse cache {cache}"
        );
        // The attribute's lines are the file's, as its words are (by design,
        // the words inside its arguments are not indexed).
        let mut h = hits_in(&s, &root, "deprecated", "rs/deprecated.rs");
        h.sort();
        assert_eq!(
            h,
            [
                ("(file)".to_owned(), vec![6], 1),
                ("B::disable_utf_check".to_owned(), vec![3], 1)
            ],
        );
    }
}

#[test]
fn doc_lines_before_a_blank_line_and_derive_are_the_symbol_s() {
    let (_t, root) = tmp();
    fixed(&root);
    for cache in [true, false] {
        let s = index(&root, cache);
        assert_eq!(
            hits_in(&s, &root, "every", "rs/blank.rs"),
            [("JSON".to_owned(), vec![3], 1)],
            "parse cache {cache}"
        );
    }
}

#[test]
fn a_jsdoc_the_parser_does_not_give_is_the_file_s() {
    let (_t, root) = tmp();
    fixed(&root);
    for cache in [true, false] {
        let s = index(&root, cache);
        for q in ["rotation", "coords"] {
            let h = hits_in(&s, &root, q, "ts/point.ts");
            let want = if q == "rotation" { 3 } else { 5 };
            assert_eq!(
                h,
                [("(file)".to_owned(), vec![want], 1)],
                "{q}, cache {cache}"
            );
        }
    }
}

#[test]
fn camel_case_tokens_count_the_lines_that_hold_them() {
    let (_t, root) = tmp();
    fixed(&root);
    let s = index(&root, true);
    assert_eq!(
        hits_in(&s, &root, "asref", "rs/camel.rs"),
        [("convert".to_owned(), vec![1], 1)]
    );
    assert_eq!(
        hits_in(&s, &root, "AsRef", "rs/camel.rs"),
        [("convert".to_owned(), vec![1, 2], 2)]
    );
    let file = |q| {
        let mut h = hits_in(&s, &root, q, "ts/hooks.ts");
        h.sort();
        h
    };
    let want = [
        ("(file)".to_owned(), vec![1], 1),
        ("x".to_owned(), vec![3], 1),
    ];
    assert_eq!(file("useref"), want);
    assert_eq!(file("useRef"), want);
}
