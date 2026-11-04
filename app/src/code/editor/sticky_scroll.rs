//! Sticky scroll: the headers of the functions and classes you're scrolled inside, pinned at
//! the top of the editor.

use std::ops::RangeInclusive;

/// Matches VS Code's default, so deep nesting doesn't cover the code.
pub const MAX_STICKY_LINES: usize = 5;

/// 0-based header lines to pin, outermost first. `slot_line(depth)` is the line under the top
/// edge of the pinned row at that depth. `scopes_past(line)` gives the scopes, outermost first,
/// that start on or before `line` and carry on below it.
///
/// A header pins as soon as it reaches its row and unpins once its scope's last line has scrolled
/// under that row, so a sibling arriving next takes over the same row.
pub fn sticky_lines(
    slot_line: impl Fn(usize) -> usize,
    scopes_past: impl Fn(usize) -> Vec<RangeInclusive<usize>>,
) -> Vec<usize> {
    let mut lines = Vec::new();
    while lines.len() < MAX_STICKY_LINES {
        let depth = lines.len();
        let scopes = scopes_past(slot_line(depth));
        let still_inside_pinned = scopes
            .iter()
            .zip(&lines)
            .all(|(scope, line)| scope.start() == line);
        match scopes.get(depth) {
            Some(scope) if still_inside_pinned => lines.push(*scope.start()),
            _ => break,
        }
    }
    lines
}

#[cfg(test)]
#[path = "sticky_scroll_tests.rs"]
mod tests;
