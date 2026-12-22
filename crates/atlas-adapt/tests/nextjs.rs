//! Inert pack tests against the loader, the shipped grammars and Atlas's
//! actual symbol captures. No JavaScript or project config is run.

#[path = "../src/routes/nextjs.rs"]
mod nextjs;

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use atlas_adapt::{Declaration, load};
use atlas_core::{Lang, SymbolKind};
use atlas_parse::lang::language;
use atlas_parse::{Queries, ThreadCtx, extract_file};
use nextjs::Method;
use tree_sitter::Parser;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/nextjs");

fn evidence(files: &[(&str, &[u8])]) -> Vec<String> {
    static PACKS: LazyLock<atlas_adapt::Catalogue> = LazyLock::new(|| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("builtins");
        let catalogue = load(Some(&dir), None);
        assert_eq!(catalogue.diagnostics, []);
        catalogue
    });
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
        let pack = PACKS
            .adapters
            .iter()
            .find(|a| a.name == "nextjs" && a.detects(lang, "next"))
            .unwrap();
        let [rule] = &pack.rules[..] else {
            panic!("one query per Next.js grammar");
        };
        assert_eq!(rule.declaration, Declaration::HttpRoute);
        let mut parser = Parser::new();
        parser.set_language(&language(lang).unwrap()).unwrap();
        let tree = parser.parse(source, None).unwrap();
        let parsed = extract_file(&mut ctx, lang, source);
        for export in route.exports(&rule.query, tree.root_node(), source) {
            let name = export.handler;
            let symbol = parsed
                .symbols
                .iter()
                .find(|s| {
                    s.kind == SymbolKind::Function
                        && s.name == name
                        && s.parent.is_none()
                        && s.bytes.0 as usize == export.definition.start_byte()
                        && s.bytes.1 as usize == export.definition.end_byte()
                })
                .expect("the handler must be an actual indexed function");
            let start = export.statement.start_position().row + 1;
            let end = export.statement.end_position().row + 1;
            let (verb, reason) = match export.method {
                Method::Export(m) => (m, "method export"),
                Method::PageGet => ("GET", "page convention"),
            };
            result.push(format!(
                "{file}:{start}-{end} {name}@{} -> {verb} {} ({reason})",
                symbol.start_line, route.path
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
        "export function GET(",
    ] {
        assert!(evidence(&[(file, source.as_bytes())]).is_empty(), "{source}");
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
