use std::path::{Path, PathBuf};

/// The manifest id whose initialization options are computed per workspace.
pub(crate) const SERVER_ID: &str = "typescript-language-server";

/// Initialization options for a workspace: point the server at the TypeScript installed with
/// it when the workspace does not bring its own, so a global TypeScript 7 is never picked up.
pub(crate) fn initialization_options(workspace: &Path) -> Option<serde_json::Value> {
    initialization_options_in(workspace, &warp_core::paths::data_dir())
}

fn bundled_typescript_lib_in(data_dir: &Path) -> Option<PathBuf> {
    let lib = data_dir.join(SERVER_ID).join("node_modules/typescript/lib");
    lib.join("tsserver.js").is_file().then_some(lib)
}

fn initialization_options_in(workspace: &Path, data_dir: &Path) -> Option<serde_json::Value> {
    if workspace
        .join("node_modules/typescript/lib/tsserver.js")
        .is_file()
    {
        return None;
    }
    let lib = bundled_typescript_lib_in(data_dir)?;
    Some(serde_json::json!({ "tsserver": { "path": lib } }))
}

#[cfg(all(test, feature = "local_fs"))]
#[path = "typescript_tests.rs"]
mod tests;
