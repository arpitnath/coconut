use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::CommandBuilder;
use crate::candidate::{Npm, npm_install};

/// The manifest id whose initialization options are computed per workspace.
pub(crate) const SERVER_ID: &str = "typescript-language-server";

/// The TypeScript that ships with our server install, for workspaces that have none of
/// their own. Returned as the `lib` directory `tsserver.path` accepts.
fn bundled_typescript_lib() -> Option<PathBuf> {
    bundled_typescript_lib_in(&warp_core::paths::data_dir())
}

/// Initialization options for a workspace: point the server at the bundled TypeScript when
/// the workspace does not bring its own, so a PATH-installed server with a global
/// TypeScript 7 still works.
pub(crate) fn initialization_options(workspace: &Path) -> Option<serde_json::Value> {
    initialization_options_in(workspace, &warp_core::paths::data_dir())
}

/// Installs the bundled TypeScript in the background when a PATH server is used and it is
/// missing. Runs at most once per app run; servers started after it finishes pick it up.
pub(crate) fn ensure_bundled_typescript(path_env_var: Option<String>) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if bundled_typescript_lib().is_some() || STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        futures::executor::block_on(async move {
            let executor = CommandBuilder::new(path_env_var);
            let Some(npm) = Npm::find(&executor).await else {
                log::info!("Skipping bundled TypeScript install: npm is not available");
                return;
            };
            log::info!("Installing bundled typescript@5 for the PATH typescript-language-server");
            let install_dir = warp_core::paths::data_dir().join(SERVER_ID);
            match npm_install(&executor, &npm, &install_dir, &["typescript@5".to_string()]).await {
                Ok(()) => log::info!("Bundled TypeScript installed"),
                Err(e) => log::warn!("Bundled TypeScript install failed: {e:#}"),
            }
        });
    });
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
