//! Calls on values (story #305): each function is one case.

use crate::shapes::circle::Circle;
use crate::shapes::Area;
use crate::util;

pub trait Named {
    fn name(&self) -> u32 {
        0
    }
}

impl Named for Circle {}

pub struct Square;

impl Square {
    pub fn new() -> Self {
        Square
    }
    pub fn side(&self) -> f64 {
        1.0
    }
    pub fn helper(&self) -> u32 {
        0
    }
    pub fn convert(&self) -> Circle {
        Circle::new(1.0)
    }
}

/// An inherent `area` beside its `Area` one: only the latter implements
/// the trait.
pub struct Tri;

impl Tri {
    pub fn area(&self, scale: f64) -> f64 {
        scale
    }
}

impl Area for Tri {
    fn area(&self) -> f64 {
        0.0
    }
}

impl Area for Square {
    fn area(&self) -> f64 {
        self.side()
    }
}

/// An inherent `impl` in another file than the type: `self` is a `Circle`.
impl Circle {
    pub fn twice(&self) -> f64 {
        self.radius() * 2.0
    }
}

pub struct Holder {
    pub c: Circle,
    pub any: Box<dyn Area>,
}

impl Holder {
    pub fn field_of_self(&self) -> f64 {
        self.c.radius()
    }
    pub fn through_trait_field(&self) -> f64 {
        self.any.area()
    }
}

pub fn param(c: &Circle) -> f64 {
    c.radius()
}

pub fn annotated() -> f64 {
    let c: Circle = make();
    c.radius()
}

pub fn constructed() -> f64 {
    let c = Circle::new(1.0);
    c.twice()
}

pub fn inherited(c: Circle) -> u32 {
    c.name()
}

pub fn through_trait(a: &dyn Area) -> f64 {
    a.area()
}

pub fn through_bound<T: Area>(t: T) -> f64 {
    t.area()
}

pub fn bound_twice() -> f64 {
    let x = Circle::new(1.0);
    let x = Square::new();
    x.side()
}

pub fn unknown_type(v: Unknown) -> f64 {
    v.side()
}

pub fn shadowed(c: Circle, list: Vec<Square>) -> f64 {
    for c in list {
        c.side();
    }
    c.radius()
}

/// A parameter named like the module `util`, which has a `helper` too:
/// `util.helper()` is the method, not `util::helper()`.
pub fn shadows_module(util: &Square) -> u32 {
    util.helper()
}

pub fn module_path() -> u32 {
    util::helper()
}

/// A typed `let` does not hold in its own value.
pub fn own_initialiser(c: Square) -> f64 {
    let c: Circle = c.convert();
    c.radius()
}

/// A typed `let` in a nested block does not reach the code after it.
pub fn inner_block(x: Square, flag: bool) -> f64 {
    if flag {
        let x: Circle = make();
        x.radius();
    }
    x.area()
}

fn make() -> Circle {
    Circle::new(2.0)
}

pub struct Unknown;
