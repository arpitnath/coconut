//! Finds every whole-word occurrence of the identifier under the cursor.

use std::ops::Range;

/// Keeps a very common word in a long file from flooding the editor with highlights.
const MAX_OCCURRENCES: usize = 1000;

/// Char ranges of each whole-word match of the word touching `cursor` (a char index into the
/// text). Empty when the cursor isn't on a word or the word appears only once.
pub fn word_occurrences(text: &str, cursor: usize) -> Vec<Range<usize>> {
    let chars: Vec<char> = text.chars().collect();
    let Some(word) = word_at(&chars, cursor) else {
        return Vec::new();
    };
    let word = &chars[word];

    let is_boundary = |index: usize| chars.get(index).is_none_or(|c| !is_word_char(*c));
    let mut found = Vec::new();
    for start in 0..chars.len().saturating_sub(word.len() - 1) {
        let end = start + word.len();
        if chars[start..end] == *word && (start == 0 || is_boundary(start - 1)) && is_boundary(end)
        {
            found.push(start..end);
            if found.len() == MAX_OCCURRENCES {
                break;
            }
        }
    }
    if found.len() < 2 {
        found.clear();
    }
    found
}

/// The word containing `cursor` or ending right before it.
fn word_at(chars: &[char], cursor: usize) -> Option<Range<usize>> {
    let is_word_at = |index: usize| chars.get(index).is_some_and(|c| is_word_char(*c));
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

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
#[path = "occurrences_tests.rs"]
mod tests;
