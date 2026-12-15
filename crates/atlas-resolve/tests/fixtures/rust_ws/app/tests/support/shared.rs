//! Declared as a module by two test crates (bug #537): it sees what both
//! give it, not the items of one of them.

pub fn shared_helper(_: OnlyInFirst) -> u32 {
    first_only()
}
