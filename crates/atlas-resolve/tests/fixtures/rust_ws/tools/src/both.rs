//! Declared by the library and the binary (bug #537): built in the library
//! too, it sees no item only the binary has.

pub fn in_both() {
    cmd_only();
    t();
}
