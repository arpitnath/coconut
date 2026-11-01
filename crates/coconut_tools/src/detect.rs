//! Detects which tools a project uses from its own config files, and locates their binaries.
//!
//! Both searches walk from the file's directory up to the project root, so a package inside a
//! monorepo can carry its own config or binaries while the root carries the shared ones.
use std::path::{Path, PathBuf};

use crate::tool::Tool;

/// The directory, between `start_dir` and `project_root` inclusive, that holds one of the tool's
/// config markers. The nearest one to the file wins.
pub fn config_dir(tool: &Tool, start_dir: &Path, project_root: &Path) -> Option<PathBuf> {
    walk_up(start_dir, project_root)
        .find(|dir| {
            tool.config_markers
                .iter()
                .any(|marker| match marker.split_once(':') {
                    Some((file, key)) => package_json_has_key(&dir.join(file), key),
                    None => dir.join(marker).is_file(),
                })
        })
        .map(Path::to_path_buf)
}

fn package_json_has_key(path: &Path, key: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .is_some_and(|value| value.get(key).is_some())
}

/// Finds the tool's binary: `node_modules/.bin` from `start_dir` up to `project_root` for Node
/// tools, then the directories of `path`.
pub fn resolve_binary(
    tool: &Tool,
    start_dir: &Path,
    project_root: &Path,
    path: &str,
) -> Option<PathBuf> {
    if tool.node_package.is_some() {
        let local = walk_up(start_dir, project_root)
            .map(|dir| dir.join("node_modules").join(".bin").join(tool.binary))
            .find(|candidate| candidate.is_file());
        if local.is_some() {
            return local;
        }
    }
    find_on_path(tool.binary, path)
}

/// Searches the directories of `path`, a PATH-style list, for a file with this name.
pub fn find_on_path(binary: &str, path: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(binary))
        .find(|candidate| candidate.is_file())
}

/// `start_dir`, its parents, up to and including `project_root`. A `start_dir` outside the root
/// yields only the root.
fn walk_up<'a>(start_dir: &'a Path, project_root: &'a Path) -> impl Iterator<Item = &'a Path> {
    let inside = start_dir.starts_with(project_root);
    start_dir
        .ancestors()
        .filter(move |dir| inside && dir.starts_with(project_root))
        .chain(std::iter::once(project_root).filter(move |_| !inside))
}

#[cfg(test)]
#[path = "detect_tests.rs"]
mod tests;
