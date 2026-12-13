//! Language-neutral reference behaviour: determinism across thread counts,
//! and languages without a references query yet.

use std::path::Path;
use std::sync::Mutex;

use atlas_core::Lang;
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file, parse_each_refs};
use atlas_walk::{WalkOptions, walk};

fn run(root: &Path, threads: usize, q: &Queries) -> Vec<Option<FileParse>> {
    let files = walk(&WalkOptions::new(root)).files;
    let out = Mutex::new(vec![None; files.len()]);
    parse_each_refs(&files, root, threads, q, &|i, fp| {
        out.lock().unwrap()[i] = Some(fp);
    })
    .unwrap();
    out.into_inner().unwrap()
}

#[test]
fn same_references_on_every_run_and_thread_count() {
    let q = Queries::new().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let one = run(root, 1, &q);
    let four = run(root, 4, &q);
    let again = run(root, 4, &q);
    assert_eq!(one, four);
    assert_eq!(four, again);
    let refs: usize = one.iter().flatten().map(|f| f.refs.refs.len()).sum();
    let imports: usize = one.iter().flatten().map(|f| f.refs.imports.len()).sum();
    assert!(
        refs > 1_000 && imports > 50,
        "{refs} references, {imports} imports"
    );
}

#[test]
fn symbols_do_not_change_with_references_and_the_fingerprint_does() {
    let q = Queries::new().unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut seen = 0;
    let mut with_refs = std::collections::HashSet::new();
    for sub in ["js", "ts", "py"] {
        for e in std::fs::read_dir(dir.join(sub)).unwrap() {
            let path = e.unwrap().path();
            let lang = Lang::from_path(&path);
            if !matches!(
                lang,
                Lang::JavaScript | Lang::TypeScript | Lang::Tsx | Lang::Python
            ) {
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            let mut off = ThreadCtx::new(&q);
            let mut on = ThreadCtx::new(&q);
            on.refs = true;
            let a = extract_file(&mut off, lang, &bytes);
            let mut b = extract_file(&mut on, lang, &bytes);
            assert!(a.refs.imports.is_empty() && a.refs.refs.is_empty());
            if !b.refs.imports.is_empty() || !b.refs.refs.is_empty() {
                with_refs.insert(lang);
            }
            b.refs = Default::default();
            assert_eq!(a, b, "{}", path.display());
            assert!(q.extracts_refs(lang));
            assert_ne!(q.fingerprint(lang), q.fingerprint_with_refs(lang));
            seen += 1;
        }
    }
    assert!(seen >= 10, "{seen} fixtures");
    assert_eq!(with_refs.len(), 4, "{with_refs:?}");
}
