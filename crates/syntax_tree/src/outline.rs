//! A symbol outline computed from a file's `identifiers.scm` query: every `@definition.*`
//! capture becomes an item, nested by the syntax nodes that contain it.
use arborium::tree_sitter::{Parser, QueryCursor};
use languages::Language;
use streaming_iterator::StreamingIterator;

use crate::TextSlice;

/// A symbol found by the outline query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    pub name: String,
    /// The capture suffix, such as `fn`, `struct` or `class`; empty for a bare `@definition`.
    pub kind: String,
    /// 0-based line and char column of the name.
    pub line: usize,
    pub column: usize,
    /// 0-based line range of the whole declaration, end inclusive.
    pub lines: std::ops::RangeInclusive<usize>,
    /// Number of enclosing items.
    pub depth: usize,
    /// Name of the innermost enclosing item.
    pub container: Option<String>,
}

/// The outline of `text` in `language`, in document order; empty when the language has no
/// outline query or the text does not parse.
pub fn outline(language: &Language, text: &str) -> Vec<OutlineItem> {
    let Some(query) = language.symbols_query.as_ref() else {
        return Vec::new();
    };
    let mut parser = Parser::new();
    if parser.set_language(&language.grammar).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(text, None) else {
        return Vec::new();
    };
    let names = query.capture_names();
    let mut cursor = QueryCursor::new();
    let mut captures = cursor.captures(query, tree.root_node(), TextSlice(text.as_bytes()));
    let mut found: Vec<(OutlineItem, std::ops::Range<usize>)> = Vec::new();
    while let Some((matched, index)) = captures.next() {
        let capture = matched.captures[*index];
        let Some(kind) = names
            .get(capture.index as usize)
            .and_then(|name| name.strip_prefix("definition"))
        else {
            continue;
        };
        let node = capture.node;
        let declaration = node.parent().unwrap_or(node);
        let start = node.start_position();
        let line_text = text.lines().nth(start.row).unwrap_or("");
        let column = line_text
            .get(..start.column)
            .map_or(start.column, |prefix| prefix.chars().count());
        let item = OutlineItem {
            name: text[node.byte_range()].to_string(),
            kind: kind.trim_start_matches('.').to_string(),
            line: start.row,
            column,
            lines: declaration.start_position().row..=declaration.end_position().row,
            depth: 0,
            container: None,
        };
        if found
            .last()
            .is_some_and(|(last, _)| last.line == item.line && last.name == item.name)
        {
            continue;
        }
        found.push((item, declaration.byte_range()));
    }
    found.sort_by_key(|(_, range)| (range.start, std::cmp::Reverse(range.end)));
    let mut stack: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    found
        .into_iter()
        .map(|(mut item, range)| {
            while stack
                .last()
                .is_some_and(|(outer, _)| outer.end < range.end || outer.end <= range.start)
            {
                stack.pop();
            }
            item.depth = stack.len();
            item.container = stack.last().map(|(_, name)| name.clone());
            stack.push((range, item.name.clone()));
            item
        })
        .collect()
}

#[cfg(test)]
#[path = "outline_tests.rs"]
mod tests;
