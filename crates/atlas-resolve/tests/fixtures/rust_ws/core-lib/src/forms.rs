//! Call forms (bug #537): a method call (`x.f()`) is answered only by a
//! method that may take `self`; plain and path calls are not restricted.

mod caller;

/// A free function: never a method call's target.
pub fn tally() -> u32 {
    0
}

pub struct Meter;

impl Meter {
    /// An associated function with no `self`: never a method call's target.
    pub fn gauge() -> u32 {
        0
    }

    pub fn reading(&self) -> u32 {
        0
    }
}

/// A trait method with no body: it may take `self`.
pub trait Sampler {
    fn sample(&self) -> u32;
}
