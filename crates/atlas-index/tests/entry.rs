//! The entry refuses a root that is not a folder, for every caller.

use std::sync::atomic::AtomicBool;

use atlas_core::AtlasError;
use atlas_graph::Store;
use atlas_index::{IndexOptions, index_cold};

#[test]
fn a_file_given_as_the_root_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("lib.rs");
    std::fs::write(&file, b"fn f() {}\n").unwrap();
    let mut store = Store::in_memory().unwrap();
    let err = index_cold(
        &IndexOptions::new(&file),
        &mut store,
        &|_| {},
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(
        matches!(&err, AtlasError::Invalid(m) if m.contains("not a folder")),
        "{err:?}"
    );
}
