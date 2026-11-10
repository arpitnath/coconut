//! Moving between buffer offsets and positions in the buffer's plain text.
//!
//! Buffer offset 0 is the first block marker, so the first character sits at offset 1. The plain
//! text from [`Buffer::text`](super::buffer::Buffer::text), the render model and syntax trees all
//! count from 0 instead, so every conversion is a shift by one.

use std::ops::Range;

use string_offset::{ByteOffset, CharOffset};

/// The buffer offset of the character at `index` in the plain text.
pub fn to_offset(index: usize) -> CharOffset {
    CharOffset::from(index + 1)
}

/// The plain-text index of the character at a buffer offset. Offset 0 maps to the first
/// character.
pub fn from_offset(offset: CharOffset) -> usize {
    offset.as_usize().saturating_sub(1)
}

pub fn range_to_offsets(range: Range<usize>) -> Range<CharOffset> {
    to_offset(range.start)..to_offset(range.end)
}

pub fn range_from_offsets(range: Range<CharOffset>) -> Range<usize> {
    from_offset(range.start)..from_offset(range.end)
}

/// The buffer byte offset of byte `index` in the plain text.
pub fn byte_to_offset(index: usize) -> ByteOffset {
    ByteOffset::from(index + 1)
}

/// The plain-text byte index of a buffer byte offset. Offset 0 maps to the first byte.
pub fn byte_from_offset(offset: ByteOffset) -> usize {
    offset.as_usize().saturating_sub(1)
}

#[cfg(test)]
#[path = "text_index_tests.rs"]
mod tests;
