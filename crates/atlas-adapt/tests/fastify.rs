//! Exercise the installed packs through the same entry point as the index.
use std::sync::LazyLock;

use atlas_adapt::{Route, RouteSource, builtins, routes};
use atlas_core::Lang;
use atlas_parse::{Queries, ThreadCtx, extract_file};

fn find(lang: Lang, source: &str) -> Vec<Route> {
    static QUERIES: LazyLock<Queries> = LazyLock::new(|| Queries::new().unwrap());
    let mut context = ThreadCtx::new(&QUERIES);
    context.refs = true;
    let bytes = source.as_bytes();
    let parsed = extract_file(&mut context, lang, bytes);
    routes(
        builtins(),
        RouteSource {
            lang,
            bytes,
            unit_path: if lang == Lang::TypeScript {
                b"app.ts"
            } else {
                b"app.js"
            },
            unit_name: None,
            manifest_kind: None,
            imports: &parsed.refs.imports,
        },
    )
}

#[test]
fn js_and_ts_use_their_own_grammar_and_only_static_mounts() {
    let source = r#"import make from 'fastify'
const app = make({ logger: false })
function serve() {}
app.register(async outer => {
  outer.register(async (inner) => {
    inner.route({ url: '/one', handler: serve, method: 'PUT' })
  })
}, { prefix: '/api/' })
"#;
    for lang in [Lang::JavaScript, Lang::TypeScript] {
        assert_eq!(
            find(lang, source),
            [Route {
                method: "PUT".into(),
                path: "/api/one".into(),
                handler: "serve".into(),
                handler_line: 3,
                start_line: 6,
                end_line: 6,
            }]
        );
        for (from, to) in [
            ("'fastify'", "'./fastify'"),
            ("= make(", "= unrelated("),
            ("outer.register", "other.register"),
            ("app.register", "app['register'] = fake\napp.register"),
            (
                "outer.register",
                "outer . register = fake\n  outer.register",
            ),
            ("'/api/'", "dynamic"),
            ("(inner)", "(inner, serve)"),
            ("handler: serve", "preHandler: serve"),
            ("'PUT'", "'UNKNOWN'"),
            ("inner.route", "inner.request"),
        ] {
            assert!(find(lang, &source.replace(from, to)).is_empty(), "{to}");
        }
    }
}

#[test]
fn no_entry_when_the_registration_method_or_handler_is_replaced() {
    let source = r#"import make from 'fastify'
const app = make()
function serve() {}
app.get('/one', serve)
"#;
    assert_eq!(find(Lang::TypeScript, source).len(), 1);
    for assignment in [
        "app.get = fake",
        "app . get = fake",
        "app['get'] = fake",
        "app[key] = fake",
        "serve = choose()",
    ] {
        assert!(find(Lang::TypeScript, &format!("{source}{assignment}")).is_empty());
    }
}
