use std::path::Path;
#[cfg(feature = "local_fs")]
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(feature = "local_fs")]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(feature = "local_fs")]
use anyhow::Context;
use async_trait::async_trait;
#[cfg(feature = "local_fs")]
use command::r#async::Command;

use crate::CommandBuilder;
#[cfg(feature = "local_fs")]
use crate::language_server_candidate::CustomBinaryConfig;
use crate::language_server_candidate::{LanguageServerCandidate, LanguageServerMetadata};

/// The manifest id whose initialization options are computed per workspace.
#[cfg(feature = "local_fs")]
pub(crate) const SERVER_ID: &str = "typescript-language-server";

#[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
pub struct TypeScriptLanguageServerCandidate {
    client: Arc<http_client::Client>,
}

impl TypeScriptLanguageServerCandidate {
    /// Path to the new langserver JS file (v4.0.0+) relative to the install directory.
    #[cfg(feature = "local_fs")]
    const NEW_SERVER_PATH: &str = "node_modules/typescript-language-server/lib/cli.mjs";

    /// Path to the old langserver JS file (pre-4.0.0) relative to the install directory.
    #[cfg(feature = "local_fs")]
    const OLD_SERVER_PATH: &str = "node_modules/typescript-language-server/lib/cli.js";

    pub fn new(client: Arc<http_client::Client>) -> Self {
        Self { client }
    }

    /// Finds the configuration for running typescript-language-server from our custom installation.
    ///
    /// Instead of running the wrapper script (which has a shebang requiring node in PATH),
    /// we run node directly with the CLI JS file. This is the same pattern used by Zed.
    ///
    /// # Arguments
    /// * `path_env_var` - The PATH environment variable to use when checking for system node.
    #[cfg(feature = "local_fs")]
    pub async fn find_installed_binary_config(
        path_env_var: Option<&str>,
    ) -> Option<CustomBinaryConfig> {
        let install_dir = warp_core::paths::data_dir().join("typescript-language-server");

        // Check for the JS file - prefer new path (cli.mjs) over old path (cli.js)
        let server_js = {
            let new_path = install_dir.join(Self::NEW_SERVER_PATH);
            if new_path.is_file() {
                new_path
            } else {
                let old_path = install_dir.join(Self::OLD_SERVER_PATH);
                if old_path.is_file() {
                    old_path
                } else {
                    log::info!(
                        "typescript-language-server JS file not found at {} or {}",
                        new_path.display(),
                        old_path.display()
                    );
                    return None;
                }
            }
        };

        // Try to find a working node binary - first custom, then system
        let node_binary = node_runtime::find_working_node_binary(path_env_var).await?;

        // Verify the installation works by running `node cli.mjs --version`
        let mut cmd = Command::new(&node_binary);
        // Propagate PATH so "node" (bare name) resolves when using system node
        if let Some(path) = path_env_var {
            cmd.env("PATH", path);
        }
        cmd.arg(&server_js).arg("--version");
        match cmd.output().await {
            Ok(output) if output.status.success() => {
                let version = String::from_utf8_lossy(&output.stdout);
                log::info!(
                    "Verified typescript-language-server installation: {}",
                    version.trim()
                );
            }
            Ok(output) => {
                log::warn!(
                    "typescript-language-server version check failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                return None;
            }
            Err(e) => {
                log::warn!(
                    "Failed to run typescript-language-server version check: {}",
                    e
                );
                return None;
            }
        }

        Some(CustomBinaryConfig {
            binary_path: node_binary,
            prepend_args: vec![server_js.to_string_lossy().to_string()],
        })
    }

    /// The TypeScript that ships with our server install, for workspaces that have none of
    /// their own. Returned as the `lib` directory `tsserver.path` accepts.
    #[cfg(feature = "local_fs")]
    pub fn bundled_typescript_lib() -> Option<std::path::PathBuf> {
        bundled_typescript_lib_in(&warp_core::paths::data_dir())
    }

    /// Initialization options for a workspace: point the server at the bundled TypeScript when
    /// the workspace does not bring its own, so a PATH-installed server with a global
    /// TypeScript 7 still works.
    #[cfg(feature = "local_fs")]
    pub fn initialization_options(workspace: &Path) -> Option<serde_json::Value> {
        initialization_options_in(workspace, &warp_core::paths::data_dir())
    }

    /// Installs the bundled TypeScript in the background when a PATH server is used and it is
    /// missing. Runs at most once per app run; servers started after it finishes pick it up.
    #[cfg(feature = "local_fs")]
    pub fn ensure_bundled_typescript(path_env_var: Option<String>) {
        static STARTED: AtomicBool = AtomicBool::new(false);
        if Self::bundled_typescript_lib().is_some() || STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::spawn(move || {
            futures::executor::block_on(async move {
                let executor = CommandBuilder::new(path_env_var);
                let Some(npm) = Npm::find(&executor).await else {
                    log::info!("Skipping bundled TypeScript install: npm is not available");
                    return;
                };
                log::info!(
                    "Installing bundled typescript@5 for the PATH typescript-language-server"
                );
                match npm_install(&executor, &npm, &["typescript@5".to_string()]).await {
                    Ok(()) => log::info!("Bundled TypeScript installed"),
                    Err(e) => log::warn!("Bundled TypeScript install failed: {e:#}"),
                }
            });
        });
    }
}

/// How npm is run: from the shell PATH, or through our custom node.
#[cfg(feature = "local_fs")]
enum Npm {
    System,
    Custom { node: PathBuf, npm: PathBuf },
}

#[cfg(feature = "local_fs")]
impl Npm {
    /// npm from the shell PATH, else an already-installed custom node; never installs node.
    async fn find(executor: &CommandBuilder) -> Option<Self> {
        if let Some(path) = executor.path_env_var()
            && node_runtime::detect_system_node(path).await.is_ok()
        {
            return Some(Self::System);
        }
        let node = node_runtime::node_binary_path().ok()?;
        let npm = node_runtime::npm_binary_path().ok()?;
        (node.is_file() && npm.is_file()).then_some(Self::Custom { node, npm })
    }
}

/// Runs `npm install --ignore-scripts <packages>` in the server install directory.
#[cfg(feature = "local_fs")]
async fn npm_install(
    executor: &CommandBuilder,
    npm: &Npm,
    packages: &[String],
) -> anyhow::Result<()> {
    let install_dir = warp_core::paths::data_dir().join("typescript-language-server");
    async_fs::create_dir_all(&install_dir)
        .await
        .context("Failed to create typescript-language-server installation directory")?;

    // Custom node runs `node <npm_path>` to avoid relying on shebang resolution.
    let mut cmd = match npm {
        Npm::System => executor.command("npm"),
        Npm::Custom { node, npm } => {
            let mut c = executor.command(node);
            c.arg(npm);
            c
        }
    };
    cmd.arg("install")
        .arg("--ignore-scripts")
        .args(packages)
        .current_dir(&install_dir);

    let output = cmd.output().await.context("Failed to run npm install")?;
    if !output.status.success() {
        anyhow::bail!(
            "npm install {} failed: {}",
            packages.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

#[cfg(feature = "local_fs")]
fn bundled_typescript_lib_in(data_dir: &Path) -> Option<PathBuf> {
    let lib = data_dir
        .join("typescript-language-server")
        .join("node_modules/typescript/lib");
    lib.join("tsserver.js").is_file().then_some(lib)
}

#[cfg(feature = "local_fs")]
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

#[async_trait]
#[cfg(feature = "local_fs")]
impl LanguageServerCandidate for TypeScriptLanguageServerCandidate {
    async fn should_suggest_for_repo(&self, path: &Path, _executor: &CommandBuilder) -> bool {
        // Check for common JavaScript/TypeScript project indicators
        path.join("package.json").exists()
            || path.join("tsconfig.json").exists()
            || path.join("jsconfig.json").exists()
    }

    async fn is_installed_in_data_dir(&self, executor: &CommandBuilder) -> bool {
        Self::find_installed_binary_config(executor.path_env_var())
            .await
            .is_some()
    }

    async fn is_installed_on_path(&self, executor: &CommandBuilder) -> bool {
        executor
            .command("typescript-language-server")
            .arg("--version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    async fn install(
        &self,
        metadata: LanguageServerMetadata,
        executor: &CommandBuilder,
    ) -> anyhow::Result<()> {
        log::info!(
            "Installing typescript-language-server version {}",
            metadata.version
        );

        let use_system_node = match executor.path_env_var() {
            Some(path) => node_runtime::detect_system_node(path).await.is_ok(),
            None => false,
        };
        let npm = if use_system_node {
            log::info!("Using system Node.js for typescript-language-server installation");
            Npm::System
        } else {
            log::info!("System Node.js not found or too old, installing custom Node.js");
            node_runtime::install_npm(&self.client).await?;
            Npm::Custom {
                node: node_runtime::node_binary_path()?,
                npm: node_runtime::npm_binary_path()?,
            }
        };

        // typescript is a peer dependency of the server; pinned to 5 because the server
        // cannot drive TypeScript 6+/7 as a tsserver library.
        npm_install(
            executor,
            &npm,
            &[
                format!("typescript-language-server@{}", metadata.version),
                "typescript@5".to_string(),
            ],
        )
        .await?;

        log::info!("typescript-language-server installed successfully");
        Ok(())
    }

    async fn fetch_latest_server_metadata(&self) -> anyhow::Result<LanguageServerMetadata> {
        let version =
            node_runtime::fetch_npm_package_version(&self.client, "typescript-language-server")
                .await
                .context("Failed to fetch typescript-language-server version from npm registry")?;

        Ok(LanguageServerMetadata {
            version,
            url: None, // npm packages don't have direct download URLs
            digest: None,
        })
    }
}

#[async_trait]
#[cfg(not(feature = "local_fs"))]
impl LanguageServerCandidate for TypeScriptLanguageServerCandidate {
    async fn should_suggest_for_repo(&self, _path: &Path, _executor: &CommandBuilder) -> bool {
        false
    }

    async fn is_installed_in_data_dir(&self, _executor: &CommandBuilder) -> bool {
        false
    }

    async fn is_installed_on_path(&self, _executor: &CommandBuilder) -> bool {
        false
    }

    async fn install(
        &self,
        _metadata: LanguageServerMetadata,
        _executor: &CommandBuilder,
    ) -> anyhow::Result<()> {
        todo!()
    }

    async fn fetch_latest_server_metadata(&self) -> anyhow::Result<LanguageServerMetadata> {
        todo!()
    }
}

#[cfg(all(test, feature = "local_fs"))]
#[path = "typescript_language_server_tests.rs"]
mod tests;
