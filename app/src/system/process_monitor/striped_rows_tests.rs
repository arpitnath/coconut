use super::stripe_bands;

#[test]
fn stripes_cover_odd_rows_of_the_viewport() {
    assert_eq!(stripe_bands(0., 20., 80.), vec![(20., 20.), (60., 20.)]);
}

#[test]
fn stripes_keep_their_row_when_scrolled_by_a_whole_row() {
    assert_eq!(stripe_bands(1., 20., 40.), vec![(0., 20.)]);
}

#[test]
fn stripes_are_clipped_to_the_viewport_while_scrolling() {
    assert_eq!(stripe_bands(0.5, 20., 60.), vec![(10., 20.), (50., 10.)]);
    assert_eq!(stripe_bands(1.5, 20., 20.), vec![(0., 10.)]);
}
