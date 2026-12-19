//! Full-text words per symbol (story #315): each language's identifiers
//! with their sub-words, comment text and string contents, per symbol and
//! for the file's remainder.

use atlas_core::Lang;
use atlas_parse::{
    FileParse, Queries, RowSpan, ThreadCtx, extract_file, extract_text, fingerprints, line_rows,
    may_have_docs,
};

fn parse(lang: Lang, src: &str, text: bool) -> FileParse {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.text = text;
    extract_file(&mut ctx, lang, src.as_bytes())
}

/// (symbol name or "<file>", ident, comment, string) per row.
fn rows(lang: Lang, src: &str) -> Vec<(String, String, String, String)> {
    let fp = parse(lang, src, true);
    fp.text
        .rows
        .iter()
        .map(|r| {
            let name = r.symbol.map_or("<file>".to_owned(), |i| {
                fp.symbols[i as usize].qualified.clone()
            });
            (name, r.ident.clone(), r.comment.clone(), r.string.clone())
        })
        .collect()
}

fn row(n: &str, i: &str, c: &str, s: &str) -> (String, String, String, String) {
    (n.into(), i.into(), c.into(), s.into())
}

fn check(lang: Lang, src: &str, want: &[(&str, &str, &str, &str)]) {
    let want: Vec<_> = want.iter().map(|w| row(w.0, w.1, w.2, w.3)).collect();
    assert_eq!(rows(lang, src), want, "{lang:?}");
}

#[test]
fn rust_rows() {
    check(
        Lang::Rust,
        RUST,
        &[
            (
                "<file>",
                "std fs file httpserver http server",
                "reads json files",
                "",
            ),
            (
                "parseJsonFile",
                "parsejsonfile parse json file path result value error open msg serde from reader",
                // The doc comment belongs to the function it documents.
                "parses one json file open the first",
                "could not read config",
            ),
            ("HttpServer", "httpserver http server max conn", "", ""),
            ("HttpServer::start", "start", "", "raw text"),
        ],
    );
}

#[test]
fn python_rows() {
    check(
        Lang::Python,
        PY,
        &[
            ("<file>", "os", "database helpers", ""),
            // A docstring is read as a comment.
            ("QuerySet", "queryset query set", "lazy database lookup", ""),
            (
                "QuerySet.filter",
                "filter self kwargs name clone",
                "narrow the rows",
                "select from table",
            ),
            ("TIMEOUT", "timeout", "", "slow query"),
        ],
    );
}

#[test]
fn typescript_rows() {
    check(
        Lang::TypeScript,
        TS,
        &[
            ("<file>", "", "api client", ""),
            ("ApiClient", "apiclient api client baseurl base url", "", ""),
            (
                "fetchUser",
                "fetchuser fetch user id promise http get",
                "get request",
                "users",
            ),
        ],
    );
}

#[test]
fn javascript_rows() {
    check(
        Lang::JavaScript,
        JS,
        &[
            ("<file>", "", "open connection", ""),
            ("db", "db require", "", "database"),
            (
                "connectDb",
                "connectdb connect db opts open poolsize pool size label",
                "",
                "main pool",
            ),
        ],
    );
}

#[test]
fn tsx_rows_read_jsx_text_as_strings() {
    check(
        Lang::Tsx,
        TSX,
        &[(
            "Banner",
            "banner title props h1 classname class name",
            "",
            "big welcome home",
        )],
    );
}

#[test]
fn c_rows() {
    check(
        Lang::C,
        C,
        &[
            ("<file>", "", "kernel memory allocator", "linux slab"),
            (
                "kmalloc_order",
                "kmalloc order size printk",
                "round up",
                "allocating pages",
            ),
        ],
    );
}

#[test]
fn off_by_default() {
    for (lang, src) in [(Lang::Rust, RUST), (Lang::C, C)] {
        assert!(parse(lang, src, false).text.rows.is_empty());
    }
}

#[test]
fn cache_hit_path_gives_the_same_rows() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for (lang, src) in [
        (Lang::Rust, RUST),
        (Lang::Python, PY),
        (Lang::Tsx, TSX),
        (Lang::C, C),
    ] {
        let full = parse(lang, src, true);
        let plain = parse(lang, src, false);
        assert_eq!(
            extract_text(&mut ctx, lang, src.as_bytes(), &plain.symbols),
            full.text,
            "{lang:?}"
        );
        // Everything else is unchanged by the switch.
        let mut without = full.clone();
        without.text = Default::default();
        assert_eq!(without, plain);
    }
}

#[test]
fn long_tokens_and_full_columns_are_cut_and_counted() {
    let blob = "QUJD".repeat(40);
    let mut src = format!("fn f() {{ let s = \"{blob} ok\"; }}\n// ");
    // 20,000 distinct words of 5 to 6 bytes: more than one column holds.
    for i in 0..20_000 {
        src.push_str(&format!("w{i:05} "));
    }
    src.push('\n');
    let fp = parse(Lang::Rust, &src, true);
    assert_eq!(fp.text.long_tokens, 1);
    assert!(fp.text.cut_words > 0);
    let f = &fp.text.rows.iter().find(|r| r.symbol.is_some()).unwrap();
    assert_eq!(f.string, "ok");
    let rest = &fp.text.rows[0];
    assert!(rest.comment.len() <= atlas_parse::text::MAX_FIELD_BYTES);
    assert!(rest.comment.starts_with("w00000 "));
}

#[test]
fn hostile_bytes_do_not_break_extraction() {
    let src = "fn a() { let s = \"\0\u{202e}x\u{0301}y\"; } // \u{feff}NEAR OR *\n";
    let fp = parse(Lang::Rust, src, true);
    assert!(!fp.text.rows.is_empty());
    let bad = [0xffu8, 0xfe, b'f', b'n', b' ', b'z', b'(', b')', b'{', b'}'];
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.text = true;
    let fp = extract_file(&mut ctx, Lang::Rust, &bad);
    assert!(fp.text.rows.iter().all(|r| !r.ident.contains('\u{fffd}')));
}

const RUST: &str = r#"//! Reads JSON files.
use std::fs::File;

/// Parses one JSON file.
pub fn parseJsonFile(path: &str) -> Result<Value, Error> {
    // open the file first
    let f = File::open(path)?;
    let msg = "could not read config";
    serde_json::from_reader(f)
}

struct HttpServer { max_conn: u32 }

impl HttpServer {
    fn start(&self) { let x = r"raw text"; }
}
"#;

const PY: &str = r#"# Database helpers.
import os

class QuerySet:
    """Lazy database lookup."""
    def filter(self, **kwargs):
        # narrow the rows
        name = f"select {kwargs} from table"
        return self._clone()

TIMEOUT = "slow query"
"#;

const TS: &str = r#"// API client.
interface ApiClient { baseUrl: string }

export function fetchUser(id: number): Promise<User> {
  /* GET request */
  return http.get(`/users/${id}`);
}
"#;

const JS: &str = r#"const db = require("database");
// Open a connection.
function connectDb(opts) {
  return db.open({ poolSize: opts.size, label: 'main pool' });
}
"#;

const TSX: &str = r#"export function Banner({ title }: Props) {
  return <h1 className="big">Welcome home {title}</h1>;
}
"#;

const C: &str = r#"/* Kernel memory allocator. */
#include <linux/slab.h>
static int kmalloc_order(size_t size) {
    // round up
    printk("allocating pages\n");
    return size;
}
"#;

// Line rows (#608).

/// The fixture files whose symbols carry docs, with their languages.
fn doc_fixtures() -> Vec<(Lang, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut out = Vec::new();
    for (sub, ext, lang) in [
        ("rust", "rs", Lang::Rust),
        ("ts", "ts", Lang::TypeScript),
        ("ts", "tsx", Lang::Tsx),
        ("js", "js", Lang::JavaScript),
        ("py", "py", Lang::Python),
    ] {
        let Ok(rd) = std::fs::read_dir(dir.join(sub)) else {
            continue;
        };
        let mut paths: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if p.extension().and_then(|e| e.to_str()) == Some(ext) {
                out.push((lang, std::fs::read_to_string(&p).unwrap()));
            }
        }
    }
    out
}

/// Every comment word on a line is in the row `line_rows` gives the line,
/// when the line holds the bytes of one row only.
#[test]
fn line_rows_give_each_comment_line_the_row_of_its_words() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.text = true;
    let mut checked = 0;
    for (lang, src) in doc_fixtures() {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        let spans: Vec<RowSpan> = fp.symbols.iter().map(RowSpan::from).collect();
        let lines: Vec<&str> = src.split('\n').collect();
        let rows = line_rows(&spans, lines.len() as u32);
        let comment_of = |row: Option<u32>| {
            fp.text
                .rows
                .iter()
                .find(|r| r.symbol == row)
                .map_or(String::new(), |r| r.comment.clone())
        };
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim_start();
            let is_comment = if lang == Lang::Python {
                t.starts_with('#')
            } else {
                ["//", "/*", "*"].iter().any(|m| t.starts_with(m))
            };
            if !is_comment {
                continue;
            }
            let have: Vec<String> = comment_of(rows[i]).split(' ').map(str::to_owned).collect();
            for tok in atlas_core::text::tokens(t) {
                let w = atlas_core::text::lower(tok);
                if !atlas_core::text::keep(&w) {
                    continue;
                }
                assert!(
                    have.contains(&w),
                    "{lang:?} line {}: {w:?} not in row {:?}\n{line}",
                    i + 1,
                    rows[i]
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 30, "{checked} words checked");
}

#[test]
fn may_have_docs_is_true_wherever_the_parser_finds_one() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let mut docs = 0;
    for (lang, src) in doc_fixtures() {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        let n = fp.symbols.iter().filter(|s| s.doc.is_some()).count();
        docs += n;
        if n > 0 {
            assert!(may_have_docs(lang, src.as_bytes()), "{lang:?}");
        }
    }
    assert!(docs > 0);
    assert!(!may_have_docs(
        Lang::Rust,
        b"// plain\n//! inner\nfn a() {}\n"
    ));
    assert!(!may_have_docs(
        Lang::Python,
        b"def a():\n    \"\"\"/** doc */\"\"\"\n"
    ));
}

#[test]
fn fingerprints_are_the_compiled_queries_ones() {
    let q = Queries::new().unwrap();
    for lang in Lang::ALL {
        let want = (q.fingerprint(lang), q.fingerprint_with_refs(lang));
        let got = fingerprints(lang).unwrap_or((0, 0));
        assert_eq!(got, want, "{lang:?}");
    }
}

#[test]
fn line_rows_paint_inner_definitions_and_docs_last() {
    let s = |lines, doc| RowSpan { lines, doc };
    // An outer item over 1-10, an inner one over 6-8 with its doc on 4-5,
    // and a sibling on line 12 whose doc is on 11.
    let spans = [
        s((1, 10), None),
        s((6, 8), Some((4, 5))),
        s((12, 12), Some((11, 11))),
    ];
    let rows = line_rows(&spans, 13);
    let want = [0, 0, 0, 1, 1, 1, 1, 1, 0, 0, 2, 2];
    let want: Vec<Option<u32>> = want.iter().map(|&r| Some(r)).chain([None]).collect();
    assert_eq!(rows, want);
}
