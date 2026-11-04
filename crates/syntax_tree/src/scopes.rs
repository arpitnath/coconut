//! The functions, classes and similar blocks that enclose a line, for sticky scroll.
//!
//! Grammars name their nodes differently, so scopes are recognised by common words in the node
//! kind (`function_item`, `class_declaration`, `impl_item`, ...) rather than by a per-language
//! query. That keeps every language with a grammar working.

use std::ops::RangeInclusive;

use arborium::tree_sitter::{Point, Tree};

/// Node kinds containing one of these words are scopes worth pinning.
const SCOPE_WORDS: &[&str] = &[
    "function",
    "method",
    "class",
    "impl",
    "trait",
    "interface",
    "struct",
    "enum",
    "module",
    "namespace",
];
/// Kinds that contain a scope word but are uses or parts of one, not declarations.
const NOT_SCOPE_WORDS: &[&str] = &[
    "call",
    "struct_expression",
    "type",
    "parameter",
    "argument",
    "field",
    "clause",
];

/// 0-based line ranges of the scopes around `line`, outermost first. Only scopes that start
/// before `line` count, since a scope starting on it is already in view. When several nodes start
/// on the same line, such as a class and its body, only the outermost is kept.
pub fn enclosing_scopes(tree: &Tree, line: usize) -> Vec<RangeInclusive<usize>> {
    let point = Point {
        row: line,
        column: 0,
    };
    let Some(mut node) = tree.root_node().descendant_for_point_range(point, point) else {
        return Vec::new();
    };

    let mut scopes = Vec::new();
    loop {
        let (start, end) = (node.start_position().row, node.end_position().row);
        if start < line && end > start && is_scope(node.kind()) {
            scopes.push(start..=end);
        }
        match node.parent() {
            Some(parent) => node = parent,
            None => break,
        }
    }
    scopes.reverse();
    scopes.dedup_by_key(|scope| *scope.start());
    scopes
}

fn is_scope(kind: &str) -> bool {
    SCOPE_WORDS.iter().any(|word| kind.contains(word))
        && !NOT_SCOPE_WORDS.iter().any(|word| kind.contains(word))
}

#[cfg(test)]
#[path = "scopes_tests.rs"]
mod tests;
