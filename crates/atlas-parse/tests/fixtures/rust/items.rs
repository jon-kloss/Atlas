//! Fixture for tests/rust_symbols.rs: every construct the Rust extraction
//! handles. Not compiled.

/// A unit struct.
pub struct Unit;

/// A struct with fields.
/// Two lines of doc.
#[derive(Debug)]
pub(crate) struct Point {
    x: i32,
    y: i32,
}

pub struct Pair(u8, u8);

pub union Bits {
    a: u32,
    b: f32,
}

enum Color {
    Red,
    Green,
}

/** Block doc. */
pub trait Shape {
    const SIDES: u32;
    fn area(&self) -> f64;
    fn name(&self) -> String {
        String::new()
    }
}

pub type Alias = Point;

pub const MAX: u32 = 10;
static mut COUNTER: u32 = 0;

impl Point {
    pub fn new(x: i32, y: i32) -> Self {
        Point { x, y }
    }

    fn norm(&self) -> i32 {
        fn helper(v: i32) -> i32 {
            v * v
        }
        helper(self.x) + helper(self.y)
    }
}

impl Shape for Point {
    const SIDES: u32 = 0;
    fn area(&self) -> f64 {
        0.0
    }
}

impl<T> From<T> for Pair {
    fn from(_: T) -> Self {
        Pair(0, 0)
    }
}

impl Remote {
    fn elsewhere() {}
}

pub fn free(
    a: u8,
    b: u8,
) -> u8 {
    a + b
}

#[cfg(unix)]
fn platform() {}

#[cfg(windows)]
fn platform() {}

pub mod outer {
    pub struct Inner;

    impl Inner {
        pub fn go() {}
    }

    mod deeper {
        pub fn leaf() {}
    }
}

mod declared;

macro_rules! make {
    () => {
        fn generated() {}
    };
}

make!();

#[test]
fn top_level_test() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn helper() {}

    #[tokio::test]
    async fn async_case() {}
}

extern "C" {
    fn c_side();
}
