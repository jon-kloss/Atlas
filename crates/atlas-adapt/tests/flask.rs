use atlas_adapt::{Catalogue, Route, RouteSource, builtins, load, routes};
use atlas_core::Lang;

const HOME: &str =
    "from flask import Flask\napp = Flask(__name__)\n@app.get('/')\ndef home(): pass\n";

fn input(source: &str) -> RouteSource<'_> {
    RouteSource {
        lang: Lang::Python,
        bytes: source.as_bytes(),
        unit_path: b"service.py",
        unit_name: None,
        manifest_kind: None,
        imports: &[],
    }
}

fn inspect(source: &str) -> Vec<Route> {
    routes(builtins(), input(source))
}

#[test]
fn flask_binding_requires_an_enabled_builtin() {
    assert_eq!(inspect(HOME).len(), 1);
    assert!(routes(&Catalogue::default(), input(HOME)).is_empty());

    let repo = tempfile::tempdir().unwrap();
    let dir = repo.path().join(".atlas/adapters");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("flask.toml"),
        include_str!("../builtins/flask.toml"),
    )
    .unwrap();
    std::fs::write(dir.join("flask.scm"), include_str!("../builtins/flask.scm")).unwrap();
    let project = load(None, Some(repo.path()));
    assert_eq!(project.adapters.len(), 1);
    assert!(routes(&project, input(HOME)).is_empty());
}

#[test]
fn unrelated_syntax_damage_preserves_intact_registrations() {
    let entries = inspect(HOME);
    assert_eq!(entries.len(), 1);
    assert_eq!(inspect(&format!("{HOME}broken =\n")), entries);
    assert!(inspect(&HOME.replace("pass", "broken =")).is_empty());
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
    let entries = inspect(source);
    assert_eq!(entries, expected);
    assert_eq!(inspect(source), entries);
}

#[test]
fn each_mount_uses_the_prefix_evidenced_at_registration() {
    let source = r#"from flask import Blueprint, Flask
app = Flask(__name__)
bp = Blueprint("blog", __name__, url_prefix="/old")
@bp.route("/posts")
def posts():
    pass
bp.url_prefix = computed
app.register_blueprint(bp)
app.register_blueprint(bp, name="public", url_prefix="/public")
bp.url_prefix = "/new"
app.register_blueprint(bp, name="latest")
"#;
    let entries = inspect(source);
    let paths: Vec<_> = entries.iter().map(|route| route.path.as_str()).collect();
    assert_eq!(paths, ["/public/posts", "/new/posts"]);
}

#[test]
fn indirect_writes_invalidate_only_the_affected_prefix_on_later_mounts() {
    let source = r#"from flask import Blueprint, Flask
app = Flask(__name__)
bp = Blueprint("blog", __name__, url_prefix="/old")
other = Blueprint("archive", __name__, url_prefix="/archive")
@bp.route("/posts")
def posts():
    pass
@other.route("/posts")
def archive():
    pass
app.register_blueprint(bp)
# mutation
app.register_blueprint(bp, name="second")
app.register_blueprint(bp, name="public", url_prefix="/public")
app.register_blueprint(other)
"#;
    let paths = |mutation| {
        inspect(&source.replace("# mutation", mutation))
            .into_iter()
            .map(|route| route.path)
            .collect::<Vec<_>>()
    };
    let affected = ["/old/posts", "/public/posts", "/archive/posts"];
    assert_eq!(paths("alias = bp\nalias.url_prefix = computed"), affected);
    assert_eq!(
        paths("alias = other\nalias = bp\nalias.url_prefix = computed"),
        affected
    );
    assert_eq!(
        paths("class Config:\n    bp.url_prefix = computed"),
        affected
    );
    assert_eq!(
        paths("class Config:\n    bp: Blueprint\n    bp.url_prefix = computed"),
        affected
    );
    assert_eq!(
        paths("class Config:\n    bp = other\n    del bp\n    bp.url_prefix = computed"),
        affected
    );
    assert_eq!(
        paths("class Config:\n    bp = unrelated\n    bp.url_prefix = computed"),
        [
            "/old/posts",
            "/old/posts",
            "/public/posts",
            "/archive/posts"
        ]
    );
}

#[test]
fn receiver_cleanup_and_delegate_writes_only_affect_later_registrations() {
    let source = r#"from flask import Flask, Blueprint
app = Flask(__name__)
bp = Blueprint("posts", __name__)
@bp.get("/feed")
def feed(): pass
app.register_blueprint(bp, url_prefix="/one")
# change
app.register_blueprint(bp, name="again", url_prefix="/two")
"#;
    for change in [
        "del app",
        "del bp",
        "bp.register = decoy",
        "bp.make_setup_state = decoy",
        "app.register_blueprint = decoy",
        "app.add_url_rule = decoy",
    ] {
        let entries = inspect(&source.replace("# change", change));
        assert_eq!(entries.len(), 1, "{change}");
        assert_eq!(entries[0].path, "/one/feed", "{change}");
    }
}

#[test]
fn shortcuts_use_the_route_delegate_in_force_at_the_decorator() {
    for change in [
        "del app",
        "app.route = decoy",
        "app.add_url_rule = decoy",
        "app._method_route = decoy",
    ] {
        let source = format!("{HOME}{change}\n@app.get('/later')\ndef later(): pass\n");
        assert_eq!(inspect(&source), inspect(HOME), "{change}");
    }
}

#[test]
fn view_writes_only_affect_pending_mounts_that_read_the_attribute() {
    let source = r#"from flask import Blueprint, Flask
app = Flask(__name__)
bp = Blueprint("blog", __name__)
@bp.route("/default")
@bp.get("/fixed")
@bp.route("/both", methods=["OPTIONS", "POST"])
@bp.route("/manual", methods=["OPTIONS"], provide_automatic_options=False)
def items(): pass
@bp.route("/other")
def other(): pass
app.register_blueprint(bp, url_prefix="/first")
items.methods = ["POST"]
items.provide_automatic_options = True
app.register_blueprint(bp, name="again", url_prefix="/second")
"#;
    let mut routes: Vec<_> = inspect(source)
        .iter()
        .map(|entry| format!("{} {}", entry.method, entry.path))
        .collect();
    routes.sort();
    assert_eq!(
        routes,
        [
            "GET /first/default",
            "GET /first/fixed",
            "GET /first/other",
            "GET /second/fixed",
            "GET /second/other",
            "OPTIONS /first/both",
            "OPTIONS /first/manual",
            "OPTIONS /second/manual",
            "POST /first/both",
            "POST /second/both",
        ]
    );
}

#[test]
fn only_a_value_assignment_binds_an_annotated_receiver() {
    let annotated = HOME.replace("app =", "app: Flask\napp =");
    let entries = inspect(&annotated);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].handler, "home");
    assert_eq!(entries[0].start_line, 4);
    assert!(inspect(&HOME.replace("app = Flask(__name__)", "app: Flask")).is_empty());
}

#[test]
fn empty_prefix_still_joins_a_relative_rule() {
    let source = r#"from flask import Flask, Blueprint
app = Flask(__name__)
bp = Blueprint("blog", __name__)
@bp.route("posts")
def posts(): pass
app.register_blueprint(bp, url_prefix="")
"#;
    let entries = inspect(source);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path, "/posts");
    for replacement in ["", ", url_prefix=None", ", url_prefix=dynamic"] {
        assert!(inspect(&source.replace(", url_prefix=\"\"", replacement)).is_empty());
    }
}

#[test]
fn automatic_options_never_claims_a_handler_edge() {
    let verbs = |option: &str| {
        let rule = format!("route('/', methods=['POST', 'OPTIONS']{option})");
        inspect(&HOME.replace("get('/')", &rule))
            .into_iter()
            .map(|entry| entry.method)
            .collect::<Vec<_>>()
    };
    assert_eq!(verbs(", provide_automatic_options=True"), ["POST"]);
    assert_eq!(verbs(", provide_automatic_options=flag"), ["POST"]);
    assert_eq!(
        verbs(", provide_automatic_options=False"),
        ["OPTIONS", "POST"]
    );
    assert_eq!(verbs(""), ["OPTIONS", "POST"]);
}

#[test]
fn only_rules_dispatching_the_handler_create_http_entries() {
    for option in [
        "build_only=True",
        "build_only=flag",
        "redirect_to='/elsewhere'",
        "redirect_to=other",
        "websocket=True",
        "alias=True",
    ] {
        let source = HOME.replace("'/'", &format!("'/', {option}"));
        assert!(inspect(&source).is_empty(), "{source}");
    }
    let source = HOME.replace("'/'", "'/', build_only=False, redirect_to=None");
    assert_eq!(inspect(&source), inspect(HOME));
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
        ("@bp", "app.register_blueprint = decoy\n@bp"),
        ("@bp", "if test:\n    bp.url_prefix = dynamic\n@bp"),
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
