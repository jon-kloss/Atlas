use atlas_adapt::{Route, RouteSource, builtins, routes};
use atlas_core::Lang;

fn inspect(source: &str) -> Vec<Route> {
    let input = RouteSource {
        lang: Lang::Python,
        bytes: source.as_bytes(),
        unit_path: b"service.py",
        unit_name: None,
        manifest_kind: None,
        imports: &[],
    };
    routes(builtins(), input)
}

#[test]
fn resolves_import_aliases_and_distinct_blueprint_mounts() {
    let source = r#"import flask as f
from flask import Blueprint as Group
app = f.Flask(__name__)
bp = Group("people", __name__, url_prefix="/people")
@bp.post("/invite")
def invite():
    pass
app.register_blueprint(bp)
app.register_blueprint(bp, name="admin", url_prefix="/admin/")
"#;
    let expected = ["/people/invite", "/admin/invite"].map(|path| Route {
        path: path.into(),
        method: "POST".into(),
        handler: "invite".into(),
        start_line: 5,
        end_line: 5,
        handler_line: 5,
    });
    assert_eq!(inspect(source), expected);
    assert_eq!(inspect(source), expected);
}

#[test]
fn rejects_unproven_receivers_and_dynamic_options() {
    let source = r#"from flask import Blueprint, Flask
app = Flask(__name__)
bp = Blueprint('blog', __name__)
@bp.route('/posts')
def posts():
    pass
app.register_blueprint(bp)
"#;
    assert_eq!(inspect(source).len(), 1);
    for (from, to) in [
        ("from flask", "from .flask"),
        ("Flask(__name__)", "Fake(__name__)"),
        ("bp = Blueprint", "bp = Router"),
        ("@bp", "bp = different\n@bp"),
        ("@bp", "bp.route = other\n@bp"),
        ("@bp", "if test:\n    bp = different\n@bp"),
        ("'/posts'", "path"),
        ("'/posts'", "'/posts', methods=['POST', verb]"),
        ("'/posts'", "'/posts', **opts"),
        ("'/posts'", "'/posts', methods=[]"),
        ("app.register_blueprint(bp)", ""),
        ("app.register_blueprint(bp)", "other.register_blueprint(bp)"),
        ("(bp)", "(bp, url_prefix=prefix)"),
        ("(bp)", "(bp, **opts)"),
        ("(bp)", "(other)"),
    ] {
        let negative = source.replace(from, to);
        assert!(inspect(&negative).is_empty(), "{negative}");
    }
}
