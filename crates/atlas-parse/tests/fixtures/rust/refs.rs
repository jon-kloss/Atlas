//! Reference fixture: every expected record is written out in tests/rust_refs.rs.
use std::collections::HashMap;
use std::io::{self, Write as _};
use crate::a::{b, c::{d, e as f}, *};
pub use super::g::h;
pub(crate) use k::*;
mod m;
mod inline {}
extern crate alloc as heap;

pub struct Point<T> {
    x: T,
    map: HashMap<String, u32>,
}

trait Shape: fmt::Debug + Clone {}

impl<T: Copy> Shape for Point<T> {}

impl<T> Point<T> {
    pub fn new(x: T) -> Self {
        let p = Point { x, map: HashMap::new() };
        p.helper::<u8>(io::stdout());
        self::free(p.x as i64);
        println!("{}", hidden());
        p
    }
}

fn free(n: i64) -> Option<Box<dyn Write>> {
    use std::fmt;
    let _ = fmt::format(format_args!("{n}"));
    None
}
