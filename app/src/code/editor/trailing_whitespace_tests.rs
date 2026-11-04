use super::{TrailingWhitespace, WhitespaceMark, trailing_ranges};

fn space(column: usize) -> WhitespaceMark {
    WhitespaceMark {
        column,
        width: 1,
        is_tab: false,
    }
}

#[test]
fn only_whitespace_after_the_last_character_is_marked() {
    let marks = TrailingWhitespace::new("let a = 1;  \nclean", 4);
    assert_eq!(marks.marks(0), &[space(10), space(11)]);
    assert!(marks.marks(1).is_empty());
    assert!(marks.marks(5).is_empty());
}

#[test]
fn tabs_reach_the_next_tab_stop() {
    let marks = TrailingWhitespace::new("ab\t ", 4);
    assert_eq!(
        marks.marks(0),
        &[
            WhitespaceMark {
                column: 2,
                width: 2,
                is_tab: true,
            },
            space(4),
        ]
    );
}

#[test]
fn whitespace_only_lines_are_marked_whole() {
    let marks = TrailingWhitespace::new("a\n  \nb", 4);
    assert_eq!(marks.marks(1), &[space(0), space(1)]);
}

#[test]
fn trimming_keeps_indentation_and_line_count() {
    assert_eq!(
        trailing_ranges("  a  \n\t\n  b\t\n"),
        vec![3..5, 6..7, 11..12]
    );
}

#[test]
fn trim_ranges_count_characters_not_bytes() {
    assert_eq!(trailing_ranges("é \nok"), vec![1..2]);
}
