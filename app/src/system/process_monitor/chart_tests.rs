use super::bar_span;
use crate::system::process_monitor::history::HISTORY_CAPACITY;

#[test]
fn the_newest_bar_touches_the_right_edge() {
    let (_, right) = bar_span(9, 10, 600.);
    assert_eq!(right, 600.);
}

#[test]
fn a_full_history_spans_the_chart_with_no_gaps() {
    let width = 713.;
    let spans: Vec<_> = (0..HISTORY_CAPACITY)
        .map(|index| bar_span(index, HISTORY_CAPACITY, width))
        .collect();

    assert_eq!(spans[0].0, 0.);
    assert_eq!(spans[HISTORY_CAPACITY - 1].1, width);
    for pair in spans.windows(2) {
        assert_eq!(pair[0].1, pair[1].0);
    }
}

#[test]
fn a_partial_history_fills_from_the_right() {
    assert_eq!(bar_span(0, 1, 1200.), (1190., 1200.));
}
