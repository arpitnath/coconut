//! Detects which tools a project uses from its own config files, and locates their binaries.
use std::path::{Path, PathBuf};

use crate::tool::Tool;

/// Whether `project_root` contains any of the tool's config markers.
pub fn detects(tool: &Tool, project_root: &Path) -> bool {
    tool.config_markers
        .iter()
        .any(|marker| match marker.split_once(':') {
            Some((file, key)) => package_json_has_key(&project_root.join(file), key),
            None => project_root.join(marker).is_file(),
        })
}

fn package_json_has_key(path: &Path, key: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|value| value.get(key).map(|_| ()))
        .is_some()
}

/// Finds the tool's binary: the project's `node_modules/.bin` first for Node tools, then PATH.
pub fn resolve_binary(tool: &Tool, project_root: &Path) -> Option<PathBuf> {
    if tool.node_package.is_some() {
        let local = project_root
            .join("node_modules")
            .join(".bin")
            .join(tool.binary);
        if local.is_file() {
            return Some(local);
        }
    }
    find_on_path(tool.binary)
}

/// Searches the current process's PATH for an executable file with this name.
pub fn find_on_path(binary: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(binary))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
#[path = "detect_tests.rs"]
mod tests;
