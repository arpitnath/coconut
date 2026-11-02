use std::sync::atomic::AtomicBool;

use super::{Candidate, match_candidates, score};

fn score_of(query: &str, text: &str) -> i64 {
    score(query, text).map(|m| m.score).unwrap_or(i64::MIN)
}

fn order(query: &str, texts: &[&str]) -> Vec<String> {
    let candidates: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(id, text)| Candidate::new(id, text))
        .collect();
    match_candidates(query, &candidates, &AtomicBool::new(false))
        .into_iter()
        .map(|m| texts[m.id].to_string())
        .collect()
}

#[test]
fn non_subsequence_does_not_match() {
    assert!(score("xyz", "foobar").is_none());
    assert!(score("abc", "ab").is_none());
}

#[test]
fn prefix_beats_subsequence() {
    assert!(score_of("foo", "foobar") > score_of("foo", "fxoxo"));
    assert_eq!(order("map", &["myApp", "flatMap", "mapper"])[0], "mapper");
}

#[test]
fn word_start_bonus() {
    assert!(score_of("fb", "foo_bar") > score_of("fb", "fabric"));
    assert!(score_of("fb", "fooBar") > score_of("fb", "fabric"));
    assert_eq!(
        order("gd", &["guard", "goto_definition"])[0],
        "goto_definition"
    );
}

#[test]
fn path_separator_bonus() {
    assert!(score_of("mr", "model/render.rs") > score_of("mr", "modular.rs"));
    assert_eq!(
        order(
            "view",
            &["app/src/overview_item.rs", "app/src/code/view.rs"]
        )[0],
        "app/src/code/view.rs"
    );
}

#[test]
fn positions_follow_the_best_alignment() {
    assert_eq!(score("fb", "foo_bar").unwrap().positions, vec![0, 4]);
    assert_eq!(
        score("cv", "app/code/view.rs").unwrap().positions,
        vec![4, 9]
    );
    assert_eq!(score("abc", "xabc").unwrap().positions, vec![1, 2, 3]);
    assert_eq!(score("FB", "fooBar").unwrap().positions, vec![0, 3]);
}

#[test]
fn case_match_breaks_ties() {
    assert!(score_of("Map", "Map") > score_of("Map", "map"));
}

#[test]
fn whitespace_in_query_is_ignored() {
    assert_eq!(
        score("my func", "myFunc").unwrap().positions,
        vec![0, 1, 2, 3, 4, 5]
    );
}

#[test]
fn empty_query_keeps_order() {
    assert_eq!(order("", &["b", "a"]), ["b", "a"]);
}

#[test]
fn large_lists_match_in_parallel_and_stay_sorted() {
    let texts: Vec<String> = (0..2000).map(|i| format!("src/file_{i}.rs")).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let got = order("file_1999", &refs);
    assert_eq!(got[0], "src/file_1999.rs");
}

#[test]
fn cancel_stops_early() {
    let candidates: Vec<_> = (0..1000).map(|i| Candidate::new(i, "abc")).collect();
    assert!(match_candidates("a", &candidates, &AtomicBool::new(true)).is_empty());
}
