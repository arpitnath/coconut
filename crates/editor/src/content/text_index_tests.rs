use string_offset::{ByteOffset, CharOffset};

use super::{
    byte_from_offset, byte_to_offset, from_offset, range_from_offsets, range_to_offsets, to_offset,
};

#[test]
fn text_indices_sit_one_before_buffer_offsets() {
    assert_eq!(to_offset(0), CharOffset::from(1));
    assert_eq!(from_offset(CharOffset::from(5)), 4);
    assert_eq!(
        range_to_offsets(2..4),
        CharOffset::from(3)..CharOffset::from(5)
    );
    assert_eq!(
        range_from_offsets(CharOffset::from(3)..CharOffset::from(5)),
        2..4
    );
}

#[test]
fn bytes_follow_the_same_rule() {
    assert_eq!(byte_to_offset(7), ByteOffset::from(8));
    assert_eq!(byte_from_offset(ByteOffset::from(8)), 7);
}

#[test]
fn the_block_marker_maps_to_the_first_character() {
    assert_eq!(from_offset(CharOffset::from(0)), 0);
    assert_eq!(byte_from_offset(ByteOffset::from(0)), 0);
}
