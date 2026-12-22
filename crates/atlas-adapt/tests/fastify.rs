//! Exercise the installed packs through the same entry point as the index.
use std::sync::LazyLock;

use atlas_adapt::{Catalogue, Route, RouteSource, builtins, load, routes};
use atlas_core::Lang;
use atlas_parse::{Queries, ThreadCtx, extract_file};

fn find(lang: Lang, source: &str) -> Vec<Route> {
    inspect(builtins(), lang, source)
}

fn inspect(catalogue: &Catalogue, lang: Lang, source: &str) -> Vec<Route> {
    static QUERIES: LazyLock<Queries> = LazyLock::new(|| Queries::new().unwrap());
    let mut context = ThreadCtx::new(&QUERIES);
    context.refs = true;
    let bytes = source.as_bytes();
    let parsed = extract_file(&mut context, lang, bytes);
    routes(
        catalogue,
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
fn only_enabled_builtins_get_the_fastify_binder() {
    let source = "import make from 'fastify'; const app = make(); function h() {} app.get('/x', h)";
    let lang = Lang::TypeScript;
    assert_eq!(find(lang, source).len(), 1);
    assert!(inspect(&Catalogue::default(), lang, source).is_empty());

    let repo = tempfile::tempdir().unwrap();
    let dir = repo.path().join(".atlas/adapters");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("fastify.toml"),
        r#"
[adapter]
name = "fastify"
language = "typescript"
detect = { import = "fastify" }
[[entry_point]]
kind = "http_route"
query = "custom.scm"
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("custom.scm"),
        r#"
(program
  (lexical_declaration (variable_declarator
    value: (call_expression function: (identifier) @target)))
  (expression_statement (call_expression
    function: (member_expression object: (identifier) @name property: (property_identifier) @method)
    arguments: (arguments (string) @path (identifier) @handler))))
"#,
    )
    .unwrap();
    let project = load(None, Some(repo.path()));
    assert!(project.diagnostics.is_empty());
    let found = inspect(&project, lang, source);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, "/x");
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

#[test]
fn mounted_roots_honor_slash_options_and_inherited_replacements() {
    let source = r#"import make from 'fastify'
const api = make()
function serve() {}
api.register(async child => {
  child.get('/', { prefixTrailingSlash: 'no-slash' }, serve)
  child.route({ method: 'PUT', url: '/', handler: serve, prefixTrailingSlash: 'slash' })
}, { prefix: '/api' })
"#;
    for lang in [Lang::TypeScript, Lang::JavaScript] {
        let entries = find(lang, source);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "/api");
        assert_eq!(entries[1].path, "/api/");
        let uncertain = source
            .replace("'no-slash'", "mode")
            .replace("'slash'", "mode");
        assert!(find(lang, &uncertain).is_empty());
        let patched = source.replace(
            "api.register",
            "api.get = fake\napi.route = fake\napi.register",
        );
        assert!(find(lang, &patched).is_empty());
    }
}
