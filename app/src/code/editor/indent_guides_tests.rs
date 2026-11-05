use super::{ActiveGuide, IndentGuides};

const SAMPLE: &str = "fn main() {
    let x = 1;

    if x > 0 {
        run();
    }
}";

fn guides(text: &str) -> IndentGuides {
    IndentGuides::new(text, 4, 4)
}

fn levels(guides: &IndentGuides, lines: usize) -> Vec<usize> {
    (0..lines).map(|line| guides.level(line)).collect()
}

#[test]
fn each_line_gets_one_guide_per_indent_level() {
    assert_eq!(levels(&guides(SAMPLE), 7), vec![0, 1, 1, 1, 2, 1, 0]);
}

#[test]
fn blank_lines_take_the_smaller_neighbouring_indent() {
    let text = "a\n    b\n        c\n\n    d";
    assert_eq!(levels(&guides(text), 5), vec![0, 1, 2, 1, 1]);
}

#[test]
fn tabs_count_to_the_next_tab_stop() {
    let text = "\tone\n\t\ttwo\n  \tthree";
    assert_eq!(levels(&guides(text), 3), vec![1, 2, 1]);
}

#[test]
fn the_files_own_indent_width_wins_over_the_default() {
    let text = "a:\n  b:\n    c\n  d";
    let guides = IndentGuides::new(text, 4, 4);
    assert_eq!(guides.unit_columns(), 2);
    assert_eq!(levels(&guides, 4), vec![0, 1, 2, 1]);
}

#[test]
fn files_without_indentation_use_the_default_width() {
    assert_eq!(IndentGuides::new("a\nb", 4, 4).unit_columns(), 4);
}

#[test]
fn any_width_from_one_to_eight_is_detected() {
    for width in 1..=8 {
        let indent = |level: usize| " ".repeat(level * width);
        let text = format!(
            "a {{\n{}b {{\n{}c\n{}}}\n}}\nd {{\n{}e\n}}",
            indent(1),
            indent(2),
            indent(1),
            indent(1)
        );
        assert_eq!(
            IndentGuides::new(&text, 4, 4).unit_columns(),
            width,
            "width {width}"
        );
    }
}

#[test]
fn block_ends_that_drop_several_levels_do_not_count() {
    let text = "a\n  b\n    c\n      d\ne\n  f";
    assert_eq!(IndentGuides::new(text, 4, 4).unit_columns(), 2);
}

#[test]
fn doc_comment_continuations_do_not_make_a_file_one_space() {
    let text = "/**\n * Docs\n */\nfn a() {\n  b();\n}\n/**\n * More\n */\nfn c() {\n  d();\n}";
    assert_eq!(IndentGuides::new(text, 4, 4).unit_columns(), 2);
}

#[test]
fn tab_indented_files_use_the_tab_width() {
    let text = "a {\n\tb {\n\t\tc\n\t}\n}";
    assert_eq!(IndentGuides::new(text, 2, 4).unit_columns(), 4);
}

#[test]
fn odd_alignment_steps_do_not_change_the_width() {
    let text = "f(a,\n  b)\nif x {\n    y\n}\nif z {\n    w\n}";
    assert_eq!(IndentGuides::new(text, 2, 4).unit_columns(), 4);
}

#[test]
fn the_active_guide_is_the_block_around_the_cursor() {
    let guides = guides(SAMPLE);
    assert_eq!(
        guides.active_guide(4),
        Some(ActiveGuide {
            level: 1,
            lines: 4..5,
        })
    );
    assert_eq!(
        guides.active_guide(1),
        Some(ActiveGuide {
            level: 0,
            lines: 1..6,
        })
    );
}

#[test]
fn a_line_that_opens_a_block_lights_up_that_block() {
    let guides = guides(SAMPLE);
    assert_eq!(
        guides.active_guide(3),
        Some(ActiveGuide {
            level: 1,
            lines: 4..5,
        })
    );
    assert_eq!(
        guides.active_guide(0),
        Some(ActiveGuide {
            level: 0,
            lines: 1..6,
        })
    );
}

#[test]
fn top_level_lines_outside_any_block_have_no_active_guide() {
    assert_eq!(guides("a\nb").active_guide(1), None);
}
