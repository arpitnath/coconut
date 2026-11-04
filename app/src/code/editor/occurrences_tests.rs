use super::word_occurrences;

const TEXT: &str = "let count = 0;\ncount += 1;\nrecount(count_all, count);";

fn starts(text: &str, cursor: usize) -> Vec<usize> {
    word_occurrences(text, cursor)
        .into_iter()
        .map(|range| range.start)
        .collect()
}

#[test]
fn only_whole_words_match() {
    let first = TEXT.find("count").unwrap();
    let second = TEXT.find("\ncount").unwrap() + 1;
    let last = TEXT.rfind("count").unwrap();
    assert_eq!(starts(TEXT, first + 2), vec![first, second, last]);
}

#[test]
fn a_cursor_just_after_a_word_still_counts() {
    let first = TEXT.find("count").unwrap();
    assert_eq!(starts(TEXT, first + "count".len()).len(), 3);
}

#[test]
fn a_cursor_away_from_words_matches_nothing() {
    assert!(starts(TEXT, TEXT.find(" = ").unwrap() + 1).is_empty());
}

#[test]
fn a_word_that_appears_once_is_not_highlighted() {
    assert!(starts(TEXT, TEXT.find("recount").unwrap()).is_empty());
}

#[test]
fn offsets_count_characters_not_bytes() {
    let text = "é x é x";
    assert_eq!(starts(text, 2), vec![2, 6]);
}
