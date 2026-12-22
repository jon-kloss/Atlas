//! Inert sources only. Exercise the loader, Python captures and Django
//! binding without invoking Django or importing the fixture.
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;

use atlas_adapt::{Adapter, Declaration, Origin, load};
use atlas_core::Lang;
use atlas_parse::{ParseProblem, Queries, ThreadCtx, extract_file};

#[path = "../src/django.rs"]
mod django;
use django::{Module, Site, mounts};

const EXPECTED: &str = include_str!("fixtures/django/expected.txt");
const ROOT: &str = include_str!("fixtures/django/project/urls.py");
const LEAF: &str = include_str!("fixtures/django/shop/orders/urls.py");
const VIEWS: &str = include_str!("fixtures/django/shop/orders/views.py");

struct Fixture {
    adapter: Adapter,
    queries: Queries,
    files: BTreeMap<String, Module>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("django.toml"),
            include_str!("../builtins/django.toml"),
        )
        .unwrap();
        fs::write(
            dir.path().join("django.scm"),
            include_str!("../builtins/django.scm"),
        )
        .unwrap();
        let mut catalogue = load(Some(dir.path()), None);
        assert_eq!(catalogue.diagnostics, []);
        let mut f = Self {
            adapter: catalogue.adapters.pop().unwrap(),
            queries: Queries::new().unwrap(),
            files: BTreeMap::new(),
        };
        macro_rules! add {
            ($path:literal) => {
                f.put($path, include_str!(concat!("fixtures/django/", $path)))
            };
        }
        add!("project/settings.py");
        add!("project/urls.py");
        add!("shop/urls.py");
        add!("shop/orders/urls.py");
        add!("shop/orders/views.py");
        add!("audit/views.py");
        add!("dynamic/urls.py");
        f
    }

    fn put(&mut self, file: &str, source: &str) {
        assert_eq!(self.parse(file, source), None, "{file}");
    }

    fn parse(&mut self, file: &str, source: &str) -> Option<ParseProblem> {
        let mut ctx = ThreadCtx::new(&self.queries);
        ctx.refs = true;
        let bytes = source.as_bytes();
        let parsed = extract_file(&mut ctx, Lang::Python, bytes);
        self.files.remove(file);
        if let Some(module) = Module::read(&self.adapter, file, bytes, &parsed) {
            self.files.insert(file.to_owned(), module);
        }
        parsed.problem
    }

    fn evidence(&self) -> String {
        fn location(s: Site<'_>) -> String {
            format!("{}:{}-{}", s.file, s.start_line, s.end_line)
        }
        let mut out = String::new();
        for view in mounts(&self.files) {
            let via = view
                .via
                .into_iter()
                .map(location)
                .collect::<Vec<_>>()
                .join(" -> ");
            writeln!(
                out,
                "Entry {:?} {} at {}",
                view.method,
                view.path,
                location(view.declaration)
            )
            .unwrap();
            writeln!(out, "  via {via}").unwrap();
            writeln!(
                out,
                "  {:?} {} at {} -> {:?} {:?} -> Entry",
                view.kind,
                view.handler,
                location(view.definition),
                view.edge,
                view.confidence
            )
            .unwrap();
        }
        out
    }
}

#[test]
fn nested_converters_distinct_views_and_class_match_the_handwritten_list() {
    let mut f = Fixture::new();
    assert_eq!(f.evidence(), EXPECTED);
    f.put("project/urls.py", ROOT);
    assert_eq!(f.evidence(), EXPECTED);
}

#[test]
fn editing_mounts_and_removing_handlers_replaces_evidence() {
    let mut f = Fixture::new();
    let renamed = ROOT.replace("api/", "v2/");
    f.put("project/urls.py", &renamed);
    f.put("project/urls.py", &renamed);
    assert_eq!(f.evidence(), EXPECTED.replace("/api/", "/v2/"));

    f.put("project/urls.py", ROOT);
    f.put("shop/orders/urls.py", &LEAF.replace("orders/", "sales/"));
    assert_eq!(f.evidence(), EXPECTED.replace(">/orders/", ">/sales/"));
    let audit = &EXPECTED[EXPECTED.find("Entry None /audit").unwrap()..];
    f.files.remove("shop/orders/views.py");
    assert_eq!(f.evidence(), audit);
    f.put("shop/orders/views.py", VIEWS);
    f.put("shop/orders/urls.py", LEAF);
    assert_eq!(f.evidence(), EXPECTED);

    f.put(
        "shop/urls.py",
        "from django.urls import path\nurlpatterns = []",
    );
    assert_eq!(f.evidence(), audit);
    f.files.remove("project/settings.py");
    assert!(f.evidence().is_empty());
}

#[test]
fn skip_dynamic_construction_shadowing_and_unproven_targets() {
    let mut f = Fixture::new();
    let imports = "from django.urls import path, include\nfrom audit.views import detail\n";
    for snippet in [
        "urlpatterns = [path('x/', detail) for key in keys]",
        "urlpatterns = [*more, path('x/', detail)]",
        "urlpatterns = [path('x/', detail)] + extra",
        "urlpatterns = [path('x/', detail)]\nurlpatterns.clear()",
        "urlpatterns = [path('x/', detail)]\nurlpatterns = dynamic()",
        "urlpatterns = [wrapper(path('x/', detail))]",
        "urlpatterns = [path(f'{key}/', detail)]",
        "urlpatterns = [path('<int:bad name>/', detail)]",
        "urlpatterns = [path('x/', find_view())]",
        "urlpatterns = [path('x/', detail.as_view())]",
        "urlpatterns = [path('x/', include(dynamic))]",
        "urlpatterns = [path('x/', include('project.urls'))]",
        "urlpatterns = [path('x/', missing.detail)]",
        "path = decoy\nurlpatterns = [path('x/', detail)]",
        "detail = Factory()\nurlpatterns = [path('x/', detail)]",
        "from other import detail\nurlpatterns = [path('x/', detail)]",
        "from other import include\nurlpatterns = [path('x/', include('shop.urls'))]",
        "def path(x, y): pass\nurlpatterns = [path('x/', detail)]",
    ] {
        f.put("project/urls.py", &format!("{imports}{snippet}"));
        assert!(f.evidence().is_empty(), "{snippet}");
    }
    f.put("project/urls.py", &ROOT.replace("django.urls", "fake.urls"));
    assert!(f.evidence().is_empty());
    f.put("project/urls.py", ROOT);
    f.put("project/settings.py", "ROOT_URLCONF = choose_root()");
    assert!(f.evidence().is_empty());
}

#[test]
fn multiple_mounts_preserve_prefixes_but_a_cycle_does_not_expand() {
    let mut f = Fixture::new();
    f.put(
        "project/urls.py",
        r#"
from django.urls import path, include
urlpatterns = [
    path("a/", include("shop.urls")),
    path("b/", include("shop.urls")),
]
"#,
    );
    f.put(
        "shop/urls.py",
        r#"
from django.urls import path, include

def local(request):
    path = request.path
    return path

urlpatterns = [path("", local), path("loop/", include("project.urls"))]
"#,
    );
    let views = mounts(&f.files);
    assert_eq!(views.len(), 2);
    assert_eq!(views[0].path, "/a/");
    assert_eq!(views[1].path, "/b/");
    assert_eq!(views[0].definition, views[1].definition);
    assert_eq!(views[0].via[1].start_line, 4);
    assert_eq!(views[1].via[1].start_line, 5);
}

#[test]
fn require_the_imported_module_and_an_unchanged_attribute() {
    let mut f = Fixture::new();
    let qualified = ROOT
        .replace("from audit import views", "import audit.views")
        .replace("views.detail", "audit.views.detail");
    f.put("project/urls.py", &qualified);
    assert_eq!(f.evidence(), EXPECTED);
    let nested = &EXPECTED[..EXPECTED.find("Entry None /audit").unwrap()];
    f.put(
        "project/urls.py",
        &qualified.replace("import audit.views", "import audit.other"),
    );
    assert_eq!(f.evidence(), nested);
    for change in [
        "views.detail = replacement",
        "del views.detail",
        "del views",
        "del views.detail, other",
    ] {
        f.put(
            "project/urls.py",
            &ROOT.replace("urlpatterns", &format!("{change}\nurlpatterns")),
        );
        assert_eq!(
            f.evidence(),
            nested.replace("project/urls.py:5-5", "project/urls.py:6-6")
        );
    }
}

#[test]
fn keep_clean_declarations_when_an_unrelated_statement_is_broken() {
    let mut f = Fixture::new();
    assert!(matches!(
        f.parse("project/urls.py", &format!("{ROOT}\nbroken = ")),
        Some(ParseProblem::SyntaxErrors { .. })
    ));
    assert_eq!(f.evidence(), EXPECTED);
    let broken = ROOT.replace("views.detail,", "views.detail +,");
    assert!(matches!(
        f.parse("project/urls.py", &broken),
        Some(ParseProblem::SyntaxErrors { .. })
    ));
    assert!(!f.evidence().contains("/audit/"));
}

#[test]
fn expansion_charges_the_entire_path_for_each_leaf() {
    let mut f = Fixture::new();
    f.put(
        "project/urls.py",
        "from django.urls import include, path\n\
        urlpatterns = [path('root/', include('shop.urls'))]",
    );
    f.put(
        "shop/urls.py",
        "from django.urls import path\n\
        from audit.views import detail\n\
        urlpatterns = [path('a', detail), path('b', detail)]",
    );
    // The prefix costs six bytes and each leaf costs seven more.
    assert_eq!(django::mounts_with_budget(&f.files, 12).len(), 0);
    assert_eq!(django::mounts_with_budget(&f.files, 19).len(), 1);
    assert_eq!(django::mounts_with_budget(&f.files, 20).len(), 2);
}

#[test]
fn expansion_counts_named_imports_and_each_alias_use() {
    let mut f = Fixture::new();
    let src = b"from django.urls import path as p\n\
                from audit.views import detail as d\n\
                urlpatterns = [p('a', d), p('b', d)]";
    let mut ctx = ThreadCtx::new(&f.queries);
    ctx.refs = true;
    let parsed = extract_file(&mut ctx, Lang::Python, src);
    let file = "project/urls.py";
    let pair = "django.urls.path".len() + "audit.views.detail".len();
    // One pair for the imports, then one for each declaration.
    for (bytes, count) in [(2 * pair - 1, 0), (2 * pair, 1), (3 * pair, 2)] {
        let facts = Module::read_with_budget(&f.adapter, file, src, &parsed, bytes).unwrap();
        f.files.insert(file.to_owned(), facts);
        assert_eq!(mounts(&f.files).len(), count);
    }
}
