use std::path::PathBuf;

use super::{HeadBase, base_text, diff_cleared, parse_repo_location};
use crate::code::editor_management::DiffKind;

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

fn head_base(text: &str, index: Option<&str>) -> HeadBase {
    HeadBase {
        repo_root: PathBuf::from("/work/repo"),
        path: "main.rs".to_string(),
        text: text.to_string(),
        index: index.map(str::to_string),
    }
}

#[test]
fn working_tree_diff_clears_when_the_saved_file_matches_its_base() {
    let base = head_base("staged\n", None);
    assert!(diff_cleared(DiffKind::WorkingTree, Some("staged\n"), &base));
    assert!(!diff_cleared(
        DiffKind::WorkingTree,
        Some("edited\n"),
        &base
    ));
}

#[test]
fn working_tree_diff_stays_while_the_buffer_has_unsaved_edits() {
    let base = head_base("staged\n", None);
    assert!(!diff_cleared(DiffKind::WorkingTree, None, &base));
}

#[test]
fn staged_diff_clears_when_the_index_matches_head() {
    assert!(diff_cleared(
        DiffKind::Index,
        Some("anything\n"),
        &head_base("head\n", Some("head\n"))
    ));
    assert!(!diff_cleared(
        DiffKind::Index,
        Some("anything\n"),
        &head_base("head\n", Some("staged\n"))
    ));
    assert!(!diff_cleared(
        DiffKind::Index,
        Some("anything\n"),
        &head_base("", None)
    ));
}
