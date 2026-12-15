mod support {
    pub mod shared;
}

pub struct OnlyInFirst;

pub fn first_only() -> u32 {
    0
}

#[test]
fn first() {
    support::shared::shared_helper(OnlyInFirst);
}
