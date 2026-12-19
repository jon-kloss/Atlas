//! C declarations, call sites and includes through the parse cache (#695).

use std::path::Path;

use atlas_core::RefKind::{Call, TypeUse};
use atlas_core::SymbolKind::{Constant, Enum, Function, Struct, Type};
use atlas_core::{ImportForm, Lang, RefKind, SymbolKind};
use atlas_parse::{
    CacheKey, FileParse, MemoryCache, ParseCache, ParseProblem, Queries, ThreadCtx, extract_file,
};
use atlas_walk::{ManifestKind, WalkOptions, discover_units, scan::hash_and_scan, units, walk};

fn parse(q: &Queries, src: &[u8]) -> FileParse {
    let mut ctx = ThreadCtx::new(q);
    ctx.refs = true;
    let fp = extract_file(&mut ctx, Lang::C, src);
    assert!(fp.outcome.parsed && !fp.outcome.timed_out);
    fp
}

fn symbols(fp: &FileParse) -> Vec<(&str, SymbolKind, bool)> {
    fp.symbols
        .iter()
        .map(|s| (s.qualified.as_str(), s.kind, s.exported))
        .collect()
}

type Site<'a> = (RefKind, &'a str, &'a str, Option<u32>, u32, u32);

fn sites(fp: &FileParse) -> Vec<Site<'_>> {
    fp.refs
        .refs
        .iter()
        .map(|r| {
            (
                r.kind,
                r.name.as_str(),
                r.qualifier.as_str(),
                r.scope,
                r.line,
                r.col,
            )
        })
        .collect()
}

fn slice(src: &[u8], range: (u32, u32)) -> &str {
    std::str::from_utf8(&src[range.0 as usize..range.1 as usize]).unwrap()
}

/// Compare the whole decoded record too, including spans, line counts and ordinals.
fn cached(q: &Queries, cache: &MemoryCache, path: &Path, hit: bool) -> FileParse {
    let src = std::fs::read(path).unwrap();
    let lang = Lang::from_path(path);
    assert_eq!(lang, Lang::C);
    let key = CacheKey {
        content_hash: hash_and_scan(path).unwrap().0,
        lang,
        fingerprint: q.fingerprint_with_refs(lang),
    };
    let cold = parse(q, &src);
    assert_eq!(cold.problem, None);
    assert!(!cold.outcome.error_nodes);
    assert_eq!(cache.get(&key).is_some(), hit);
    if !hit {
        cache.put(&key, &cold);
    }
    let warm = cache.get(&key).unwrap();
    assert_eq!(cold, warm);
    warm
}

fn include(fp: &FileParse, path: &str, line: u32) {
    let imports = &fp.refs.imports;
    assert_eq!(imports.len(), 1);
    let i = &imports[0];
    assert_eq!(i.module, path);
    assert_eq!(i.form, ImportForm::Glob);
    assert_eq!((i.line, i.scope), (line, None));
}

#[test]
fn header_and_two_translation_units_survive_reload_and_edit() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/c");
    let files = walk(&WalkOptions::new(&root)).files;
    let units = discover_units(&files, "fixture", &units::disk_reader(&root));
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].manifest, ManifestKind::CMake);
    assert_eq!(units[0].name, "Callbacks");

    let q = Queries::new().unwrap();
    let cache = MemoryCache::new();
    let header = cached(&q, &cache, &root.join("ops.h"), false);
    include(&header, "<stddef.h>", 3);
    assert_eq!(
        symbols(&header),
        [
            ("Callback", Type, false),
            ("Ops", Struct, false),
            ("apply", Function, true),
        ]
    );
    assert_eq!(
        sites(&header),
        [
            (TypeUse, "Callback", "", Some(1), 5, 13),
            (TypeUse, "Callback", "", Some(2), 6, 10),
        ]
    );
    let proto = &header.symbols[2];
    assert_eq!(proto.sig, proto.bytes);
    assert_eq!(
        slice(include_bytes!("fixtures/c/ops.h"), proto.sig),
        "int apply(Callback cb, int x);"
    );

    let apply = cached(&q, &cache, &root.join("apply.c"), false);
    include(&apply, "\"ops.h\"", 1);
    assert_eq!(
        symbols(&apply),
        [("helper", Function, false), ("apply", Function, true)]
    );
    assert_eq!(
        sites(&apply),
        [
            (TypeUse, "Callback", "", Some(1), 3, 10),
            (Call, "cb", "*", Some(1), 4, 13),
            (Call, "helper", "", Some(1), 4, 17),
        ]
    );
    let def = &apply.symbols[1];
    assert_eq!((def.start_line, def.end_line), (3, 5));
    assert_eq!(
        slice(include_bytes!("fixtures/c/apply.c"), def.sig),
        "int apply(Callback cb, int x)"
    );

    let invoke = cached(&q, &cache, &root.join("invoke.c"), false);
    include(&invoke, "\"ops.h\"", 1);
    assert_eq!(
        symbols(&invoke),
        [("helper", Function, false), ("invoke", Function, true)]
    );
    assert_eq!(invoke.refs.mentions, ["helper"]);
    assert_eq!(
        sites(&invoke),
        [
            (TypeUse, "Ops", "", Some(1), 3, 18),
            (Call, "apply", "", Some(1), 5, 11),
            (Call, "run", "ops", Some(1), 6, 15),
            (Call, "fp", "", Some(1), 7, 10),
        ]
    );

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("apply.c");
    let src = include_str!("fixtures/c/apply.c");
    std::fs::write(
        &path,
        src.replace("helper", "bump")
            .replace("    return", "\n  return"),
    )
    .unwrap();
    let edit = cached(&q, &cache, &path, false);
    assert_eq!(
        symbols(&edit),
        [("bump", Function, false), ("apply", Function, true)]
    );
    assert_eq!(
        sites(&edit),
        [
            (TypeUse, "Callback", "", Some(1), 3, 10),
            (Call, "cb", "*", Some(1), 5, 11),
            (Call, "bump", "", Some(1), 5, 15),
        ]
    );
    std::fs::write(&path, src).unwrap();
    assert_eq!(cached(&q, &cache, &path, true), apply);
}

#[test]
fn guards_keep_both_branches_and_no_preprocessor_calls() {
    let src = br#"#include HEADER(foo)
#if ENABLED(FAST)
static int choose(void) { return fast(); }
#else
static int choose(void) { return slow(); }
#endif
"#;
    let fp = parse(&Queries::new().unwrap(), src);
    assert_eq!(fp.problem, None);
    assert!(fp.refs.imports.is_empty());
    assert_eq!(symbols(&fp), [("choose", Function, false); 2]);
    assert_eq!((fp.symbols[0].ordinal, fp.symbols[1].ordinal), (0, 1));
    assert_eq!(
        sites(&fp),
        [
            (Call, "fast", "", Some(0), 3, 33),
            (Call, "slow", "", Some(1), 5, 33),
        ]
    );
}

#[test]
fn lists_tags_and_pointer_declarators_are_distinct() {
    let src = b"struct Item;\nenum Mode { ON, OFF };\nstatic int a(void), b(void);\n\
                int (*callback)(int);\nconst int limit = 2;\nchar **names(void);\n\
                int (*factory(void))(int) { return callback; }\n";
    let fp = parse(&Queries::new().unwrap(), src);
    assert_eq!(fp.problem, None);
    assert_eq!(
        symbols(&fp),
        [
            ("Item", Struct, false),
            ("Mode", Enum, false),
            ("Mode.ON", Constant, false),
            ("Mode.OFF", Constant, false),
            ("a", Function, false),
            ("b", Function, false),
            ("limit", Constant, true),
            ("names", Function, true),
            ("factory", Function, true),
        ]
    );
    assert_eq!(fp.symbols[2].parent, Some(1));
    assert_eq!(slice(src, fp.symbols[4].bytes), "a(void)");
    assert_eq!(slice(src, fp.symbols[5].bytes), "b(void)");
    assert!(sites(&fp).is_empty());
}

#[test]
fn syntax_error_keeps_the_good_function_and_its_call() {
    let src = b"int good(void) { return ok(); }\nint broken( {\n";
    let fp = parse(&Queries::new().unwrap(), src);
    assert!(fp.outcome.error_nodes);
    assert!(matches!(
        fp.problem,
        Some(ParseProblem::SyntaxErrors {
            first_line: 2,
            count: 1..
        })
    ));
    assert_eq!(fp.symbols[0].name, "good");
    assert_eq!(slice(src, fp.symbols[0].sig), "int good(void)");
    assert_eq!(sites(&fp), [(Call, "ok", "", Some(0), 1, 24)]);
    let mut bytes = Vec::new();
    fp.encode(&mut bytes);
    assert_eq!(FileParse::decode(&bytes), Some(fp));
}
