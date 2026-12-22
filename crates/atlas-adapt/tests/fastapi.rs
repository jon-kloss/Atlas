//! Recovery cases through the built-in dispatcher, without executing Python.
use atlas_adapt::{Route, RouteSource, builtins, routes};
use atlas_core::Lang;

fn inspect(source: &str) -> Vec<Route> {
    let input = RouteSource {
        lang: Lang::Python,
        bytes: source.as_bytes(),
        unit_path: b"api.py",
        unit_name: None,
        manifest_kind: None,
        imports: &[],
    };
    routes(builtins(), input)
}

#[test]
fn unrelated_syntax_damage_preserves_the_app_binding() {
    let source = r#"from fastapi import FastAPI
app = FastAPI()

def damaged():
    if :
        pass

@app.get("/status")
def status():
    pass
"#;
    let entries = inspect(source);
    let [entry] = entries.as_slice() else {
        panic!("expected the intact route");
    };
    assert_eq!(entry.path, "/status");
    assert_eq!(entry.handler, "status");
    assert_eq!((entry.start_line, entry.end_line), (8, 8));
    let shadow = source.replace("def damaged()", "def app()");
    assert!(inspect(&shadow).is_empty());
}
