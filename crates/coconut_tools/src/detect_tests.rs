use std::fs;
use std::path::Path;

use tempfile::TempDir;

use super::{config_dir, resolve_binary};
use crate::tool::{ESLINT_LINT, PRETTIER};

fn project() -> TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn touch(dir: &Path, name: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(name), "{}").unwrap();
}

#[test]
fn detects_by_config_file_at_root() {
    let root = project();
    assert_eq!(config_dir(&PRETTIER, root.path(), root.path()), None);
    touch(root.path(), ".prettierrc");
    assert_eq!(
        config_dir(&PRETTIER, root.path(), root.path()).as_deref(),
        Some(root.path())
    );
    assert_eq!(config_dir(&ESLINT_LINT, root.path(), root.path()), None);
}

#[test]
fn detects_flat_eslint_config() {
    let root = project();
    touch(root.path(), "eslint.config.mjs");
    assert!(config_dir(&ESLINT_LINT, root.path(), root.path()).is_some());
}

#[test]
fn detects_by_package_json_key() {
    let root = project();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"x","prettier":{"semi":false}}"#,
    )
    .unwrap();
    assert!(config_dir(&PRETTIER, root.path(), root.path()).is_some());
    assert!(config_dir(&ESLINT_LINT, root.path(), root.path()).is_none());
}

#[test]
fn malformed_package_json_does_not_detect() {
    let root = project();
    fs::write(root.path().join("package.json"), "{not json").unwrap();
    assert!(config_dir(&PRETTIER, root.path(), root.path()).is_none());
}

#[test]
fn nearest_config_between_file_and_root_wins() {
    let root = project();
    let package = root.path().join("packages").join("web");
    let deep = package.join("src").join("pages");
    fs::create_dir_all(&deep).unwrap();
    touch(root.path(), "eslint.config.js");
    touch(&package, "eslint.config.js");

    assert_eq!(
        config_dir(&ESLINT_LINT, &deep, root.path()).as_deref(),
        Some(package.as_path())
    );
    // A sibling package without its own config falls back to the root's.
    let other = root.path().join("packages").join("api");
    fs::create_dir_all(&other).unwrap();
    assert_eq!(
        config_dir(&ESLINT_LINT, &other, root.path()).as_deref(),
        Some(root.path())
    );
}

#[test]
fn lookup_never_leaves_the_project_root() {
    let root = project();
    let outside = root.path().parent().unwrap();
    // Even if a marker existed above the root, a start dir outside the root only sees the root.
    assert_eq!(config_dir(&PRETTIER, outside, root.path()), None);
}

#[test]
fn prefers_the_nearest_node_modules_binary() {
    let root = project();
    let package = root.path().join("packages").join("web");
    let root_bin = root.path().join("node_modules").join(".bin");
    let package_bin = package.join("node_modules").join(".bin");
    fs::create_dir_all(&root_bin).unwrap();
    fs::create_dir_all(&package_bin).unwrap();
    fs::write(root_bin.join("prettier"), "#!/bin/sh\n").unwrap();
    fs::write(package_bin.join("prettier"), "#!/bin/sh\n").unwrap();

    assert_eq!(
        resolve_binary(&PRETTIER, &package, root.path()),
        Some(package_bin.join("prettier"))
    );
    // A package without its own install uses the hoisted one at the root.
    let other = root.path().join("packages").join("api");
    fs::create_dir_all(&other).unwrap();
    assert_eq!(
        resolve_binary(&PRETTIER, &other, root.path()),
        Some(root_bin.join("prettier"))
    );
}

#[test]
fn missing_binary_resolves_to_none_or_path_install() {
    let root = project();
    if let Some(found) = resolve_binary(&ESLINT_LINT, root.path(), root.path()) {
        assert!(!found.starts_with(root.path()));
    }
}
