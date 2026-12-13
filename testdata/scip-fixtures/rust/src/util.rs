use crate::shape::{Circle, Shape};

macro_rules! double {
    ($e:expr) => {
        $e * 2.0
    };
}

pub fn total(shapes: &[Box<dyn Shape>]) -> f64 {
    shapes.iter().map(|s| s.area()).sum()
}

pub fn unit() -> f64 {
    let c = Circle { radius: double!(0.5) };
    c.area()
}
