mod inner;

pub use inner::Deep;

pub fn helper() -> u32 {
    inner::deep()
}

pub fn square(x: f64) -> f64 {
    x * x
}
