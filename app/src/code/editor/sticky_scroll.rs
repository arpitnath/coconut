//! Sticky scroll: the headers of the functions and classes you're scrolled inside, pinned at
//! the top of the editor.

use std::ops::RangeInclusive;

/// Matches VS Code's default, so deep nesting doesn't cover the code.
pub const MAX_STICKY_LINES: usize = 5;

/// 0-based header lines to pin, outermost first, given the scopes around the top visible line.
/// A scope stays pinned only while some of its body is still visible below the pinned headers.
pub fn sticky_lines(scopes: &[RangeInclusive<usize>], top_line: usize) -> Vec<usize> {
    let mut lines = Vec::new();
    for scope in scopes {
        let first_visible = top_line + lines.len();
        if *scope.start() < first_visible && *scope.end() > first_visible {
            lines.push(*scope.start());
        }
        if lines.len() == MAX_STICKY_LINES {
            break;
        }
    }
    lines
}

#[cfg(test)]
#[path = "sticky_scroll_tests.rs"]
mod tests;
