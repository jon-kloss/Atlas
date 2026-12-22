//! Source evidence only. These fixtures are never executed.

use atlas_core::Lang;
use atlas_core::failure::ErrorKind::*;
use atlas_parse::{FileParse, ParseProblem, Queries, ThreadCtx, extract_file};

const LANGS: [Lang; 3] = [Lang::JavaScript, Lang::TypeScript, Lang::Tsx];

#[test]
fn ordered_local_evidence_and_cache() {
    let src = r#"async function load() {
  try { await Promise.reject(reason); }
  catch (err) { throw err; }
  Promise.reject(other).catch(() => fallback());
  return Promise.reject(last);
}
function fail() { throw new TypeError(); }
function value() { return new Error(); }"#;
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.problem, None);
        let catch = Some(src.find("catch (").unwrap() as u32);
        let recovery = Some(src.find("catch(()").unwrap() as u32);
        let sites: Vec<_> = fp
            .error_facts
            .iter()
            .map(|f| {
                let (a, b) = f.evidence;
                let owner = fp.symbols[f.symbol.unwrap() as usize].name.as_str();
                (
                    owner,
                    f.line,
                    f.kind,
                    &src[a as usize..b as usize],
                    f.handler,
                )
            })
            .collect();
        assert_eq!(
            sites,
            [
                ("load", 2, Await, "Promise.reject(reason)", catch),
                ("load", 2, Reject, "reason", catch),
                ("load", 3, Catch, "{ await Promise.reject(reason); }", None),
                ("load", 3, Rethrow, "err", None),
                ("load", 4, Reject, "other", recovery),
                ("load", 4, Recovery, "Promise.reject(other)", None),
                ("load", 5, Return, "Promise.reject(last)", None),
                ("load", 5, Reject, "last", None),
                ("fail", 7, Throw, "new TypeError()", None),
                ("value", 8, Return, "new Error()", None),
            ],
            "{lang:?}"
        );
        let mut bytes = Vec::new();
        fp.encode(&mut bytes);
        assert_eq!(FileParse::decode(&bytes), Some(fp.clone()));
        ctx.refs = true;
        let again = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.error_facts, again.error_facts);
        ctx.refs = false;
    }
}

#[test]
fn same_file_is_not_a_handler() {
    let src = r#"function outer() {
  try {
    try { throw first; } catch (e) { throw e; }
    schedule(() => { throw later; });
    Promise.reject(floating);
    return Promise.reject(returned);
  } catch (e) { throw replacement; }
  finally { throw cleanup; }
}
Promise.reject(one).then(ok, err => { throw err; });
wrap(Promise.reject(two)).catch(recover);
Promise.reject(three).catch();
Promise.reject(four).catch(null);
Promise.reject(five).catch?.(maybe);"#;
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.problem, None);
        let inner = Some(src.find("catch").unwrap() as u32);
        let outer = Some(src.find("catch (e) { throw replacement").unwrap() as u32);
        let then = Some(src.find("then").unwrap() as u32);
        let sites: Vec<_> = fp
            .error_facts
            .iter()
            .map(|f| (f.line, f.kind, f.handler))
            .collect();
        assert_eq!(
            sites,
            [
                (3, Throw, inner),
                (3, Catch, None),
                (3, Rethrow, outer),
                (4, Throw, None),
                (5, Reject, None),
                (6, Return, None),
                (6, Reject, None),
                (7, Catch, None),
                (7, Throw, None),
                (8, Throw, None),
                (10, Reject, then),
                (10, Recovery, None),
                (10, Rethrow, None),
                (11, Reject, None),
                (11, Recovery, None),
                (12, Reject, None),
                (13, Reject, None),
                (14, Reject, None),
            ],
            "{lang:?}"
        );
        assert_ne!(fp.error_facts[0].function, fp.error_facts[3].function);
    }
}

#[test]
fn rethrow_requires_the_caught_binding() {
    let src = r#"try { throw x; } catch (e) {
  { const e = new Error(); throw e; }
  if (retry) throw e;
  e = replacement;
  throw e;
}"#;
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.problem, None);
        assert_eq!(
            fp.error_facts.iter().map(|f| f.kind).collect::<Vec<_>>(),
            [Throw, Catch, Throw, Rethrow, Throw]
        );
    }
}

#[test]
fn chained_rejection_targets_are_distinct() {
    let src = r#"Promise.reject(a).catch().catch(handle);
Promise.reject(b).catch(e => { throw e; }).catch(recover);
Promise.reject(c).catch(e => Promise.reject(e)).catch(last);
async function f() { try { await Promise.reject(d).catch(null); } catch (e) {} }"#;
    let at = |needle| Some(src.find(needle).unwrap() as u32);
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.problem, None);
        let routes: Vec<_> = fp
            .error_facts
            .iter()
            .filter(|f| matches!(f.kind, Reject | Rethrow))
            .map(|f| (f.kind, f.handler))
            .collect();
        assert_eq!(
            routes,
            [
                (Reject, at("catch(handle")),
                (Reject, at("catch(e => {")),
                (Rethrow, at("catch(recover")),
                (Reject, at("catch(e => Promise")),
                (Reject, at("catch(last")),
                (Reject, at("catch (e)")),
            ]
        );
    }
}

#[test]
fn callback_errors_follow_the_result_promise() {
    let src = r#"Promise.reject(a).then(v => { throw v; }, e => { throw e; }).catch(both);
Promise.resolve().then(() => { throw lone; }, recover);
Promise.resolve().finally(function () { throw cleanup; }).catch(end);
p.catch(e => { return Promise.reject(e).then(ok); }).catch(explicit);
p.catch(e => Promise.reject(e).then(ok)).catch(concise);
p.then(() => { try { throw local; } catch (e) { throw e; } }).catch(outer);"#;
    let at = |needle| Some(src.find(needle).unwrap() as u32);
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.problem, None);
        let routes: Vec<_> = fp
            .error_facts
            .iter()
            .filter(|f| matches!(f.kind, Throw | Rethrow | Reject))
            .map(|f| (f.line, f.kind, f.handler))
            .collect();
        assert_eq!(
            routes,
            [
                (1, Reject, at("then(v")),
                (1, Throw, at("catch(both")),
                (1, Rethrow, at("catch(both")),
                (2, Throw, None),
                (3, Throw, at("catch(end")),
                (4, Reject, at("catch(explicit")),
                (5, Reject, at("catch(concise")),
                (6, Throw, at("catch (e)")),
                (6, Rethrow, at("catch(outer")),
            ],
            "{lang:?}"
        );
    }
}

#[test]
fn spreads_do_not_prove_callback_positions() {
    let src = r#"Promise.reject(a).then(...[], recover);
Promise.reject(b).then(...args, e => { throw e; });
Promise.reject(c).then(ok, ...args).catch(last);
Promise.reject(d).catch(...args);
Promise.reject(e).then(ok, recover, ...rest);"#;
    let then = Some(src.find("then(ok, recover").unwrap() as u32);
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.problem, None);
        let sites: Vec<_> = fp
            .error_facts
            .iter()
            .map(|f| (f.line, f.kind, f.handler))
            .collect();
        assert_eq!(
            sites,
            [
                (1, Reject, None),
                (2, Reject, None),
                (2, Throw, None),
                (3, Reject, None),
                (3, Recovery, None),
                (4, Reject, None),
                (5, Reject, then),
                (5, Recovery, None),
            ],
            "{lang:?}"
        );
    }
}

#[test]
fn nested_catches_preserve_only_visible_error_bindings() {
    let src = r#"try { work(); } catch (outer) {
  try { work(); } catch { throw outer; }
  try { work(); } catch (inner) { if (retry) throw inner; throw outer; }
  try { work(); } catch (outer) { outer = replacement; throw outer; }
  try { work(); } catch ({message: outer}) { throw outer; }
  try { work(); } catch ({outer: other}) { throw outer; }
  try { work(); } catch (inner) { const outer = other; throw outer; }
  throw outer;
}"#;
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.problem, None);
        let sites: Vec<_> = fp
            .error_facts
            .iter()
            .filter(|f| matches!(f.kind, Throw | Rethrow))
            .map(|f| (f.line, f.kind, f.handler))
            .collect();
        assert_eq!(
            sites,
            [
                (2, Rethrow, None),
                (3, Rethrow, None),
                (3, Rethrow, None),
                (4, Throw, None),
                (5, Throw, None),
                (6, Rethrow, None),
                (7, Throw, None),
                (8, Rethrow, None),
            ],
            "{lang:?}"
        );
    }
}

#[test]
fn unknown_callbacks_do_not_prove_pass_through() {
    let src = r#"Promise.reject(a).catch(flag ? () => 1 : () => 2).catch(last);
Promise.reject(b).then(ok, makeHandler()).catch(next);
Promise.reject(c).then(ok, null).catch(valid);
Promise.reject(d).catch(undefined).catch(known);"#;
    let at = |needle| Some(src.find(needle).unwrap() as u32);
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.problem, None);
        let sites: Vec<_> = fp
            .error_facts
            .iter()
            .map(|f| (f.line, f.kind, f.handler))
            .collect();
        assert_eq!(
            sites,
            [
                (1, Reject, None),
                (1, Recovery, None),
                (2, Reject, None),
                (2, Recovery, None),
                (3, Reject, at("catch(valid")),
                (3, Recovery, None),
                (4, Reject, at("catch(known")),
                (4, Recovery, None),
            ],
            "{lang:?}"
        );
    }
}

#[test]
fn member_callbacks_require_an_unconditional_path() {
    let src = r#"Promise.reject(a).catch(handlers?.recover).catch(last);
Promise.reject(b).catch(handlers.group?.recover);
Promise.reject(c).then(ok, handlers?.group.recover).catch(next);
Promise.reject(d).then(ok, handlers?.recover);
Promise.reject(e).catch(handlers.recover);
Promise.reject(f).then(ok, handlers.group.recover);"#;
    let at = |needle| Some(src.find(needle).unwrap() as u32);
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.problem, None, "{lang:?}");
        let sites: Vec<_> = fp
            .error_facts
            .iter()
            .map(|f| (f.line, f.kind, f.handler))
            .collect();
        assert_eq!(
            sites,
            [
                (1, Reject, None),
                (1, Recovery, None),
                (2, Reject, None),
                (3, Reject, None),
                (3, Recovery, None),
                (4, Reject, None),
                (5, Reject, at("catch(handlers.recover")),
                (5, Recovery, None),
                (6, Reject, at("then(ok, handlers.group.recover")),
                (6, Recovery, None),
            ],
            "{lang:?}"
        );
    }
}

#[test]
fn loop_assignments_and_lexical_shadows_have_different_lifetimes() {
    let src = r#"try { run(); } catch (e) {
  for (const e of items) { if (stop) throw e; }
  if (retry) throw e;
  for (e of items) { if (stop) throw e; }
  throw e;
}
try { run(); } catch (e) {
  for (let e in items) { if (stop) throw e; }
  if (retry) throw e;
  for (e in items) { if (stop) throw e; }
  throw e;
}"#;
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.problem, None, "{lang:?}");
        let sites: Vec<_> = fp.error_facts.iter().map(|f| (f.line, f.kind)).collect();
        assert_eq!(
            sites,
            [
                (1, Catch),
                (2, Throw),
                (3, Rethrow),
                (4, Throw),
                (5, Throw),
                (7, Catch),
                (8, Throw),
                (9, Rethrow),
                (10, Throw),
                (11, Throw),
            ],
            "{lang:?}"
        );
    }
}

#[test]
fn nested_var_writes_survive_the_block_but_declarations_alone_do_not_write() {
    let src = r#"try { run(); } catch (e) {
  { var e; if (first) throw e; }
  { let e = replacement; if (second) throw e; }
  if (third) throw e;
  { var e = replacement; }
  throw e;
}
work().catch(e => {
  { var e; if (retry) throw e; }
  { var e = replacement; }
  throw e;
});"#;
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        let fp = extract_file(&mut ctx, lang, src.as_bytes());
        assert_eq!(fp.problem, None, "{lang:?}");
        let sites: Vec<_> = fp.error_facts.iter().map(|f| (f.line, f.kind)).collect();
        assert_eq!(
            sites,
            [
                (1, Catch),
                (2, Rethrow),
                (3, Throw),
                (4, Rethrow),
                (6, Throw),
                (8, Recovery),
                (9, Rethrow),
                (11, Throw),
            ],
            "{lang:?}"
        );
    }
}

#[test]
fn recovery_does_not_invent_sinks() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    for lang in LANGS {
        for src in [
            "try { throw bad; } catch (e) {",
            "Promise.reject(bad).catch(e => { recover(e); }",
        ] {
            let fp = extract_file(&mut ctx, lang, src.as_bytes());
            assert!(matches!(
                fp.problem,
                Some(ParseProblem::SyntaxErrors { first_line: 1, .. })
            ));
            assert!(fp.outcome.error_nodes);
            assert!(fp.error_facts.is_empty());
        }
    }
}
