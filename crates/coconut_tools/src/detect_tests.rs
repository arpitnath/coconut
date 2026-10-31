use std::fs;

use tempfile::TempDir;

use super::{detects, resolve_binary};
use crate::tool::{ESLINT_LINT, PRETTIER};

fn project() -> TempDir {
    tempfile::tempdir().expect("tempdir")
}

#[test]
fn detects_by_config_file() {
    let root = project();
    assert!(!detects(&PRETTIER, root.path()));
    fs::write(root.path().join(".prettierrc"), "{}").unwrap();
    assert!(detects(&PRETTIER, root.path()));
    assert!(!detects(&ESLINT_LINT, root.path()));
}

#[test]
fn detects_flat_eslint_config() {
    let root = project();
    fs::write(root.path().join("eslint.config.mjs"), "export default [];").unwrap();
    assert!(detects(&ESLINT_LINT, root.path()));
}

#[test]
fn detects_by_package_json_key() {
    let root = project();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"x","prettier":{"semi":false}}"#,
    )
    .unwrap();
    assert!(detects(&PRETTIER, root.path()));
    assert!(!detects(&ESLINT_LINT, root.path()));
}

#[test]
fn malformed_package_json_does_not_detect() {
    let root = project();
    fs::write(root.path().join("package.json"), "{not json").unwrap();
    assert!(!detects(&PRETTIER, root.path()));
}

#[test]
fn prefers_project_local_binary() {
    let root = project();
    let bin = root.path().join("node_modules").join(".bin");
    fs::create_dir_all(&bin).unwrap();
    let local = bin.join("prettier");
    fs::write(&local, "#!/bin/sh\n").unwrap();
    assert_eq!(resolve_binary(&PRETTIER, root.path()), Some(local));
}

#[test]
fn missing_binary_resolves_to_none_or_path_install() {
    let root = project();
    // Without a local install the result depends only on PATH; either way it must not point
    // into the empty project.
    if let Some(found) = resolve_binary(&ESLINT_LINT, root.path()) {
        assert!(!found.starts_with(root.path()));
    }
}
