mod cli;

use serde::Serialize;
use shapes_lib::Deep;
use shapes_lib::Shape;
use std::collections::HashMap;

fn main() {
    let s = Shape::Dot;
    let _ = s.size();
    cli::run();
    let _ = shapes_lib::shapes::circle::Circle::new(1.0);
    let _d: Deep = Deep;
    let _m: HashMap<u8, u8> = HashMap::new();
    let _ = Vec::<u8>::new();
}

fn _ser<T: Serialize>(_: T) {}
