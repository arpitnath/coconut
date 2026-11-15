use std::fs;

use super::*;
use crate::install::find_by_suffix;

#[test]
fn npm_package_names_drop_versions() {
    assert_eq!(npm_package_name("typescript@5"), "typescript");
    assert_eq!(npm_package_name("pyright"), "pyright");
    assert_eq!(npm_package_name("@scope/pkg@1.2.3"), "@scope/pkg");
    assert_eq!(npm_package_name("@scope/pkg"), "@scope/pkg");
}

#[test]
fn npm_package_versions_are_read_from_specs() {
    assert_eq!(npm_package_version("typescript@5.9.3"), Some("5.9.3"));
    assert_eq!(npm_package_version("@scope/pkg@1.2.3"), Some("1.2.3"));
    assert_eq!(npm_package_version("pyright"), None);
    assert_eq!(npm_package_version("@scope/pkg"), None);
}

/// Every install must get the server versions tested on our Node, not whatever npm has today.
#[test]
fn built_in_npm_servers_pin_exact_versions() {
    for server in crate::ServerRegistry::built_in().servers() {
        let Install::Npm { packages } = &server.install else {
            continue;
        };
        for package in packages {
            let exact = npm_package_version(package).is_some_and(|version| {
                version.split('.').count() == 3
                    && version.split('.').all(|part| part.parse::<u64>().is_ok())
            });
            assert!(
                exact,
                "{}: {package} is not pinned to an exact version",
                server.id
            );
        }
    }
}

fn write_package(install_dir: &Path, name: &str, bin: serde_json::Value, script: &str) {
    let dir = install_dir.join("node_modules").join(name);
    fs::create_dir_all(dir.join(script).parent().unwrap()).unwrap();
    fs::write(dir.join(script), "").unwrap();
    fs::write(
        dir.join("package.json"),
        serde_json::json!({ "name": name, "bin": bin }).to_string(),
    )
    .unwrap();
}

#[test]
fn npm_bin_resolves_from_package_json() {
    let dir = tempfile::tempdir().unwrap();
    write_package(
        dir.path(),
        "pyright",
        serde_json::json!({ "pyright": "index.js", "pyright-langserver": "langserver.index.js" }),
        "langserver.index.js",
    );
    write_package(
        dir.path(),
        "bash-language-server",
        serde_json::json!("./out/cli.js"),
        "out/cli.js",
    );
    let packages = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();

    assert_eq!(
        npm_bin_script(dir.path(), &packages(&["pyright"]), "pyright-langserver"),
        Some(dir.path().join("node_modules/pyright/langserver.index.js"))
    );
    assert_eq!(
        npm_bin_script(
            dir.path(),
            &packages(&["bash-language-server@5"]),
            "bash-language-server"
        ),
        Some(
            dir.path()
                .join("node_modules/bash-language-server/./out/cli.js")
        )
    );
    assert_eq!(
        npm_bin_script(dir.path(), &packages(&["pyright"]), "missing"),
        None
    );
}

#[test]
fn root_markers_match_files_and_extensions() {
    let dir = tempfile::tempdir().unwrap();
    let markers = |m: &[&str]| m.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(!has_root_marker(dir.path(), &markers(&["go.mod", "*.c"])));
    fs::write(dir.path().join("main.c"), "").unwrap();
    assert!(has_root_marker(dir.path(), &markers(&["go.mod", "*.c"])));
    assert!(!has_root_marker(dir.path(), &markers(&["go.mod"])));
    fs::write(dir.path().join("go.mod"), "").unwrap();
    assert!(has_root_marker(dir.path(), &markers(&["go.mod"])));
}

#[test]
fn binary_found_by_path_suffix() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("clangd_21/bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("clangd"), "").unwrap();
    fs::write(dir.path().join("clangd_21/clangd"), "").unwrap();
    assert_eq!(
        find_by_suffix(dir.path(), "bin/clangd"),
        Some(bin.join("clangd"))
    );
}
