//! The core library.

pub mod checks;

/// A shape.
pub struct Shape {
    pub sides: u32,
}

impl Shape {
    pub fn new(sides: u32) -> Self {
        Shape { sides }
    }

    pub fn area(&self) -> u32 {
        // Not really an area.
        self.sides * 2
    }
}

fn helper() -> u32 {
    1
}

fn helper() -> u32 {
    2
}

/// Added for the golden fixture.
pub trait Named {
    fn name(&self) -> String;
}

pub enum Color {
    Red,
    Green,
}
