//! Marks drawn over the code on each line, worked out once per buffer change.

use super::indent_guides::IndentGuides;
use super::trailing_whitespace::TrailingWhitespace;

/// Each kind is `None` when its setting is off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineMarks {
    pub indent_guides: Option<IndentGuides>,
    pub trailing_whitespace: Option<TrailingWhitespace>,
}
