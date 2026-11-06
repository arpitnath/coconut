//! Indent guides: the faint vertical lines at each indentation level.

use std::cmp::Reverse;
use std::ops::{Range, RangeInclusive};

/// Indent steps wider than this are alignment, not indentation.
const MAX_UNIT: usize = 8;

/// Indentation of every line in a buffer, measured in indent units.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndentGuides {
    /// How many guides to draw on each line. Blank lines borrow from their neighbours so guides
    /// run through gaps in a block.
    levels: Vec<usize>,
    /// The width of one indent unit, in columns.
    unit_columns: usize,
}

/// The guide to highlight: the one for the block the cursor is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveGuide {
    pub level: usize,
    pub lines: Range<usize>,
}

impl IndentGuides {
    /// Uses the file's own indent width when it has one, so a 2-space file in a language that
    /// defaults to 4 still gets a guide per level.
    pub fn new(text: &str, default_unit_columns: usize, tab_size: usize) -> Self {
        let columns: Vec<Option<usize>> = text
            .split('\n')
            .map(|line| indent_columns(line, tab_size))
            .collect();
        let unit_columns = detect_unit(&columns).unwrap_or(default_unit_columns).max(1);
        let indents: Vec<Option<usize>> = columns
            .iter()
            .map(|columns| columns.map(|columns| columns / unit_columns))
            .collect();
        Self {
            levels: fill_blank_lines(&indents),
            unit_columns,
        }
    }

    /// The number of guides on a line, or 0 past the end of the buffer.
    pub fn level(&self, line: usize) -> usize {
        self.levels.get(line).copied().unwrap_or(0)
    }

    pub fn unit_columns(&self) -> usize {
        self.unit_columns
    }

    /// The innermost block around the cursor. A line that opens a block (the next line is
    /// deeper) counts as part of that block, so its guide lights up too.
    pub fn active_guide(&self, cursor_line: usize) -> Option<ActiveGuide> {
        let current = self.level(cursor_line);
        let next = self.level(cursor_line + 1);
        let (level, start) = if next > current {
            (current, cursor_line + 1)
        } else {
            (current.checked_sub(1)?, cursor_line)
        };

        let inside = |line: usize| self.level(line) > level;
        let mut first = start;
        while first > 0 && inside(first - 1) {
            first -= 1;
        }
        let mut end = start;
        while end < self.levels.len() && inside(end) {
            end += 1;
        }
        (end > first).then_some(ActiveGuide {
            level,
            lines: first..end,
        })
    }
}

/// Leading whitespace width in columns, or `None` for a blank line.
fn indent_columns(line: &str, tab_size: usize) -> Option<usize> {
    let mut columns = 0;
    for character in line.chars() {
        match character {
            ' ' => columns += 1,
            '\t' => columns += tab_size - columns % tab_size,
            '\r' => {}
            _ => return Some(columns),
        }
    }
    None
}

/// Guesses the indent width from how far lines step in when a block opens. Only increases count,
/// since a block's end can drop several levels at once. Ties go to the smaller step.
fn detect_unit(columns: &[Option<usize>]) -> Option<usize> {
    let mut counts = [0usize; MAX_UNIT + 1];
    let mut previous = 0;
    for &indent in columns.iter().flatten() {
        let step = indent.saturating_sub(previous);
        if (1..=MAX_UNIT).contains(&step) {
            counts[step] += 1;
        }
        previous = indent;
    }

    let most_common = |steps: RangeInclusive<usize>| {
        steps
            .filter(|step| counts[*step] > 0)
            .max_by_key(|step| (counts[*step], Reverse(*step)))
    };
    let best = most_common(1..=MAX_UNIT)?;
    // One-space steps also come from comment continuations like ` * `, so they only win when no
    // wider step comes close.
    if best == 1
        && let Some(wider) = most_common(2..=MAX_UNIT)
        && counts[wider] * 2 >= counts[1]
    {
        return Some(wider);
    }
    Some(best)
}

/// A blank line takes the smaller indent of the nearest non-blank lines above and below.
fn fill_blank_lines(indents: &[Option<usize>]) -> Vec<usize> {
    let mut above = None;
    let mut levels = Vec::with_capacity(indents.len());
    for indent in indents {
        if indent.is_some() {
            above = *indent;
        }
        levels.push(indent.or(above));
    }

    let mut below = None;
    for (level, indent) in levels.iter_mut().zip(indents).rev() {
        match indent {
            Some(indent) => below = Some(*indent),
            None => *level = level.zip(below).map(|(above, below)| above.min(below)),
        }
    }
    levels.into_iter().map(Option::unwrap_or_default).collect()
}

#[cfg(test)]
#[path = "indent_guides_tests.rs"]
mod tests;
