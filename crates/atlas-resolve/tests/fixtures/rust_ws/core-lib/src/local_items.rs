//! Items declared inside function bodies, and calls written `Trait::m(x)`
//! (bug #414).

use crate::receivers::Square;
use crate::shapes::Area;

pub struct Op<T>(T);

impl<T> Op<T> {
    pub fn start(t: T) -> Self {
        Op(t)
    }
}

pub struct Rename;

/// A type alias declared in the body, used only as a call's qualifier.
pub fn local_alias() {
    type RenameOp = Op<Rename>;
    let _ = RenameOp::start(Rename);
}

/// A trait declared in the body, implemented for a type from outside the
/// workspace (a primitive here) and called as `Trait::m(x)`.
pub fn local_trait() -> u32 {
    trait Probe {
        fn probe(&self) -> u32;
    }

    impl Probe for u8 {
        fn probe(&self) -> u32 {
            1
        }
    }

    Probe::probe(&1u8)
}

/// A workspace trait called as `Trait::m(x)`: the trait's method, and each
/// implementation at Possible.
pub fn qualified_trait_call(s: &Square) -> f64 {
    Area::area(s)
}
