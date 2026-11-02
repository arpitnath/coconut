use std::fs;
use std::path::Path;

use super::*;

fn touch_tsserver(root: &Path) {
    let lib = root.join("node_modules/typescript/lib");
    fs::create_dir_all(&lib).unwrap();
    fs::write(lib.join("tsserver.js"), "").unwrap();
}

#[test]
fn workspace_typescript_wins_over_bundled() {
    let workspace = tempfile::tempdir().unwrap();
    let data_dir = tempfile::tempdir().unwrap();
    touch_tsserver(workspace.path());
    touch_tsserver(&data_dir.path().join("typescript-language-server"));

    assert_eq!(
        initialization_options_in(workspace.path(), data_dir.path()),
        None
    );
}

#[test]
fn bundled_typescript_used_without_workspace_typescript() {
    let workspace = tempfile::tempdir().unwrap();
    let data_dir = tempfile::tempdir().unwrap();
    touch_tsserver(&data_dir.path().join("typescript-language-server"));

    let lib = data_dir
        .path()
        .join("typescript-language-server/node_modules/typescript/lib");
    assert_eq!(
        initialization_options_in(workspace.path(), data_dir.path()),
        Some(serde_json::json!({ "tsserver": { "path": lib } }))
    );
}

#[test]
fn no_options_without_any_typescript() {
    let workspace = tempfile::tempdir().unwrap();
    let data_dir = tempfile::tempdir().unwrap();

    assert_eq!(
        initialization_options_in(workspace.path(), data_dir.path()),
        None
    );
}
