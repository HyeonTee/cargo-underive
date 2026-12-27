use fixture_targets::Money;

#[test]
fn money_is_compared() {
    // `assert_eq!` needs `PartialEq` and `Debug`.
    assert_eq!(Money(1), Money(1));
}
