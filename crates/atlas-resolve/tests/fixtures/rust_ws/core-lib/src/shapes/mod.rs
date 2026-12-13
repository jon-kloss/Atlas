pub mod circle;

pub use self::circle::Circle;

pub trait Area {
    fn area(&self) -> f64;
}

pub enum Shape {
    Round(Circle),
    Dot,
}

impl Shape {
    pub fn size(&self) -> f64 {
        match self {
            Shape::Round(c) => c.area(),
            Shape::Dot => 0.0,
        }
    }
}
