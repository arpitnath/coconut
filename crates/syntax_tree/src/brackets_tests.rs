use arborium::tree_sitter::{Parser, Tree};
use languages::language_by_filename;
use warp_util::standardized_path::StandardizedPath;

use super::{BracketPair, matching_bracket};

fn parse(file_name: &str, text: &str) -> Tree {
    let path = StandardizedPath::try_new(file_name).expect("valid path");
    let language = language_by_filename(&path).expect("language");
    let mut parser = Parser::new();
    parser.set_language(&language.grammar).expect("grammar");
    parser.parse(text, None).expect("parse")
}

fn pair_at(text: &str, offset: usize) -> Option<(usize, usize)> {
    let tree = parse("/test.rs", text);
    matching_bracket(&tree, offset, &[])
        .map(|BracketPair { open, close }| (open.start, close.start))
}

#[test]
fn a_cursor_before_or_after_a_bracket_finds_its_partner() {
    let text = "fn a() { b(c[1]); }";
    let call = text.find("b(").unwrap() + 1;
    let close = text.find(");").unwrap();
    assert_eq!(pair_at(text, call), Some((call, close)));
    assert_eq!(pair_at(text, close), Some((call, close)));
    assert_eq!(pair_at(text, close + 1), Some((call, close)));
}

#[test]
fn nested_pairs_of_the_same_kind_are_skipped() {
    let text = "fn a() { ((1)) }";
    let outer = text.find("((").unwrap();
    let inner = outer + 1;
    assert_eq!(
        pair_at(text, outer),
        Some((outer, text.find("))").unwrap() + 1))
    );
    assert_eq!(
        pair_at(text, inner),
        Some((inner, text.find("))").unwrap()))
    );
}

#[test]
fn brackets_in_strings_and_comments_do_not_match() {
    let text = "fn a() { let s = \"(\"; // )\n}";
    assert_eq!(pair_at(text, text.find("\"(").unwrap() + 1), None);
    assert_eq!(pair_at(text, text.find("// )").unwrap() + 3), None);
}

#[test]
fn text_away_from_brackets_matches_nothing() {
    let text = "fn abc() {}";
    assert_eq!(pair_at(text, 1), None);
}
