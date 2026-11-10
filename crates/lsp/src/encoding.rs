//! LSP positions count UTF-16 code units; the editor counts chars. They differ only for
//! characters outside the Basic Multilingual Plane, such as emoji, which are two units and one
//! char, so every column that crosses the protocol boundary goes through these two functions.

pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// How many chars of `text` the first `units` UTF-16 code units cover. Clamps to the text; a
/// position inside a surrogate pair rounds up to the following char.
pub fn chars_for_utf16(text: &str, units: usize) -> usize {
    let mut seen = 0;
    let mut chars = 0;
    for ch in text.chars() {
        if seen >= units {
            break;
        }
        seen += ch.len_utf16();
        chars += 1;
    }
    chars
}

#[cfg(test)]
#[path = "encoding_tests.rs"]
mod tests;
