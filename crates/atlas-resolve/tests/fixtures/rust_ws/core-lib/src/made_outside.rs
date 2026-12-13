//! Bug #395, the negative case: `Circle` is a real type from another file,
//! so a local `impl Circle` block does not make it a type known only by its
//! `impl` blocks here; `Circle::new` still reaches the real type's method.

use crate::shapes::Circle;

impl Circle {
    pub fn extra(&self) -> f64 {
        0.0
    }
}

pub fn outside() -> f64 {
    let c = Circle::new(1.0);
    Circle::extra(&c) + c.radius()
}
