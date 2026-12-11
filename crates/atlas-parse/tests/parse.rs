use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use atlas_parse::{
    MAX_NESTING, Queries, ThreadCtx, language, parse_all, parse_file, parse_file_symbols,
};
use atlas_walk::{FileEntry, Lang, WalkOptions, walk};

fn names(lang: Lang, src: &str) -> Vec<String> {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let (out, mut n) = parse_file_symbols(&mut ctx, lang, src.as_bytes());
    assert!(out.parsed && !out.timed_out);
    assert!(!out.error_nodes, "fixture for {lang:?} has syntax errors");
    n.sort();
    n
}

fn sorted(v: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = v.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}

#[test]
fn every_supported_language_has_a_grammar() {
    for l in [
        Lang::C,
        Lang::Rust,
        Lang::Python,
        Lang::JavaScript,
        Lang::TypeScript,
        Lang::Tsx,
    ] {
        assert!(language(l).is_some(), "{l:?}");
    }
    assert!(language(Lang::Cpp).is_none());
    assert!(language(Lang::Other).is_none());
}

#[test]
fn c_symbols() {
    let src = "struct point { int x; };\nunion u { int a; };\nenum color { RED };\n\
               typedef unsigned long ulong_t;\nint add(int a, int b) { return a + b; }\n\
               static char *dup(const char *s) { return 0; }\n\
               int **pp(void) { return 0; }\nint declared_only(int);\n";
    assert_eq!(
        names(Lang::C, src),
        sorted(&["point", "u", "color", "ulong_t", "add", "dup", "pp"])
    );
}

#[test]
fn rust_symbols() {
    let src = "struct S; enum E { A } union U { a: u8 } trait T { fn m(&self); }\n\
               type Alias = u8;\nfn free() {}\nimpl S { fn method(&self) {} }\n";
    // `m` is a signature without a body, not a function_item.
    assert_eq!(
        names(Lang::Rust, src),
        sorted(&["S", "E", "U", "T", "Alias", "free", "method"])
    );
}

#[test]
fn python_symbols() {
    let src = "def f():\n    pass\nclass C:\n    def m(self):\n        pass\n";
    assert_eq!(names(Lang::Python, src), sorted(&["f", "C", "m"]));
}

#[test]
fn javascript_symbols() {
    let src = "function f() {}\nfunction* g() {}\nclass K { m() {} }\n\
               const arrow = () => 1;\nconst fe = function () {};\nconst plain = 3;\n";
    assert_eq!(
        names(Lang::JavaScript, src),
        sorted(&["f", "g", "K", "m", "arrow", "fe"])
    );
}

const TS: &str = "interface I { x: number }\nenum E { A }\ntype Alias = string;\n\
                  abstract class AC { abstract q(): void; }\nclass K { m(): void {} }\n\
                  function f(a: number): number { return a; }\nconst arrow = (): void => {};\n";

#[test]
fn typescript_symbols() {
    assert_eq!(
        names(Lang::TypeScript, TS),
        sorted(&["I", "E", "Alias", "AC", "K", "m", "f", "arrow"])
    );
}

#[test]
fn tsx_symbols() {
    let src = format!("{TS}const el = <div>hi</div>;\nfunction Comp() {{ return <b/>; }}\n");
    assert_eq!(
        names(Lang::Tsx, &src),
        sorted(&["I", "E", "Alias", "AC", "K", "m", "f", "arrow", "Comp"])
    );
}

#[test]
fn syntax_error_keeps_the_symbols_that_parsed() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let src =
        b"int good(int a) { return a; }\nint broken( { ;;; \nint also_good(void) { return 0; }\n";
    let (out, n) = parse_file_symbols(&mut ctx, Lang::C, src);
    assert!(out.error_nodes);
    assert!(n.contains(&"good".to_string()), "{n:?}");
    assert!(out.symbols >= 1);
}

#[test]
fn non_utf8_input_is_accepted() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let mut src = b"/* \xff\xfe\x80 */\nint ok(void) { return 0; }\n".to_vec();
    src.extend_from_slice(b"char *s = \"\xc3\x28\";\n");
    let (out, n) = parse_file_symbols(&mut ctx, Lang::C, &src);
    assert!(out.parsed);
    assert!(n.contains(&"ok".to_string()), "{n:?}");
}

#[test]
fn empty_file_has_no_symbols_and_no_errors() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for l in [
        Lang::C,
        Lang::Rust,
        Lang::Python,
        Lang::JavaScript,
        Lang::TypeScript,
        Lang::Tsx,
    ] {
        let out = parse_file(&mut ctx, l, b"");
        assert!(out.parsed && !out.error_nodes && out.symbols == 0 && out.bytes == 0);
    }
}

#[test]
fn unsupported_language_is_not_parsed() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let out = parse_file(&mut ctx, Lang::Cpp, b"int main() {}");
    assert!(!out.parsed);
    assert_eq!(out.symbols, 0);
}

#[test]
fn one_context_serves_many_files_and_languages() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let a = parse_file(&mut ctx, Lang::Rust, b"fn a() {}");
    let b = parse_file(&mut ctx, Lang::Python, b"def b(): pass\n");
    let c = parse_file(&mut ctx, Lang::Rust, b"fn c() {} fn d() {}");
    let again = parse_file(&mut ctx, Lang::Rust, b"fn a() {}");
    assert_eq!((a.symbols, b.symbols, c.symbols), (1, 1, 2));
    assert_eq!(a, again);
}

#[test]
fn zero_timeout_abandons_the_parse_and_the_context_recovers() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.timeout = Duration::ZERO;
    let big = "fn f() {}\n".repeat(50_000);
    let out = parse_file(&mut ctx, Lang::Rust, big.as_bytes());
    assert!(out.timed_out, "{out:?}");
    assert_eq!(out.symbols, 0);
    ctx.timeout = Duration::from_secs(30);
    let ok = parse_file(&mut ctx, Lang::Rust, b"fn a() {}");
    assert!(!ok.timed_out);
    assert_eq!(ok.symbols, 1);
}

fn tree(files: &[(&str, &[u8])]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (rel, bytes) in files {
        let p: PathBuf = dir.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }
    dir
}

fn listing(dir: &tempfile::TempDir) -> Vec<FileEntry> {
    walk(&WalkOptions::new(dir.path())).files
}

#[test]
fn parse_all_counts_and_is_independent_of_thread_count() {
    let dir = tree(&[
        ("a.c", b"int a(void) { return 0; }\n"),
        ("b.rs", b"fn b() {}\nstruct S;\n"),
        ("c.py", b"def c(): pass\n"),
        ("d.cpp", b"int d() { return 0; }\n"),
        ("notes.txt", b"text"),
        ("bad.c", b"int ok(void) { return 0; }\nint bad( {{{ ;\n"),
        ("sub/e.ts", b"export function e(): void {}\n"),
    ]);
    let files = listing(&dir);
    let q = Queries::new().unwrap();
    let one = parse_all(&files, dir.path(), 1, &q).unwrap();
    let many = parse_all(&files, dir.path(), 4, &q).unwrap();
    assert_eq!(one.threads, 1);
    assert_eq!(many.threads, 4);
    for s in [&one, &many] {
        assert_eq!(s.files_parsed, 5);
        assert_eq!(s.files_skipped, 2); // d.cpp, notes.txt
        assert_eq!(s.files_with_errors, 1);
        assert!(s.symbols >= 5, "{}", s.symbols);
        assert_eq!(s.read_errors + s.timeouts, 0);
        assert_eq!(s.per_lang["C"].files_parsed, 2);
    }
    assert_eq!(one.symbols, many.symbols);
    assert_eq!(one.bytes, many.bytes);
    assert_eq!(one.per_lang, many.per_lang);
}

#[test]
fn parse_all_on_empty_and_unsupported_only_folders() {
    let q = Queries::new().unwrap();
    let empty = tree(&[]);
    let s = parse_all(&listing(&empty), empty.path(), 2, &q).unwrap();
    assert_eq!((s.files_parsed, s.files_skipped, s.symbols), (0, 0, 0));
    let other = tree(&[("x.txt", b"hi"), ("y.md", b"# hi"), ("z.cpp", b"int z;")]);
    let s = parse_all(&listing(&other), other.path(), 2, &q).unwrap();
    assert_eq!((s.files_parsed, s.files_skipped), (0, 3));
    assert!(s.per_lang.is_empty());
}

#[test]
fn parse_all_counts_unreadable_files_without_failing() {
    let dir = tree(&[("a.c", b"int a(void) { return 0; }\n")]);
    let files = listing(&dir);
    fs::remove_file(dir.path().join("a.c")).unwrap();
    let q = Queries::new().unwrap();
    let s = parse_all(&files, dir.path(), 1, &q).unwrap();
    assert_eq!((s.files_parsed, s.read_errors), (0, 1));
}

/// Issue #30: on deeply nested input the symbol query, not the parse, took
/// the time (about 25 s for 200 KB) and `timed_out` stayed false.
#[test]
fn deep_nesting_honours_the_per_file_limit() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.timeout = Duration::from_millis(300);
    // This test is about the time limit, so lift the nesting cap (#38).
    ctx.max_nesting = usize::MAX;
    let cases: [(Lang, String); 3] = [
        (Lang::JavaScript, "(".repeat(200_000)),
        (Lang::C, "int f(){".repeat(25_000)),
        (Lang::Rust, "fn f(){".repeat(30_000)),
    ];
    for (lang, src) in &cases {
        let started = std::time::Instant::now();
        let out = parse_file(&mut ctx, *lang, src.as_bytes());
        let took = started.elapsed();
        assert!(
            took < Duration::from_secs(5),
            "{lang:?} took {took:?}, the limit was 300 ms"
        );
        // Either abandoned at the limit or finished: never silently slow.
        if out.timed_out {
            assert_eq!(out.symbols, 0, "{lang:?}");
        }
    }
    // The pathological JS case must actually be caught by the limit.
    let out = parse_file(&mut ctx, Lang::JavaScript, "(".repeat(200_000).as_bytes());
    assert!(out.timed_out && out.parsed);
    // The context is reusable afterwards.
    ctx.timeout = Duration::from_secs(5);
    let out = parse_file(&mut ctx, Lang::C, b"int f(void){return 0;}");
    assert!(out.parsed && !out.timed_out && out.symbols == 1);
}

#[test]
fn thread_count_above_the_cap_is_rejected() {
    use atlas_parse::{MAX_THREADS, default_threads, resolve_threads};
    assert_eq!(resolve_threads(0), Ok(default_threads()));
    assert_eq!(resolve_threads(1), Ok(1));
    assert_eq!(resolve_threads(MAX_THREADS), Ok(MAX_THREADS));
    let err = resolve_threads(MAX_THREADS + 1).unwrap_err();
    assert!(err.contains("maximum"), "{err}");
    assert!(resolve_threads(99_999_999).is_err());
    // parse_all rejects before building any pool.
    let q = Queries::new().unwrap();
    assert!(parse_all(&[], std::path::Path::new("."), 99_999_999, &q).is_err());
}

/// Issue #38: `{a:` repeated 70,000 times overflowed the stack inside
/// tree-sitter's `stack_node_release` and aborted the process.
fn hostile_inputs() -> Vec<(Lang, &'static str, String)> {
    let n = MAX_NESTING * 20;
    vec![
        (Lang::JavaScript, "a.js", "{a:".repeat(n * 4)),
        (Lang::TypeScript, "a.ts", "{a:".repeat(n * 4)),
        (Lang::JavaScript, "b.js", "(".repeat(n)),
        (Lang::JavaScript, "c.js", "[".repeat(n)),
        (Lang::JavaScript, "d.js", "function f(){".repeat(n)),
        (Lang::C, "a.c", "int f(){".repeat(n)),
        (Lang::C, "b.c", "(".repeat(n)),
        (Lang::Rust, "a.rs", "fn f(){".repeat(n)),
        (Lang::Rust, "b.rs", "[".repeat(n)),
        (Lang::Python, "a.py", "x=(".repeat(n)),
        (Lang::Python, "b.py", "[{".repeat(n)),
    ]
}

#[test]
fn nesting_past_the_cap_is_reported_not_fatal() {
    let q = Queries::new().unwrap();
    // A 2 MiB stack, like a rayon worker used to have.
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            let mut ctx = ThreadCtx::new(&q);
            for (lang, name, src) in hostile_inputs() {
                let out = parse_file(&mut ctx, lang, src.as_bytes());
                assert!(
                    out.too_deep && !out.parsed && !out.timed_out,
                    "{name}: {out:?}"
                );
                assert_eq!(out.symbols, 0, "{name}");
            }
            // Just under the cap still parses, and the context stays usable.
            let ok = format!("{}{}", "(".repeat(MAX_NESTING), ")".repeat(MAX_NESTING));
            let out = parse_file(&mut ctx, Lang::JavaScript, ok.as_bytes());
            assert!(out.parsed && !out.too_deep, "{out:?}");
            // The worst shape found, at the cap, on the small stack.
            let at_cap = "{a:".repeat(MAX_NESTING);
            let out = parse_file(&mut ctx, Lang::JavaScript, at_cap.as_bytes());
            assert!(out.parsed && !out.too_deep, "{out:?}");
            let out = parse_file(&mut ctx, Lang::C, b"int f(void){return 0;}");
            assert!(out.parsed && out.symbols == 1);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn max_nesting_counts_depth() {
    use atlas_parse::max_nesting;
    assert_eq!(max_nesting(b""), 0);
    assert_eq!(max_nesting(b"a(b[c{d}]e)f"), 3);
    assert_eq!(max_nesting(b"()()()"), 1);
    assert_eq!(max_nesting(b"))))(("), 2);
}

#[test]
fn parse_all_survives_hostile_files_and_parses_the_rest() {
    let mut files: Vec<(String, Vec<u8>)> = hostile_inputs()
        .into_iter()
        .map(|(_, name, src)| (format!("bad_{name}"), src.into_bytes()))
        .collect();
    files.push(("ok.js".into(), b"function good() {}\n".to_vec()));
    files.push(("ok.c".into(), b"int good(void) { return 0; }\n".to_vec()));
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    let dir = tree(&refs);
    let listing = listing(&dir);
    let q = Queries::new().unwrap();
    for threads in [1, 2] {
        let s = parse_all(&listing, dir.path(), threads, &q).unwrap();
        assert_eq!(s.files_parsed, 2, "{s:?}");
        assert_eq!(s.symbols, 2, "{s:?}");
        assert_eq!(s.parse_failures, hostile_inputs().len() as u64, "{s:?}");
        assert_eq!(s.timeouts, 0);
    }
}
