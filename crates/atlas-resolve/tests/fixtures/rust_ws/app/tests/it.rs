use core_lib::shapes::Shape;

#[test]
fn it() {
    let _ = Shape::Dot;
    core_lib::version();
}

// Names only the binary crate defines: no edge (#496).
#[test]
fn names_of_the_binary() {
    let log = make_log();
    log.flush_bin_log();
    bin_only_helper();
}
