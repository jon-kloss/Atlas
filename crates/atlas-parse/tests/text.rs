//! Full-text words per symbol (story #315): each language's identifiers
//! with their sub-words, comment text and string contents, per symbol and
//! for the file's remainder.

use atlas_core::Lang;
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file, extract_text};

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
fn c_has_one_file_row() {
    check(
        Lang::C,
        C,
        &[(
            "<file>",
            "kmalloc order size printk",
            "kernel memory allocator round up",
            "linux slab allocating pages",
        )],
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
