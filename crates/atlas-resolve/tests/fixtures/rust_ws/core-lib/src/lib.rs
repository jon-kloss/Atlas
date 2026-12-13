pub mod shapes;
mod util;
pub mod prelude;
mod cycle_a;
mod cycle_b;

pub use shapes::Shape;
pub use util::Deep;

pub fn version() -> u32 {
    util::helper()
}

pub fn probe() {
    cycle_a::missing();
    cycle_a::in_b();
}
