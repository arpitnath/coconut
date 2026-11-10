use lsp_types::{Position, Range, TextEdit};

use super::{apply_to_text, char_range};

fn edit(sl: u32, sc: u32, el: u32, ec: u32, text: &str) -> TextEdit {
    TextEdit {
        range: Range::new(Position::new(sl, sc), Position::new(el, ec)),
        new_text: text.to_string(),
    }
}

#[test]
fn ranges_are_char_offsets_with_utf16_columns() {
    let text = "ab\n😀cd\nxyz";
    assert_eq!(char_range(text, edit(0, 1, 0, 2, "").range), 1..2);
    // The emoji is two UTF-16 units but one char.
    assert_eq!(char_range(text, edit(1, 2, 1, 3, "").range), 4..5);
    assert_eq!(char_range(text, edit(2, 0, 2, 3, "").range), 7..10);
    // Past the end clamps.
    assert_eq!(char_range(text, edit(9, 0, 9, 5, "").range), 10..10);
}

#[test]
fn edits_use_original_coordinates() {
    let text = "let a = a + a;";
    let edits = [
        edit(0, 4, 0, 5, "total"),
        edit(0, 8, 0, 9, "total"),
        edit(0, 12, 0, 13, "total"),
    ];
    assert_eq!(apply_to_text(text, &edits), "let total = total + total;");
}

#[test]
fn multi_line_insert_and_delete() {
    let text = "one\ntwo\nthree\n";
    let edits = [edit(1, 0, 2, 0, ""), edit(0, 0, 0, 0, "zero\n")];
    assert_eq!(apply_to_text(text, &edits), "zero\none\nthree\n");
}
