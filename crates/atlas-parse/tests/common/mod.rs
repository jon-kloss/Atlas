//! Shared by `py_refs.rs`, `js_refs.rs` and `ts_refs.rs`: extract one file
//! with references on and print its records as one line each, the form the
//! hand-written expected lists use.
#![allow(dead_code)]

use atlas_core::Lang;
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file};

pub fn extract(lang: Lang, src: &[u8]) -> FileParse {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.refs = true;
    extract_file(&mut ctx, lang, src)
}

fn scope(fp: &FileParse, s: Option<u32>) -> String {
    s.map_or("-".to_owned(), |i| fp.symbols[i as usize].qualified.clone())
}

/// `line form level module [names] in scope`; a name is `name` or
/// `name as alias`.
pub fn imports(fp: &FileParse) -> Vec<String> {
    fp.refs
        .imports
        .iter()
        .map(|i| {
            let names: Vec<String> = i
                .names
                .iter()
                .map(|n| match &n.alias {
                    Some(a) => format!("{} as {a}", n.name),
                    None => n.name.clone(),
                })
                .collect();
            format!(
                "{} {:?} {} {:?} [{}] in {}",
                i.line,
                i.form,
                i.level,
                i.module,
                names.join(", "),
                scope(fp, i.scope)
            )
        })
        .collect()
}

/// `line:col kind qualifier|name in scope`.
pub fn refs(fp: &FileParse) -> Vec<String> {
    fp.refs
        .refs
        .iter()
        .map(|r| {
            format!(
                "{}:{} {:?} {:?}|{} in {}",
                r.line,
                r.col,
                r.kind,
                r.qualifier,
                r.name,
                scope(fp, r.scope)
            )
        })
        .collect()
}

/// Every record's name is at its line and column in the source.
pub fn assert_positions(fp: &FileParse, src: &str) {
    let lines: Vec<&str> = src.split('\n').collect();
    for r in &fp.refs.refs {
        let line = lines[r.line as usize - 1];
        assert!(
            line.as_bytes()[r.col as usize..].starts_with(r.name.as_bytes()),
            "{}:{} {} not at its position in {line:?}",
            r.line,
            r.col,
            r.name
        );
    }
}
