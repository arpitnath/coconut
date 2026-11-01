use super::{chars_for_utf16, utf16_len};

#[test]
fn ascii_and_bmp_text_count_one_unit_per_char() {
    assert_eq!(utf16_len("hello"), 5);
    assert_eq!(utf16_len("héllo 中文"), 8);
    assert_eq!(chars_for_utf16("héllo 中文", 8), 8);
}

#[test]
fn astral_characters_count_two_units() {
    let text = "a😀b";
    assert_eq!(utf16_len(text), 4);
    assert_eq!(chars_for_utf16(text, 0), 0);
    assert_eq!(chars_for_utf16(text, 1), 1);
    assert_eq!(chars_for_utf16(text, 3), 2);
    assert_eq!(chars_for_utf16(text, 4), 3);
}

#[test]
fn a_position_inside_a_surrogate_pair_rounds_up() {
    assert_eq!(chars_for_utf16("a😀b", 2), 2);
}

#[test]
fn positions_past_the_end_clamp() {
    assert_eq!(chars_for_utf16("ab", 99), 2);
    assert_eq!(chars_for_utf16("", 3), 0);
}
