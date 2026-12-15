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

    /// Named like a std method: found by name alone for a receiver of
    /// unknown type, it is Possible.
    pub fn len(&self) -> usize {
        0
    }
}

/// A type with no `len`: a receiver of this type is typed.
pub struct Gauge;

/// A trait method with no body: it may take `self`.
pub trait Sampler {
    fn sample(&self) -> u32;
}
