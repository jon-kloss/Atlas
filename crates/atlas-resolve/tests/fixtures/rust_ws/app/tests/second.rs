mod support {
    pub mod shared;
}

#[test]
fn second() {
    support::shared::shared_helper(());
}
