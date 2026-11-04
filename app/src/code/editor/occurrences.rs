//! Finds every whole-word occurrence of the identifier under the cursor.

use std::ops::Range;

/// Keeps a very common word in a long file from flooding the editor with highlights.
const MAX_OCCURRENCES: usize = 1000;

/// The word containing `cursor` or ending right before it. `char_at` gives the character after a
/// position, or `None` past either end, so only the characters next to the cursor are read.
pub fn word_at(cursor: usize, char_at: impl Fn(usize) -> Option<char>) -> Option<Range<usize>> {
    let is_word_at = |index: usize| char_at(index).is_some_and(is_word_char);
    let touches_word = is_word_at(cursor) || (cursor > 0 && is_word_at(cursor - 1));
    if !touches_word {
        return None;
    }
    let mut start = cursor;
    while start > 0 && is_word_at(start - 1) {
        start -= 1;
    }
    let mut end = cursor;
    while is_word_at(end) {
        end += 1;
    }
    (start < end).then_some(start..end)
}

/// Char ranges of each whole-word match of `word` in `text`. Empty when it appears only once.
pub fn word_occurrences(text: &str, word: &str) -> Vec<Range<usize>> {
    if word.is_empty() {
        return Vec::new();
    }
    let is_boundary = |c: Option<char>| c.is_none_or(|c| !is_word_char(c));
    let word_chars = word.chars().count();
    let mut found = Vec::new();
    // Matches come back as byte offsets, so chars are counted on from the previous match.
    let (mut counted_bytes, mut counted_chars) = (0, 0);
    // A match starting inside an earlier one is never a whole word, so skipping overlaps is safe.
    for (start, _) in text.match_indices(word) {
        let end = start + word.len();
        if !is_boundary(text[..start].chars().next_back())
            || !is_boundary(text[end..].chars().next())
        {
            continue;
        }
        counted_chars += text[counted_bytes..start].chars().count();
        counted_bytes = start;
        found.push(counted_chars..counted_chars + word_chars);
        if found.len() == MAX_OCCURRENCES {
            break;
        }
    }
    if found.len() < 2 {
        found.clear();
    }
    found
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
#[path = "occurrences_tests.rs"]
mod tests;
