//! The parse cache encoding and the memory cache.

use atlas_core::Lang;
use atlas_parse::{CacheKey, FileParse, MemoryCache, ParseCache, Queries, ThreadCtx, extract_file};

const RUST: &str = "/// Doc.\nuse a::{b as c, *};\npub use d::e;\nmod m;\npub struct A { x: u32 }\nimpl A {\n    pub fn f(&self) -> u32 { g(self.x); println!(); self.x }\n}\nimpl T for A {}\n#[cfg(test)]\nmod t { #[test] fn works() {} }\n";
const PY: &str = "import os.path as p\nfrom .a import b, c as d\nclass C(Base):\n    def m(self, x: \"pkg.T\"):\n        self.go(os.getcwd())\n\ndef f():\n    def inner():\n        pass\n";
const TS: &str = "import d, { a as b } from './m';\nexport class K extends B implements I { m(): void { f<T>(this.x as U); } }\nexport function g(a: number) { return a }\ninterface I { x: string }\n";
const TSX: &str = "import { W } from './w';\nexport function V() { return <W>{h()}</W>; }\n";
const JS: &str = "const { a, b: c } = require('./m');\nexport * from './n';\nfunction a() { new B(); c?.d.e(); }\nclass B extends C {}\n";

fn fixtures() -> Vec<(Lang, FileParse)> {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.refs = true;
    let cases: [(Lang, &str); 7] = [
        (Lang::Rust, RUST),
        (Lang::Python, PY),
        (Lang::TypeScript, TS),
        (Lang::Tsx, TSX),
        (Lang::JavaScript, JS),
        (
            Lang::C,
            "int main(void) { return 0; }\nstruct s { int x; };\n",
        ),
        (Lang::Rust, "fn broken( {\n"),
    ];
    let mut v: Vec<_> = cases
        .iter()
        .map(|(l, s)| (*l, extract_file(&mut ctx, *l, s.as_bytes())))
        .collect();
    v.push((Lang::Rust, FileParse::default()));
    v
}

fn encoded(fp: &FileParse) -> Vec<u8> {
    let mut b = Vec::new();
    fp.encode(&mut b);
    b
}

#[test]
fn round_trip() {
    for (lang, fp) in fixtures() {
        let b = encoded(&fp);
        assert_eq!(FileParse::decode(&b), Some(fp.clone()), "{lang:?}");
    }
    assert!(fixtures().iter().any(|(_, f)| f.symbols.len() > 2));
    assert!(
        fixtures()
            .iter()
            .any(|(_, f)| f.symbols.iter().any(|s| s.parent.is_some()))
    );
    for (lang, fp) in fixtures() {
        let wants_refs = matches!(
            lang,
            Lang::Python | Lang::TypeScript | Lang::Tsx | Lang::JavaScript | Lang::Rust
        ) && fp.outcome.parsed
            && !fp.symbols.is_empty();
        if wants_refs {
            assert!(
                !fp.refs.imports.is_empty() || !fp.refs.refs.is_empty(),
                "{lang:?}"
            );
        }
    }
    let (_, rust) = &fixtures()[0];
    assert!(rust.refs.imports.len() >= 4 && rust.refs.refs.len() >= 3);
    assert!(
        rust.refs
            .imports
            .iter()
            .any(|i| i.names.iter().any(|n| n.alias.is_some()))
    );
    assert!(rust.refs.refs.iter().any(|r| r.scope.is_some()));
    assert!(rust.refs.refs.iter().any(|r| r.scope.is_none()));
    // `&self` and the field `x`.
    assert_eq!(rust.refs.bindings.len(), 2);
    assert_eq!(rust.macro_invocations, 1);
}

/// Re-checksum a payload after editing its body.
fn resum(b: &mut Vec<u8>) {
    let n = b.len() - 8;
    b.truncate(n);
    let sum = twox_hash::XxHash3_64::oneshot(b);
    b.extend_from_slice(&sum.to_le_bytes());
}

fn with_one_ref() -> FileParse {
    use atlas_core::{RefKind, Reference};
    let mut fp = FileParse::default();
    fp.refs.refs.push(Reference {
        kind: RefKind::Inherit,
        name: "N".into(),
        qualifier: String::new(),
        scope: None,
        line: 1,
        col: 2,
    });
    fp
}

#[test]
fn older_format_decodes_to_none() {
    for (_, fp) in fixtures() {
        let mut b = encoded(&fp);
        assert_eq!(b[0], atlas_parse::cache::FORMAT);
        b[0] = atlas_parse::cache::FORMAT - 1;
        resum(&mut b);
        assert_eq!(FileParse::decode(&b), None);
    }
}

#[test]
fn large_values_round_trip() {
    use atlas_core::{Import, ImportForm, ImportedName, RefKind, Reference};
    let mut fp = FileParse::default();
    for (line, col) in [(u32::MAX, u32::MAX), (1, 0), (300, 70_000), (2, 1)] {
        fp.refs.refs.push(Reference {
            kind: RefKind::Call,
            name: "é".repeat(200),
            qualifier: "q".into(),
            scope: None,
            line,
            col,
        });
    }
    fp.refs.imports.push(Import {
        module: "m".into(),
        form: ImportForm::Named,
        level: 255,
        names: vec![ImportedName {
            name: "q".into(),
            alias: Some("é".repeat(200)),
        }],
        scope: None,
        line: u32::MAX,
    });
    fp.refs.modules.push(atlas_core::ModuleSpan {
        name: "inner".into(),
        line: 7,
        end_line: u32::MAX,
    });
    fp.refs.modules.push(atlas_core::ModuleSpan {
        name: "é".repeat(100),
        line: 1,
        end_line: 1,
    });
    fp.refs.mentions = vec!["m".into(), "q".into(), "wake".into()];
    fp.macro_invocations = u32::MAX;
    assert_eq!(FileParse::decode(&encoded(&fp)), Some(fp));
}

#[test]
fn bad_enum_or_scope_decodes_to_none() {
    // The default parse with one reference. From the end: checksum (8),
    // macro count, mention count, inline module count, binding count, then
    // the record's column, line, scope, qualifier, name and kind, one byte
    // each.
    let fp = with_one_ref();
    let good = encoded(&fp);
    assert_eq!(FileParse::decode(&good), Some(fp));
    let kind = good.len() - 8 - 4 - 6;
    assert_eq!(good[kind], atlas_core::RefKind::Inherit.value());
    // Kind 3 is no RefKind.
    let mut b = good.clone();
    b[kind] = 3;
    resum(&mut b);
    assert_eq!(FileParse::decode(&b), None);
    // Scope 1 (symbol 0) with no symbols is out of range.
    let mut b = good.clone();
    assert_eq!(b[kind + 3], 0);
    b[kind + 3] = 1;
    resum(&mut b);
    assert_eq!(FileParse::decode(&b), None);
    // A string index past the table.
    let mut b = good.clone();
    b[kind + 1] = 9;
    resum(&mut b);
    assert_eq!(FileParse::decode(&b), None);
    // An import form past the last pinned value.
    let mut fp = FileParse::default();
    fp.refs.imports.push(atlas_core::Import {
        module: String::new(),
        form: atlas_core::ImportForm::Require,
        level: 0,
        names: Vec::new(),
        scope: None,
        line: 1,
    });
    let mut b = encoded(&fp);
    // From the end: checksum, macro count, mention count, inline module
    // count, binding count, reference count, then the import's line, scope,
    // name count, level and form.
    let at = b.len() - 8 - 5 - 5;
    assert_eq!(b[at], atlas_core::ImportForm::Require.value());
    b[at] = 8;
    resum(&mut b);
    assert_eq!(FileParse::decode(&b), None);
}

#[test]
fn bindings_round_trip_and_bad_kind_decodes_to_none() {
    use atlas_core::{BindingKind, TypeBinding};
    let mut fp = FileParse::default();
    for (i, kind) in BindingKind::ALL.into_iter().enumerate() {
        fp.refs.bindings.push(TypeBinding {
            scope: None,
            name: format!("x{i}"),
            type_name: if i == 1 { String::new() } else { "Foo".into() },
            type_qualifier: if i == 2 { "a::b".into() } else { String::new() },
            line: [5, 3, u32::MAX, 1, 7, 9][i],
            kind,
        });
    }
    let good = encoded(&fp);
    assert_eq!(FileParse::decode(&good), Some(fp));
    // One binding: from the end, checksum, macro count, mention count,
    // inline module count, then its line, scope, type path, type, name and
    // kind.
    let mut fp = FileParse::default();
    fp.refs.bindings.push(TypeBinding {
        scope: None,
        name: "x".into(),
        type_name: "Foo".into(),
        type_qualifier: String::new(),
        line: 1,
        kind: BindingKind::Constructed,
    });
    let good = encoded(&fp);
    let kind = good.len() - 8 - 3 - 6;
    assert_eq!(good[kind], BindingKind::Constructed.value());
    let mut b = good.clone();
    b[kind] = 6;
    resum(&mut b);
    assert_eq!(FileParse::decode(&b), None);
    // Scope 1 (symbol 0) with no symbols is out of range.
    let mut b = good.clone();
    assert_eq!(b[kind + 4], 0);
    b[kind + 4] = 1;
    resum(&mut b);
    assert_eq!(FileParse::decode(&b), None);
}

#[test]
fn corruption_decodes_to_none() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let all: Vec<Vec<u8>> = fixtures().iter().map(|(_, f)| encoded(f)).collect();
    for n in 0..10_000 {
        let good = &all[n % all.len()];
        let mut b = good.clone();
        match n % 3 {
            0 => b.truncate(next() as usize % good.len()),
            1 => {
                let bit = next() as usize % (good.len() * 8);
                b[bit / 8] ^= 1 << (bit % 8);
            }
            _ => {
                let i = next() as usize % good.len();
                b[i] = b[i].wrapping_add(1 + (next() % 255) as u8);
            }
        }
        assert_eq!(FileParse::decode(&b), None, "case {n}");
    }
    let mut extra = all[0].clone();
    extra.push(0);
    assert_eq!(FileParse::decode(&extra), None);
    assert_eq!(FileParse::decode(&[]), None);
}

fn key(fingerprint: u64) -> CacheKey {
    CacheKey {
        content_hash: [7; 32],
        lang: Lang::Rust,
        fingerprint,
    }
}

#[test]
fn memory_cache_keys() {
    let (_, fp) = fixtures().remove(0);
    let c = MemoryCache::new();
    assert_eq!(c.get(&key(1)), None);
    c.put(&key(1), &fp);
    assert_eq!(c.get(&key(1)), Some(fp.clone()));
    // Another fingerprint or language is a miss.
    assert_eq!(c.get(&key(2)), None);
    let mut other = key(1);
    other.lang = Lang::Tsx;
    assert_eq!(c.get(&other), None);
    // A new fingerprint overwrites.
    c.put(&key(2), &fp);
    assert_eq!(
        (c.len(), c.get(&key(1)), c.get(&key(2))),
        (1, None, Some(fp))
    );
}

#[test]
fn smallest_symbol_round_trips() {
    use atlas_core::SymbolKind;
    let mut fp = FileParse::default();
    fp.symbols.push(atlas_parse::Symbol {
        name: String::new(),
        qualified: String::new(),
        kind: SymbolKind::Function,
        parent: None,
        start_line: 0,
        end_line: 0,
        bytes: (0, 0),
        sig: (0, 0),
        sig_lines: (0, 0),
        doc: None,
        exported: false,
        test: false,
        complexity: 0,
        ordinal: 0,
    });
    assert_eq!(FileParse::decode(&encoded(&fp)), Some(fp));
}

#[test]
fn every_problem_round_trips() {
    use atlas_parse::ParseProblem::*;
    for p in [
        None,
        Some(SyntaxErrors {
            count: 3,
            first_line: 9,
        }),
        Some(TimedOut),
        Some(TooDeep),
        Some(Unreadable),
        Some(TooLarge { bytes: u64::MAX }),
        Some(NoGrammar),
    ] {
        let fp = FileParse {
            problem: p,
            ..FileParse::default()
        };
        assert_eq!(FileParse::decode(&encoded(&fp)), Some(fp.clone()), "{p:?}");
        assert_eq!(fp.cacheable(), p != Some(TimedOut));
    }
}

#[test]
fn timeouts_are_not_cached() {
    let mut fp = FileParse::default();
    fp.outcome.timed_out = true;
    let c = MemoryCache::new();
    c.put(&key(1), &fp);
    assert!(c.is_empty());
}

#[test]
fn fingerprint_depends_on_language() {
    let q = Queries::new().unwrap();
    assert_ne!(q.fingerprint(Lang::Rust), q.fingerprint(Lang::Python));
    assert_eq!(q.fingerprint(Lang::Other), 0);
}

#[test]
fn complexity_round_trips_and_none_stays_none() {
    let mut fp = FileParse {
        complexity: Some(0),
        ..FileParse::default()
    };
    assert_eq!(
        FileParse::decode(&encoded(&fp)).unwrap().complexity,
        Some(0)
    );
    fp.complexity = Some(70_000);
    fp.symbols.push(atlas_parse::Symbol {
        name: "f".into(),
        qualified: "f".into(),
        kind: atlas_core::SymbolKind::Function,
        parent: None,
        start_line: 1,
        end_line: 1,
        bytes: (0, 1),
        sig: (0, 1),
        sig_lines: (1, 1),
        doc: None,
        exported: false,
        test: false,
        complexity: 300,
        ordinal: 0,
    });
    assert_eq!(FileParse::decode(&encoded(&fp)), Some(fp));
    assert_eq!(
        FileParse::decode(&encoded(&FileParse::default()))
            .unwrap()
            .complexity,
        None
    );
}
