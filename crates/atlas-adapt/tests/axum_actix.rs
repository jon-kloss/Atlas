use std::path::Path;

use atlas_adapt::{Catalogue, Origin, Route, RouteSource, builtins, load, routes};
use atlas_core::Lang;

const AXUM: &str = r#"use axum::{Router, routing::get};
async fn show() {}
fn app() -> Router {
    Router::new().route(
        "/show",
        get(show),
    )
}"#;
const ACTIX: &str = r#"use actix_web::{App, get};
#[get("/show")]
async fn show() {}
fn app() { App::new().service(show); }"#;

fn inspect(catalogue: &Catalogue, src: &str) -> Vec<Route> {
    routes(
        catalogue,
        RouteSource {
            lang: Lang::Rust,
            bytes: src.as_bytes(),
            unit_path: b"src/lib.rs",
            unit_name: None,
            manifest_kind: None,
            imports: &[],
        },
    )
}

#[test]
fn enabled_builtin_required_for_each_framework() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("builtins");
    for (name, source) in [("axum", AXUM), ("actix", ACTIX)] {
        let mut catalog = load(Some(&root), None);
        assert!(catalog.diagnostics.is_empty());
        let i = catalog
            .adapters
            .iter()
            .position(|a| a.name == name)
            .unwrap();
        assert_eq!(inspect(&catalog, source).len(), 1);
        catalog.adapters[i].origin = Origin::Project;
        assert!(inspect(&catalog, source).is_empty());
        catalog.adapters.remove(i);
        assert!(inspect(&catalog, source).is_empty());
    }
}

#[test]
fn evidence_requires_intact_imports_and_definitions() {
    for (source, line, start, end) in [(AXUM, 2, 4, 7), (ACTIX, 3, 2, 2)] {
        let expected = [Route {
            method: "GET".into(),
            path: "/show".into(),
            handler: "show".into(),
            handler_line: line,
            start_line: start,
            end_line: end,
        }];
        let inspect_source = |s: &str| inspect(builtins(), s);
        assert_eq!(inspect_source(source), expected);
        assert_eq!(
            inspect_source(&format!("{source}\nfn broken() {{ app(); let x = ; }}")),
            expected
        );
        for damaged in [
            source.replace("show() {}", "show() { let x = ; }"),
            source.replace("show() {}", "show() {} fn show() {}"),
            source.replace("use ", "use fake::"),
            format!("use crate::fake as axum; use crate::fake as actix_web; {source}"),
            source.replace("\"/show\"", "path()"),
        ] {
            assert!(inspect_source(&damaged).is_empty(), "{damaged}");
        }
    }
}

#[test]
fn qualified_local_factory_never_loses_its_mount() {
    let source =
        format!("{AXUM}\nfn outer() -> Router {{ Router::new().nest(\"/v1\", self::app()) }}");
    let found = inspect(builtins(), &source);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, "/v1/show");
    assert!(inspect(builtins(), &source.replace("\"/v1\"", "prefix()")).is_empty());
}

#[test]
fn empty_factory_diamonds_do_not_expand_unrelated_paths() {
    let mut source =
        format!("{AXUM}\nfn f0() -> Router {{ Router::new().route(\"/x\", get(generated)) }}");
    for i in 1..=12 {
        let child = i - 1;
        source.push_str(&format!(
            "\nfn f{i}() -> Router {{ Router::new().nest(\"/a\", f{child}()).nest(\"/b\", f{child}()) }}"
        ));
    }
    assert_eq!(inspect(builtins(), &source), inspect(builtins(), AXUM));
}
