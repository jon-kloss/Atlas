use atlas_adapt::{Route, RouteSource, builtins, routes};
use atlas_core::Lang;

fn inspect(source: &str) -> Vec<Route> {
    routes(
        builtins(),
        RouteSource {
            lang: Lang::TypeScript,
            bytes: source.as_bytes(),
            unit_path: b"src/orders.ts",
            unit_name: Some("orders"),
            manifest_kind: Some("package.json"),
            imports: &[],
        },
    )
}

#[test]
fn factory_alias_and_multiline_site() {
    let source = "import make from 'express';\nconst api = make();\nfunction save() {}\napi.post(\n  '/orders',\n  save\n);";
    assert_eq!(
        inspect(source),
        [Route {
            method: "POST".into(),
            path: "/orders".into(),
            handler: "save".into(),
            handler_line: 3,
            start_line: 4,
            end_line: 7,
        }]
    );
    for (from, to) in [
        ("import make", "import type make"),
        ("express", "other"),
        ("make()", "fake()"),
        ("const api", "let api"),
        ("api.post", "other.post"),
        ("api.post", "api.use"),
        ("api.post", "save = replacement; api.post"),
        (
            "api.post",
            "function nested(api) { api.post('/orders', save); } other.post",
        ),
        ("'/orders'", "dynamic"),
        ("'/orders'", "other, '/orders'"),
        ("'/orders'", "'/orders', middleware"),
        ("save\n", "save, other\n"),
        ("save\n", "missing\n"),
        ("save\n", "controller.save\n"),
        ("save\n", "() => save()\n"),
        ("'/orders'", "'/ord\\x65rs'"),
    ] {
        let negative = source.replace(from, to);
        assert!(inspect(&negative).is_empty(), "{negative}");
    }
}
