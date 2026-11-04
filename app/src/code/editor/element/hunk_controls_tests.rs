use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::vec2f;

use super::{EDGE_MARGIN, bracket, top};

#[test]
fn the_controls_sit_on_the_first_line_of_a_visible_change() {
    assert_eq!(top(40., 100., 20.), 40.);
}

#[test]
fn the_controls_stay_on_screen_while_the_change_scrolls_off_the_top() {
    assert_eq!(top(-30., 100., 20.), 0.);
    assert_eq!(top(-90., 10., 20.), -10.);
}

#[test]
fn a_change_shorter_than_the_controls_keeps_them_on_its_first_line() {
    assert_eq!(top(40., 50., 20.), 40.);
}

#[test]
fn the_bracket_covers_the_whole_change_between_the_buttons_and_the_edge() {
    let [spine, top_end, bottom_end] = bracket(500., 40., 100.);
    assert_eq!(spine, RectF::new(vec2f(493., 40.), vec2f(2., 60.)));
    assert_eq!(top_end, RectF::new(vec2f(489., 40.), vec2f(6., 2.)));
    assert_eq!(bottom_end, RectF::new(vec2f(489., 98.), vec2f(6., 2.)));
    assert!(top_end.min_x() > 500. - EDGE_MARGIN);
}
