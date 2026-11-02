use super::shift_range;

#[test]
fn shift_range_follows_edits() {
    assert_eq!(shift_range(10..15, 20..20, 3), Some(10..15));
    assert_eq!(shift_range(10..15, 2..4, 0), Some(8..13));
    assert_eq!(shift_range(10..15, 10..10, 1), Some(11..16));
    assert_eq!(shift_range(10..15, 12..12, 2), Some(10..17));
    assert_eq!(shift_range(10..15, 8..12, 1), Some(8..12));
    assert_eq!(shift_range(10..15, 9..16, 0), None);
}
