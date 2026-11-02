use warp_editor::content::text::LineCount;

use super::hidden_lines;

fn ranges(set: rangemap::RangeSet<LineCount>) -> Vec<(usize, usize)> {
    set.iter()
        .map(|range| (range.start.as_usize(), range.end.as_usize()))
        .collect()
}

#[test]
fn hidden_lines_keep_context_around_each_excerpt() {
    assert_eq!(
        ranges(hidden_lines(&[5, 20], 2, 30)),
        [(0, 3), (8, 18), (23, 30)]
    );
}

#[test]
fn overlapping_context_merges_and_clamps_to_the_file() {
    assert_eq!(
        ranges(hidden_lines(&[0, 3], 2, 6)),
        Vec::<(usize, usize)>::new()
    );
    assert_eq!(ranges(hidden_lines(&[1], 1, 10)), [(3, 10)]);
}
