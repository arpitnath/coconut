//! Bracket matching from the syntax tree. A bracket inside a string or comment is plain text, not
//! a bracket token, so it never matches.
use std::ops::Range;

use arborium::tree_sitter::{Node, Tree};

/// Used when a language doesn't list its own pairs.
const DEFAULT_PAIRS: &[(char, char)] = &[('(', ')'), ('[', ']'), ('{', '}')];

/// Byte ranges of a bracket and its partner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BracketPair<T> {
    pub open: Range<T>,
    pub close: Range<T>,
}

/// The pair for the bracket starting at `offset`, or else the one ending there, so a cursor on
/// either side of a bracket finds it.
pub fn matching_bracket(
    tree: &Tree,
    offset: usize,
    pairs: &[(char, char)],
) -> Option<BracketPair<usize>> {
    let pairs = if pairs.iter().copied().any(is_pair) {
        pairs
    } else {
        DEFAULT_PAIRS
    };
    [Some(offset), offset.checked_sub(1)]
        .into_iter()
        .flatten()
        .find_map(|byte| pair_for_token_at(tree, byte, pairs))
}

fn pair_for_token_at(
    tree: &Tree,
    byte: usize,
    pairs: &[(char, char)],
) -> Option<BracketPair<usize>> {
    let token = tree.root_node().descendant_for_byte_range(byte, byte + 1)?;
    if token.child_count() > 0 || token.start_byte() != byte {
        return None;
    }
    let kind = single_char(token.kind())?;
    let (open, close) = pairs
        .iter()
        .copied()
        .filter(|pair| is_pair(*pair))
        .find(|(open, close)| kind == *open || kind == *close)?;
    let partner = if kind == open {
        partner_among_siblings(token, open, close, Direction::Forward)?
    } else {
        partner_among_siblings(token, close, open, Direction::Backward)?
    };
    let (open_node, close_node) = if kind == open {
        (token, partner)
    } else {
        (partner, token)
    };
    Some(BracketPair {
        open: open_node.byte_range(),
        close: close_node.byte_range(),
    })
}

enum Direction {
    Forward,
    Backward,
}

/// Walks the token's siblings away from it, skipping nested pairs of the same kind.
fn partner_among_siblings<'tree>(
    token: Node<'tree>,
    same: char,
    partner: char,
    direction: Direction,
) -> Option<Node<'tree>> {
    let step = |node: Node<'tree>| match direction {
        Direction::Forward => node.next_sibling(),
        Direction::Backward => node.prev_sibling(),
    };
    let mut depth = 0usize;
    let mut sibling = step(token);
    while let Some(node) = sibling {
        match single_char(node.kind()) {
            Some(kind) if kind == same => depth += 1,
            Some(kind) if kind == partner && depth == 0 => return Some(node),
            Some(kind) if kind == partner => depth -= 1,
            _ => {}
        }
        sibling = step(node);
    }
    None
}

/// Quotes are listed as pairs too, but an opening quote can't be told from a closing one.
fn is_pair((open, close): (char, char)) -> bool {
    open != close
}

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

#[cfg(test)]
#[path = "brackets_tests.rs"]
mod tests;
