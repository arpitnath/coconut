//! Spaces and tabs at the ends of lines: where to mark them, and removing them on save.

use std::ops::Range;

/// One space or tab at the end of a line, in visual columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WhitespaceMark {
    pub column: usize,
    /// A tab spans to the next tab stop; a space is one column.
    pub width: usize,
    pub is_tab: bool,
}

/// The trailing whitespace on every line of a buffer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrailingWhitespace {
    lines: Vec<Vec<WhitespaceMark>>,
}

impl TrailingWhitespace {
    pub fn new(text: &str, tab_size: usize) -> Self {
        Self {
            lines: text
                .split('\n')
                .map(|line| line_marks(line, tab_size))
                .collect(),
        }
    }

    /// Empty for lines without trailing whitespace, or past the end of the buffer.
    pub fn marks(&self, line: usize) -> &[WhitespaceMark] {
        self.lines.get(line).map_or(&[], Vec::as_slice)
    }
}

/// Char ranges of the spaces and tabs at the ends of lines, in order, for removing on save.
pub fn trailing_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut line_start = 0;
    for line in text.split('\n') {
        let line_chars = line.chars().count();
        // Spaces and tabs are one byte each, so the byte count is also the char count.
        let trailing = line.len() - line.trim_end_matches(is_trailing_whitespace).len();
        if trailing > 0 {
            let end = line_start + line_chars;
            ranges.push(end - trailing..end);
        }
        line_start += line_chars + 1;
    }
    ranges
}

fn line_marks(line: &str, tab_size: usize) -> Vec<WhitespaceMark> {
    if !line.ends_with(is_trailing_whitespace) {
        return Vec::new();
    }
    let content_end = line.trim_end_matches(is_trailing_whitespace).len();
    let mut column = 0;
    let mut marks = Vec::new();
    for (index, character) in line.char_indices() {
        let width = if character == '\t' {
            tab_size - column % tab_size
        } else {
            1
        };
        if index >= content_end {
            marks.push(WhitespaceMark {
                column,
                width,
                is_tab: character == '\t',
            });
        }
        column += width;
    }
    marks
}

fn is_trailing_whitespace(character: char) -> bool {
    character == ' ' || character == '\t'
}

#[cfg(test)]
#[path = "trailing_whitespace_tests.rs"]
mod tests;
