use super::*;

#[test]
fn hung_after_two_timeouts_in_a_row() {
    assert!(!hung_after(0));
    assert!(!hung_after(1));
    assert!(hung_after(2));
    assert!(hung_after(5));
}
