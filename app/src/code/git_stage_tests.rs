use super::change_patch;

const BASE: &str = "a\nb\nc\nd\ne\nf\ng\nh\n";

#[test]
fn a_replaced_line_keeps_three_lines_of_context_on_each_side() {
    let current = "a\nb\nc\nd\nE\nf\ng\nh\n";
    assert_eq!(
        change_patch("src/x.txt", BASE, current, 4..5, 4..5),
        "diff --git a/src/x.txt b/src/x.txt\n--- a/src/x.txt\n+++ b/src/x.txt\n\
         @@ -2,7 +2,7 @@\n b\n c\n d\n-e\n+E\n f\n g\n h\n"
    );
}

#[test]
fn only_the_chosen_change_goes_into_the_patch() {
    let current = "A\nb\nc\nd\ne\nf\ng\nH\n";
    let patch = change_patch("x", BASE, current, 7..8, 7..8);
    assert!(patch.ends_with("@@ -5,4 +5,4 @@\n e\n f\n g\n-h\n+H\n"));
}

#[test]
fn added_lines_at_the_top_have_no_context_before_them() {
    let current = "new\na\nb\nc\nd\ne\nf\ng\nh\n";
    let patch = change_patch("x", BASE, current, 0..0, 0..1);
    assert!(patch.ends_with("@@ -1,3 +1,4 @@\n+new\n a\n b\n c\n"));
}

#[test]
fn removed_lines_have_no_added_side() {
    let current = "a\nb\nc\ng\nh\n";
    let patch = change_patch("x", BASE, current, 3..6, 3..3);
    assert!(patch.ends_with("@@ -1,8 +1,5 @@\n a\n b\n c\n-d\n-e\n-f\n g\n h\n"));
}

#[test]
fn a_last_line_without_a_newline_is_marked() {
    let patch = change_patch("x", "a\nb", "a\nB", 1..2, 1..2);
    assert!(patch.ends_with(
        "@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+B\n\\ No newline at end of file\n"
    ));
}

#[test]
fn windows_line_endings_are_kept() {
    let patch = change_patch("x", "a\r\nb\r\n", "a\r\nB\r\n", 1..2, 1..2);
    assert!(patch.ends_with("@@ -1,2 +1,2 @@\n a\r\n-b\r\n+B\r\n"));
}
