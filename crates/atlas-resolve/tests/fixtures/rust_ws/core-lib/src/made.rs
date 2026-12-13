//! Bug #395: a type made inside a macro invocation, an inline module that
//! holds only `use` items, and a `#[path]` module that an inline module of
//! the same name as its folder re-exports.

macro_rules! wrap {
    ($($i:item)*) => { $($i)* };
}

wrap! {
    pub struct Made {
        pub n: u32,
    }
}

impl Made {
    pub fn new() -> Made {
        Made { n: 0 }
    }

    pub fn twice() -> u32 {
        Self::start() * 2
    }

    fn start() -> u32 {
        1
    }
}

pub mod sync {
    pub use crate::util::Deep;

    pub mod atomic {
        pub use crate::shapes::Shape;
    }

    pub use crate::util::helper;
}

#[path = "made/unix.rs"]
mod imp;

pub mod unix {
    pub use super::imp::*;
}

/// A type use of a symbol-less type gives no edge (only call paths reach it).
pub fn keep(m: &Made) -> u32 {
    m.n
}

pub fn make() -> u32 {
    let m = Made::new();
    sync::helper() + m.n + unix::from_file()
}
