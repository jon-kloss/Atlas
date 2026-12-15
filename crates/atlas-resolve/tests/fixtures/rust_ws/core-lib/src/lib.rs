pub mod shapes;
mod util;
pub mod prelude;
mod cycle_a;
mod cycle_b;
pub mod receivers;
pub mod chains;
pub mod made;
pub mod made_outside;
pub mod local_items;
pub mod forms;

macro_rules! cfg_hidden {
    ($($i:item)*) => { $($i)* };
}

cfg_hidden! {
    mod hidden;
}

pub use shapes::Shape;
pub use util::Deep;

pub fn version() -> u32 {
    util::helper()
}

pub fn probe() {
    cycle_a::missing();
    cycle_a::in_b();
    hidden::found();
}

// Bug #548: `flags` re-exports `parse` from its own child module of the same
// name.
pub mod flags;

pub fn run_flags() {
    flags::parse();
}
