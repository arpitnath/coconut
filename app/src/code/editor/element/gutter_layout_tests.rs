use super::{BAR_COLUMN_WIDTH, BLAME_GAP, BREAKPOINT_COLUMN_WIDTH, GutterLayout};

const CHAR: f32 = 8.;

#[test]
fn the_number_column_fits_a_breakpoint_dot_and_the_largest_number() {
    let digits_width = |max_line_number| {
        GutterLayout::new(max_line_number, CHAR, 0).number_width - BREAKPOINT_COLUMN_WIDTH
    };
    assert_eq!(digits_width(9), CHAR);
    assert_eq!(digits_width(10), 2. * CHAR);
    assert_eq!(digits_width(200), 3. * CHAR);
    assert_eq!(digits_width(1500), 4. * CHAR);
    assert_eq!(digits_width(0), CHAR);
}

#[test]
fn the_numbers_follow_the_change_bar_and_the_code_follows_the_numbers() {
    let layout = GutterLayout::new(200, CHAR, 0);
    assert_eq!(layout.number_x, BAR_COLUMN_WIDTH);
    assert_eq!(
        layout.width,
        BAR_COLUMN_WIDTH + BREAKPOINT_COLUMN_WIDTH + 3. * CHAR + 12.
    );
}

#[test]
fn the_blame_column_pushes_the_numbers_right() {
    let off = GutterLayout::new(200, CHAR, 0);
    let on = GutterLayout::new(200, CHAR, 10);
    assert_eq!(on.number_x - off.number_x, 10. * CHAR + BLAME_GAP);
    assert_eq!(on.width - off.width, on.blame_width);
}
