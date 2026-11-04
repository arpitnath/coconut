use super::top;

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
