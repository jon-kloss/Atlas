//! Inert pack tests against the loader, the shipped grammars and Atlas's
//! actual symbol captures. No JavaScript or project config is run.

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use atlas_adapt::{RouteSource, builtins, nextjs};
use atlas_core::{EntryKind, Lang, SymbolKind};
use atlas_parse::{Queries, ThreadCtx, extract_file};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/nextjs");

fn evidence(files: &[(&str, &[u8])]) -> Vec<String> {
    static QUERIES: LazyLock<Queries> = LazyLock::new(|| Queries::new().unwrap());
    let mut ctx = ThreadCtx::new(&QUERIES);
    let paths: Vec<_> = files.iter().map(|&(path, _)| path).collect();
    let routes = nextjs::files(&paths);
    let mut result = Vec::new();
    for &(file, source) in files {
        let Some(route) = routes.get(file) else {
            continue;
        };
        let lang = Lang::from_path(Path::new(file));
        let parsed = extract_file(&mut ctx, lang, source);
        let input = RouteSource {
            lang,
            bytes: source,
            unit_path: file.as_bytes(),
            unit_name: None,
            manifest_kind: Some("package.json"),
            imports: &parsed.refs.imports,
        };
        for (entry, kind) in route.bind(builtins(), &input) {
            let name = entry.handler;
            let symbol = parsed
                .symbols
                .iter()
                .find(|s| {
                    s.kind == SymbolKind::Function
                        && s.name == name
                        && s.parent.is_none()
                        && s.start_line == entry.handler_line
                })
                .expect("the handler must be an actual indexed function");
            let start = entry.start_line;
            let end = entry.end_line;
            let reason = match kind {
                EntryKind::HttpRouteExportedMethod => "method export",
                EntryKind::HttpRouteInferredMethod => "page convention",
                EntryKind::HttpRoute => panic!("missing method provenance"),
            };
            result.push(format!(
                "{file}:{start}-{end} {name}@{} -> {} {} ({reason})",
                symbol.start_line, entry.method, entry.path
            ));
        }
    }
    result.sort();
    result
}

fn read_files(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            read_files(root, &path, out);
        } else {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            out.push((name.replace('\\', "/"), fs::read(path).unwrap()));
        }
    }
}

#[test]
fn only_supported_exports_have_evidence() {
    let dir = Path::new(FIXTURE);
    let mut data = Vec::new();
    read_files(dir, dir, &mut data);
    let mut files: Vec<_> = data
        .iter()
        .map(|(name, source)| (name.as_str(), source.as_slice()))
        .collect();
    let expected = include_str!("fixtures/nextjs.expected.txt").trim_end();
    assert_eq!(evidence(&files).join("\n"), expected);
    files.reverse();
    assert_eq!(evidence(&files).join("\n"), expected);
}

#[test]
fn edited_exports_have_only_the_new_evidence() {
    let path = "src/app/api/[...parts]/route.js";
    let before = b"export function POST() {}";
    let after = b"\nexport const\n  PUT = () => {};";
    assert_eq!(
        evidence(&[(path, before)]),
        ["src/app/api/[...parts]/route.js:1-1 POST@1 -> POST /api/[...parts] (method export)"]
    );
    assert_eq!(
        evidence(&[(path, after)]),
        ["src/app/api/[...parts]/route.js:2-3 PUT@3 -> PUT /api/[...parts] (method export)"]
    );
    assert!(evidence(&[(path, b"function PUT() {}")]).is_empty());
    assert!(evidence(&[("src/app/api/[...parts]/helper.js", after)]).is_empty());
}

#[test]
fn default_is_never_a_named_method() {
    let file = "app/route.ts";
    for source in [
        "export default function GET() {}",
        "export function GET() {} export function GET() {}",
        "export { GET } from './other'",
        "export const POST = buildHandler()",
        "namespace Nested { export function GET() {} }",
        "export function GET() {} GET = other;",
        "export function GET(",
    ] {
        assert!(
            evidence(&[(file, source.as_bytes())]).is_empty(),
            "{source}"
        );
    }
    assert_eq!(
        evidence(&[("src/pages/[[...slug]].tsx", b"export default () => null")]),
        ["src/pages/[[...slug]].tsx:1-1 default@1 -> GET /[[...slug]] (page convention)"]
    );
}

#[test]
fn ambiguous_or_shadowed_paths_are_not_bound() {
    let paths = [
        "app/(shop)/[id]/route.ts",
        "app/(other)/[slug]/page.tsx",
        "app/[[broken]/page.js",
        "app/[...all]/tail/route.ts",
        "app/[id]/[id]/route.ts",
        "app/@slot/page.tsx",
        "app/(.)photo/page.tsx",
        "src/app/ignored/page.tsx",
        "pages/index.js",
        "pages/ignored.d.ts",
        "src/pages/shadowed.tsx",
    ];
    let routes = nextjs::files(&paths);
    assert_eq!(routes.len(), 1);
    assert_eq!(routes["pages/index.js"].path, "/");
}

#[test]
fn intact_method_survives_an_unrelated_syntax_error() {
    let src = b"export function HEAD() {}\nconst broken = ;";
    assert_eq!(
        evidence(&[("app/ping/route.ts", src)]),
        ["app/ping/route.ts:1-1 HEAD@1 -> HEAD /ping (method export)"]
    );
}

#[test]
fn a_write_to_an_export_invalidates_the_original_handler() {
    for write in [
        "[GET] = [replacement];",
        "({ GET } = replacement);",
        "({ other: [GET = backup] } = replacement);",
        "for (GET of others) {}",
        "for ({ GET } in others) {}",
        "(GET) = replacement;",
        "GET++;",
    ] {
        let source = format!("export function GET() {{}}\n{write}\nexport function POST() {{}}");
        assert_eq!(
            evidence(&[("app/route.js", source.as_bytes())]),
            ["app/route.js:3-3 POST@3 -> POST / (method export)"],
            "{write}"
        );
    }
}

#[test]
fn optional_catch_all_claims_parent_and_tail() {
    for sibling in ["app/shop/page.tsx", "app/shop/[...rest]/route.ts"] {
        let optional = "app/shop/[[...items]]/page.tsx";
        assert!(nextjs::files(&[optional, sibling]).is_empty());
        assert_eq!(nextjs::files(&[sibling]).len(), 1);
        assert_eq!(nextjs::files(&[optional]).len(), 1);
    }
    assert!(nextjs::files(&["pages/index.tsx", "pages/[[...all]].tsx"]).is_empty());
}
