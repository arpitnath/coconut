//! Where each column of the editor gutter sits, from left to right: the change bar, space for a
//! breakpoint dot, line numbers, then a gap before the code.

/// Room for the change bar at its widest, since it widens on hover.
pub const BAR_COLUMN_WIDTH: f32 = 7.;
/// Room between the change bar and the line numbers for a breakpoint dot.
pub const BREAKPOINT_COLUMN_WIDTH: f32 = 14.;
/// Space between the line numbers and the code.
const CODE_GAP: f32 = 12.;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GutterLayout {
    /// The left edge of the breakpoint column.
    pub number_x: f32,
    /// The breakpoint column plus the largest line number. Numbers are right-aligned in it.
    pub number_width: f32,
    /// Width of one character of code.
    pub char_width: f32,
    pub width: f32,
}

impl GutterLayout {
    pub fn new(max_line_number: usize, char_width: f32) -> Self {
        let number_x = BAR_COLUMN_WIDTH;
        let number_width =
            BREAKPOINT_COLUMN_WIDTH + digit_count(max_line_number) as f32 * char_width;
        Self {
            number_x,
            number_width,
            char_width,
            width: number_x + number_width + CODE_GAP,
        }
    }
}

fn digit_count(number: usize) -> usize {
    number.checked_ilog10().unwrap_or(0) as usize + 1
}

#[cfg(test)]
#[path = "gutter_layout_tests.rs"]
mod tests;
