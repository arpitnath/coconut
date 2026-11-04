use std::ops::RangeInclusive;

use super::{MAX_STICKY_LINES, sticky_lines};

/// Pins headers for an editor scrolled so `top_line` is under the first row, with every line one
/// row tall.
fn pinned(scopes: &[RangeInclusive<usize>], top_line: usize) -> Vec<usize> {
    sticky_lines(
        |depth| top_line + depth,
        |line| {
            scopes
                .iter()
                .filter(|scope| *scope.start() <= line && *scope.end() > line)
                .cloned()
                .collect()
        },
    )
}

#[test]
fn headers_of_enclosing_scopes_are_pinned_outermost_first() {
    assert_eq!(pinned(&[0..=40, 10..=30], 15), vec![0, 10]);
}

#[test]
fn a_header_pins_as_soon_as_it_reaches_its_row() {
    // The class header is pinned in the first row, so the method header pins once it reaches the
    // second row.
    let scopes = [0..=40, 5..=20];
    assert_eq!(pinned(&scopes, 3), vec![0]);
    assert_eq!(pinned(&scopes, 4), vec![0, 5]);
}

#[test]
fn a_sibling_takes_over_the_row_when_it_arrives() {
    let scopes = [0..=40, 5..=10, 12..=20];
    assert_eq!(pinned(&scopes, 8), vec![0, 5]);
    // The first method's closing line is under the second row now.
    assert_eq!(pinned(&scopes, 9), vec![0]);
    assert_eq!(pinned(&scopes, 11), vec![0, 12]);
}

#[test]
fn nothing_is_pinned_at_the_top_level() {
    assert!(pinned(&[], 3).is_empty());
}

#[test]
fn deep_nesting_is_capped() {
    let scopes: Vec<_> = (0..10).map(|depth| depth..=100 - depth).collect();
    assert_eq!(pinned(&scopes, 50).len(), MAX_STICKY_LINES);
}
