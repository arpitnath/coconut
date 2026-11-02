use std::path::Path;

use fuzzy_match::FuzzyMatchResult;

use super::{prefix_with_root_label, root_label};

#[test]
fn root_label_is_the_folder_name() {
    assert_eq!(root_label(Path::new("/Users/me/code/api")), "api");
    assert_eq!(root_label(Path::new("/")), "/");
}

#[test]
fn no_label_keeps_path_and_indices() {
    let result = FuzzyMatchResult {
        score: 7,
        matched_indices: vec![0, 4],
    };
    let (path, shifted) = prefix_with_root_label(None, "src/main.rs", &result);
    assert_eq!(path, "src/main.rs");
    assert_eq!(shifted.matched_indices, vec![0, 4]);
    assert_eq!(shifted.score, 7);
}

#[test]
fn label_prefixes_path_and_shifts_indices() {
    let result = FuzzyMatchResult {
        score: 7,
        matched_indices: vec![0, 4],
    };
    let (path, shifted) = prefix_with_root_label(Some("api"), "src/main.rs", &result);
    assert_eq!(path, "api/src/main.rs");
    assert_eq!(shifted.matched_indices, vec![4, 8]);
    assert_eq!(shifted.score, 7);
}
