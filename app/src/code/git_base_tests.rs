use std::path::PathBuf;

use super::{base_text, parse_repo_location};

#[test]
fn file_in_subdirectory_gets_prefixed_path() {
    assert_eq!(
        parse_repo_location("/work/repo\napp/src/\n", "main.rs"),
        Some((PathBuf::from("/work/repo"), "app/src/main.rs".to_string()))
    );
}

#[test]
fn file_at_repo_root_has_bare_name() {
    assert_eq!(
        parse_repo_location("/work/repo\n\n", "Cargo.toml"),
        Some((PathBuf::from("/work/repo"), "Cargo.toml".to_string()))
    );
    assert_eq!(
        parse_repo_location("/work/repo\n", "Cargo.toml"),
        Some((PathBuf::from("/work/repo"), "Cargo.toml".to_string()))
    );
}

#[test]
fn no_repo_has_no_location() {
    assert_eq!(parse_repo_location("", "main.rs"), None);
}

#[test]
fn tracked_file_uses_head_content() {
    assert_eq!(
        base_text(Some("fn main() {}\n".to_string()), false),
        Some("fn main() {}\n".to_string())
    );
}

#[test]
fn untracked_file_has_empty_base() {
    assert_eq!(base_text(None, true), Some(String::new()));
}

#[test]
fn ignored_file_has_no_base() {
    assert_eq!(base_text(None, false), None);
}
