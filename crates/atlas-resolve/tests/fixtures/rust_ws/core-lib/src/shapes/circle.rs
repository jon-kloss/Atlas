use super::super::util::square;
use super::Area;

pub struct Circle {
    pub r: f64,
}

impl Circle {
    pub fn new(r: f64) -> Self {
        Circle { r }
    }

    pub fn radius(&self) -> f64 {
        self.r
    }
}

impl Area for Circle {
    fn area(&self) -> f64 {
        square(self.r) * 3.0
    }
}
