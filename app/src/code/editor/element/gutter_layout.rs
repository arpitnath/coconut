//! Where each column of the editor gutter sits, from left to right: the change bar, the blame
//! column when it is on, space for a breakpoint dot, line numbers, then a gap before the code.

/// Room for the change bar at its widest, since it widens on hover.
pub const BAR_COLUMN_WIDTH: f32 = 7.;
/// Room between the change bar and the line numbers for a breakpoint dot.
pub const BREAKPOINT_COLUMN_WIDTH: f32 = 14.;
/// Space between the blame text and the line numbers.
pub const BLAME_GAP: f32 = 12.;
/// Space between the line numbers and the code.
const CODE_GAP: f32 = 12.;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GutterLayout {
    /// The left edge of the blame column, which is `blame_width` wide, gap included.
    pub blame_x: f32,
    pub blame_width: f32,
    /// The left edge of the breakpoint column.
    pub number_x: f32,
    /// The breakpoint column plus the largest line number. Numbers are right-aligned in it.
    pub number_width: f32,
    /// Width of one character of code.
    pub char_width: f32,
    pub width: f32,
}

impl GutterLayout {
    /// `blame_chars` is how many characters the blame column holds, or 0 when it is off.
    pub fn new(max_line_number: usize, char_width: f32, blame_chars: usize) -> Self {
        let blame_x = BAR_COLUMN_WIDTH;
        let blame_width = if blame_chars == 0 {
            0.
        } else {
            blame_chars as f32 * char_width + BLAME_GAP
        };
        let number_x = blame_x + blame_width;
        let number_width =
            BREAKPOINT_COLUMN_WIDTH + digit_count(max_line_number) as f32 * char_width;
        Self {
            blame_x,
            blame_width,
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
