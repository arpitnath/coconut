use super::{MAX_STICKY_LINES, sticky_lines};

#[test]
fn headers_of_enclosing_scopes_are_pinned_outermost_first() {
    assert_eq!(sticky_lines(&[0..=40, 10..=30], 15), vec![0, 10]);
}

#[test]
fn a_scope_ending_under_the_pinned_headers_is_dropped() {
    // With the outer header pinned, line 11 is the first one visible, which is the inner scope's
    // last line, so it no longer needs pinning.
    assert_eq!(sticky_lines(&[0..=40, 5..=11], 10), vec![0]);
}

#[test]
fn nothing_is_pinned_at_the_top_level() {
    assert!(sticky_lines(&[], 3).is_empty());
}

#[test]
fn deep_nesting_is_capped() {
    let scopes: Vec<_> = (0..10).map(|depth| depth..=100 - depth).collect();
    assert_eq!(sticky_lines(&scopes, 50).len(), MAX_STICKY_LINES);
}
