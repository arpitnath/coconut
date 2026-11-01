use super::match_label;

#[test]
fn match_label_counts_one_based() {
    assert_eq!(match_label(true, Some(2), 14), "3 of 14");
    assert_eq!(match_label(true, Some(0), 1), "1 of 1");
}

#[test]
fn match_label_without_selection_or_matches() {
    assert_eq!(match_label(false, None, 0), "");
    assert_eq!(match_label(true, None, 0), "No results");
    assert_eq!(match_label(true, Some(0), 0), "No results");
    assert_eq!(match_label(true, None, 1), "1 result");
    assert_eq!(match_label(true, None, 5), "5 results");
}
