use crate::Shape;

#[test]
fn square_has_four_sides() {
    assert_eq!(Shape::new(4).sides, 4);
}
