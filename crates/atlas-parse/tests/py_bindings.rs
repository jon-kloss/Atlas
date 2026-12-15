//! Python type bindings (story #405) against a hand-written list.

use atlas_core::{BindingKind, Lang};
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file};

fn extract(src: &str) -> FileParse {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.refs = true;
    extract_file(&mut ctx, Lang::Python, src.as_bytes())
}

/// (scope, name, type path, type, line, kind) per binding.
fn rows(fp: &FileParse) -> Vec<(String, String, String, String, u32, BindingKind)> {
    fp.refs
        .bindings
        .iter()
        .map(|b| {
            (
                b.scope
                    .map_or("-".to_owned(), |i| fp.symbols[i as usize].qualified.clone()),
                b.name.clone(),
                b.type_qualifier.clone(),
                b.type_name.clone(),
                b.line,
                b.kind,
            )
        })
        .collect()
}

type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    u32,
    BindingKind,
);

fn check(src: &str, want: &[Row]) {
    let fp = extract(src);
    let got = rows(&fp);
    let want: Vec<_> = want
        .iter()
        .map(|&(s, n, q, t, l, k)| (s.into(), n.into(), q.into(), t.into(), l, k))
        .collect();
    assert_eq!(got, want);
}

use BindingKind::{Constructed as C, Field as F, Local as L, Param as P, Return as R};

#[test]
fn parameters_self_cls_and_returns() {
    let src = "\
class Store:
    def get(self, key: str, cache: 'mod.Cache', other=None, *args: Foo, **kw: Bar) -> Item:
        pass

    @classmethod
    def make(cls, a: Optional[Thing] = None) -> 'Self':
        pass

    @staticmethod
    def util(x: Thing | None, y: Union[A, B], z: list[Foo]):
        pass

def free(p: Generic[T], q: Annotated[Foo, 'meta'], r: \"not a name\"):
    pass
";
    check(
        src,
        &[
            ("Store.get", "get", "", "Item", 2, R),
            ("Store.get", "self", "", "Store", 2, P),
            ("Store.get", "key", "", "str", 2, P),
            ("Store.get", "cache", "mod", "Cache", 2, P),
            ("Store.get", "other", "", "", 2, P),
            ("Store.get", "args", "", "", 2, P),
            ("Store.get", "kw", "", "", 2, P),
            ("Store.make", "make", "", "Store", 6, R),
            ("Store.make", "cls", "", "Store", 6, P),
            ("Store.make", "a", "", "Thing", 6, P),
            ("Store.util", "x", "", "Thing", 10, P),
            ("Store.util", "y", "", "", 10, P),
            ("Store.util", "z", "", "list", 10, P),
            ("free", "p", "", "Generic", 13, P),
            ("free", "q", "", "Foo", 13, P),
            ("free", "r", "", "", 13, P),
        ],
    );
}

#[test]
fn locals_constructed_and_untyped() {
    let src = "\
import mod

registry = Registry()
helper = make()

def run(items):
    a = Foo()
    b = mod.sub.Bar(
        1,
    )
    c: Baz = get()
    d = e = Qux()
    a = other()
    for x, (y, z) in items:
        pass
    with open() as f, ctx() as (g, h):
        pass
    try:
        pass
    except Exception as err:
        pass
    if (w := Foo()):
        pass
    k = [v for v in items]
    m = lambda n: n
    obj.attr = Foo()
    s[0] = Foo()
";
    check(
        src,
        &[
            ("-", "registry", "", "Registry", 3, C),
            ("-", "helper", "", "", 4, L),
            ("run", "items", "", "", 6, P),
            ("run", "a", "", "Foo", 7, C),
            ("run", "b", "mod.sub", "Bar", 10, C),
            ("run", "c", "", "Baz", 11, L),
            ("run", "d", "", "Qux", 12, C),
            ("run", "e", "", "Qux", 12, C),
            ("run", "a", "", "", 13, L),
            ("run", "x", "", "", 14, L),
            ("run", "y", "", "", 14, L),
            ("run", "z", "", "", 14, L),
            ("run", "f", "", "", 16, L),
            ("run", "g", "", "", 16, L),
            ("run", "h", "", "", 16, L),
            ("run", "err", "", "", 20, L),
            ("run", "w", "", "", 22, L),
            ("run", "k", "", "", 24, L),
            ("run", "v", "", "", 24, L),
            ("run", "m", "", "", 25, L),
            ("run", "n", "", "", 25, L),
        ],
    );
}

#[test]
fn fields_in_init_and_class_body() {
    let src = "\
class Cmd(Base):
    objects = Manager()
    label: Label
    count = 0

    def __init__(self, out: Writer, n):
        self.stdout = OutputWrapper(out)
        self.out = out
        self.n = n
        self.cache: Cache = make()
        other.x = Foo()

    def later(self):
        self.late = Foo()
";
    check(
        src,
        &[
            ("Cmd", "objects", "", "Manager", 2, F),
            ("Cmd", "label", "", "Label", 3, F),
            ("Cmd.__init__", "self", "", "Cmd", 6, P),
            ("Cmd.__init__", "out", "", "Writer", 6, P),
            ("Cmd.__init__", "n", "", "", 6, P),
            ("Cmd.__init__", "stdout", "", "OutputWrapper", 7, F),
            ("Cmd.__init__", "out", "", "Writer", 8, F),
            ("Cmd.__init__", "n", "", "", 9, F),
            ("Cmd.__init__", "cache", "", "Cache", 10, F),
            ("Cmd.later", "self", "", "Cmd", 13, P),
            ("Cmd.later", "late", "", "Foo", 14, F),
        ],
    );
}

/// Issue #502: fields set in any method of the class, `cls.x` in a class
/// method included, `Self` as the class; not in a static method (an
/// `abstractstaticmethod` too), `__new__`, a nested function or through
/// another name.
#[test]
fn fields_in_set_up_class_methods_and_other_methods() {
    let src = "\
class T(TestCase):
    @classmethod
    def setUpTestData(cls):
        cls.site = Site(name=1)

    def setUp(self):
        self.client = Client()
        self.conn = make()

    def close(me, store: Store):
        me.store = store
        me.conn = None

    @staticmethod
    def helper(x):
        x.bad = Foo()

    def m(self):
        def inner(self):
            self.no = Foo()

    def link(self, n: Self):
        self.next = n
        self.prev: Self = n

    def __new__(cls):
        cls.made = Foo()

    @abc.abstractstaticmethod
    def build(cfg):
        cfg.out = Foo()
";
    check(
        src,
        &[
            ("T.setUpTestData", "cls", "", "T", 3, P),
            ("T.setUpTestData", "site", "", "Site", 4, F),
            ("T.setUp", "self", "", "T", 6, P),
            ("T.setUp", "client", "", "Client", 7, F),
            ("T.setUp", "conn", "", "", 8, F),
            ("T.close", "me", "", "T", 10, P),
            ("T.close", "store", "", "Store", 10, P),
            ("T.close", "store", "", "Store", 11, F),
            ("T.close", "conn", "", "", 12, F),
            ("T.helper", "x", "", "", 15, P),
            ("T.m", "self", "", "T", 18, P),
            ("T.m.inner", "self", "", "", 19, P),
            ("T.link", "self", "", "T", 22, P),
            ("T.link", "n", "", "T", 22, P),
            ("T.link", "next", "", "T", 23, F),
            ("T.link", "prev", "", "T", 24, F),
            ("T.__new__", "cls", "", "T", 26, P),
            ("T.build", "cfg", "", "", 30, P),
        ],
    );
}

#[test]
fn nested_function_is_not_a_method() {
    let src = "\
class A:
    def m(self):
        def inner(x, y: B):
            pass
";
    check(
        src,
        &[
            ("A.m", "self", "", "A", 2, P),
            ("A.m.inner", "x", "", "", 3, P),
            ("A.m.inner", "y", "", "B", 3, P),
        ],
    );
}
