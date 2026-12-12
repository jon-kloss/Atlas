//! Crate docs.
use std::fmt;

/// A point.
pub struct Point<T> { x: T }

impl<T: fmt::Debug> Point<T> {
    pub fn new(x: T) -> Self {
        let s = "é😀\n";
        Point { x }
    }
}
