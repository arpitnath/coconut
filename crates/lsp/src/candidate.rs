use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(feature = "local_fs")]
use std::time::Duration;

#[cfg(feature = "local_fs")]
use anyhow::Context;
use async_trait::async_trait;
#[cfg(feature = "local_fs")]
use command::r#async::Command;
#[cfg(feature = "local_fs")]
use warpui_core::r#async::FutureExt;

use crate::CommandBuilder;
#[cfg(feature = "local_fs")]
use crate::install::{
    AssetKind, fetch_latest_metadata_from_github_dynamic_asset, find_by_suffix, install_from_github,
};
#[cfg(feature = "local_fs")]
use crate::language_server_candidate::CustomBinaryConfig;
use crate::language_server_candidate::{LanguageServerCandidate, LanguageServerMetadata};
#[cfg(feature = "local_fs")]
use crate::registry::Install;
use crate::registry::ServerManifest;

/// `version_arg` value that skips running the server and only checks it is on PATH, for servers
/// with no argument that exits cleanly.
#[cfg(feature = "local_fs")]
const NO_VERSION_ARG: &str = "none";

#[cfg(feature = "local_fs")]
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Where a server is installed; PATH wins over the data directory, as at startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallState {
    NotInstalled,
    DataDir,
    Path,
}

/// Detects, installs and locates a server from its manifest.
#[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
pub struct ManifestCandidate {
    manifest: ServerManifest,
    client: Arc<http_client::Client>,
}

impl ManifestCandidate {
    pub fn new(manifest: ServerManifest, client: Arc<http_client::Client>) -> Self {
        Self { manifest, client }
    }

    /// `data_dir/<id>`, where this server is installed.
    pub fn install_dir(&self) -> PathBuf {
        warp_core::paths::data_dir().join(&self.manifest.id)
    }
}

#[cfg(feature = "local_fs")]
impl ManifestCandidate {
    fn probes(&self) -> bool {
        self.manifest.version_arg != NO_VERSION_ARG
    }

    /// How to run the data-dir install, if there is a working one.
    pub async fn find_installed_binary_config(
        &self,
        path_env_var: Option<&str>,
    ) -> Option<CustomBinaryConfig> {
        let config = match &self.manifest.install {
            Install::Npm { packages } => {
                let script = npm_bin_script(&self.install_dir(), packages, &self.manifest.command)?;
                let node = node_runtime::find_working_node_binary(path_env_var).await?;
                CustomBinaryConfig {
                    binary_path: node,
                    prepend_args: vec![script.to_string_lossy().into_owned()],
                }
            }
            Install::GithubRelease { binary, .. } => {
                let binary = platform_binary(binary);
                let versions = std::fs::read_dir(self.install_dir()).ok()?;
                let mut found = None;
                for version_dir in versions.flatten().map(|entry| entry.path()) {
                    if let Some(path) = find_by_suffix(&version_dir, &binary)
                        && self.binary_works(&path, path_env_var).await
                    {
                        found = Some(path);
                        break;
                    }
                }
                CustomBinaryConfig {
                    binary_path: found?,
                    prepend_args: vec![],
                }
            }
            Install::GoInstall { .. } => {
                let binary = platform_binary(&self.manifest.command);
                let mut candidates = vec![self.install_dir().join(&binary)];
                if let Some(gopath) = go_path(path_env_var).await {
                    candidates.push(gopath.join("bin").join(&binary));
                }
                let mut found = None;
                for path in candidates {
                    if path.is_file() && self.binary_works(&path, path_env_var).await {
                        found = Some(path);
                        break;
                    }
                }
                CustomBinaryConfig {
                    binary_path: found?,
                    prepend_args: vec![],
                }
            }
            Install::PathOnly { .. } => return None,
        };
        if matches!(self.manifest.install, Install::Npm { .. }) && self.probes() {
            let mut command = Command::new(&config.binary_path);
            if let Some(path) = path_env_var {
                command.env("PATH", path);
            }
            command
                .args(&config.prepend_args)
                .arg(&self.manifest.version_arg);
            if !probe(command).await {
                log::warn!(
                    "{} in the data directory failed its version check",
                    self.manifest.id
                );
                return None;
            }
        }
        Some(config)
    }

    async fn binary_works(&self, binary: &Path, path_env_var: Option<&str>) -> bool {
        if !self.probes() {
            return binary.is_file();
        }
        let mut command = Command::new(binary);
        if let Some(path) = path_env_var {
            command.env("PATH", path);
        }
        command.arg(&self.manifest.version_arg);
        probe(command).await
    }

    /// Where the server is installed.
    pub async fn install_state(&self, executor: &CommandBuilder) -> InstallState {
        if self.is_installed_on_path(executor).await {
            InstallState::Path
        } else if self.is_installed_in_data_dir(executor).await {
            InstallState::DataDir
        } else {
            InstallState::NotInstalled
        }
    }

    /// Deletes the data-dir install.
    pub async fn remove_installation(&self) -> anyhow::Result<()> {
        let dir = self.install_dir();
        if dir.exists() {
            async_fs::remove_dir_all(&dir)
                .await
                .with_context(|| format!("Failed to remove {}", dir.display()))?;
        }
        Ok(())
    }

    /// The first line `command <version_arg>` prints, when it looks like a version.
    pub async fn installed_version(&self, executor: &CommandBuilder) -> Option<String> {
        if !self.probes() {
            return None;
        }
        let mut command = match self
            .find_installed_binary_config(executor.path_env_var())
            .await
        {
            Some(config) if !self.is_installed_on_path(executor).await => {
                let mut command = executor.command(&config.binary_path);
                command.args(&config.prepend_args);
                command
            }
            _ => executor.command(&self.manifest.command),
        };
        command
            .arg(&self.manifest.version_arg)
            .stdin(std::process::Stdio::null());
        let output = command
            .output()
            .with_timeout(PROBE_TIMEOUT)
            .await
            .ok()?
            .ok()?;
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .filter(|line| line.chars().any(|c| c.is_ascii_digit()))
            .map(str::to_string)
    }

    async fn install_npm(
        &self,
        packages: &[String],
        metadata: &LanguageServerMetadata,
        executor: &CommandBuilder,
    ) -> anyhow::Result<()> {
        let npm = match Npm::find(executor).await {
            Some(npm) => npm,
            None => {
                log::info!("System Node.js not found or too old, installing custom Node.js");
                node_runtime::install_npm(&self.client).await?;
                Npm::Custom {
                    node: node_runtime::node_binary_path()?,
                    npm: node_runtime::npm_binary_path()?,
                }
            }
        };
        let mut specs = packages.to_vec();
        if let Some(first) = specs.first_mut() {
            *first = format!("{}@{}", npm_package_name(first), metadata.version);
        }
        npm_install(executor, &npm, &self.install_dir(), &specs).await
    }

    async fn install_github_release(
        &self,
        binary: &str,
        metadata: &LanguageServerMetadata,
        executor: &CommandBuilder,
    ) -> anyhow::Result<()> {
        let url = metadata.url.as_deref().unwrap_or_default();
        let asset_kind = AssetKind::from_filename(url)
            .with_context(|| format!("Unsupported archive format for asset: {url}"))?;
        let binary_path = install_from_github(
            &self.client,
            metadata,
            &self.manifest.id,
            &platform_binary(binary),
            asset_kind,
        )
        .await?;
        anyhow::ensure!(
            self.binary_works(&binary_path, executor.path_env_var())
                .await,
            "Installed {} binary at {} failed its version check",
            self.manifest.id,
            binary_path.display()
        );
        Ok(())
    }
}

/// The script `command` names in the `bin` of one of the packages installed in `install_dir`.
#[cfg(feature = "local_fs")]
fn npm_bin_script(install_dir: &Path, packages: &[String], command: &str) -> Option<PathBuf> {
    let modules = install_dir.join("node_modules");
    packages.iter().find_map(|package| {
        let name = npm_package_name(package);
        let package_dir = modules.join(name);
        let manifest = std::fs::read_to_string(package_dir.join("package.json")).ok()?;
        let manifest: serde_json::Value = serde_json::from_str(&manifest).ok()?;
        let script = match &manifest["bin"] {
            serde_json::Value::String(script) if name.rsplit('/').next() == Some(command) => {
                script.as_str()
            }
            serde_json::Value::Object(bins) => bins.get(command)?.as_str()?,
            _ => return None,
        };
        let script = package_dir.join(script);
        script.is_file().then_some(script)
    })
}

/// Runs a probe command with no stdin and reports whether it exited successfully in time.
#[cfg(feature = "local_fs")]
async fn probe(mut command: Command) -> bool {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    matches!(
        command.output().with_timeout(PROBE_TIMEOUT).await,
        Ok(Ok(output)) if output.status.success()
    )
}

/// Whether `command` resolves to a file on `path_env_var`.
#[cfg(feature = "local_fs")]
fn on_path(command: &str, path_env_var: Option<&str>) -> bool {
    let Some(path) = path_env_var else {
        return false;
    };
    let names: &[String] = if cfg!(windows) {
        &[
            format!("{command}.exe"),
            format!("{command}.cmd"),
            format!("{command}.bat"),
        ]
    } else {
        &[command.to_string()]
    };
    std::env::split_paths(path).any(|dir| names.iter().any(|name| dir.join(name).is_file()))
}

/// `$(go env GOPATH)`, first entry.
#[cfg(feature = "local_fs")]
async fn go_path(path_env_var: Option<&str>) -> Option<PathBuf> {
    let output = CommandBuilder::new(path_env_var.map(str::to_string))
        .command("go")
        .args(["env", "GOPATH"])
        .output()
        .await
        .ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    std::env::split_paths(stdout.trim()).find(|path| !path.as_os_str().is_empty())
}

/// The package name without a version: `typescript@5` → `typescript`, `@scope/pkg@1` →
/// `@scope/pkg`.
#[cfg(feature = "local_fs")]
fn npm_package_name(spec: &str) -> &str {
    match spec.rfind('@') {
        Some(index) if index > 0 => &spec[..index],
        _ => spec,
    }
}

#[cfg(feature = "local_fs")]
fn platform_binary(binary: &str) -> String {
    if cfg!(windows) {
        format!("{binary}.exe")
    } else {
        binary.to_string()
    }
}

/// Whether `root` holds one of `markers`; `*.ext` matches any file in `root` with that extension.
#[cfg(feature = "local_fs")]
pub(crate) fn has_root_marker(root: &Path, markers: &[String]) -> bool {
    let (patterns, files): (Vec<_>, Vec<_>) = markers.iter().partition(|m| m.starts_with("*."));
    if files.iter().any(|file| root.join(file).exists()) {
        return true;
    }
    if patterns.is_empty() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    patterns
                        .iter()
                        .any(|pattern| pattern.strip_prefix("*.") == Some(ext))
                })
    })
}

/// How npm is run: from the shell PATH, or through our custom node.
#[cfg(feature = "local_fs")]
pub(crate) enum Npm {
    System,
    Custom { node: PathBuf, npm: PathBuf },
}

#[cfg(feature = "local_fs")]
impl Npm {
    /// npm from the shell PATH, else an already-installed custom node; never installs node.
    pub(crate) async fn find(executor: &CommandBuilder) -> Option<Self> {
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

/// Runs `npm install --ignore-scripts <packages>` in `install_dir`.
#[cfg(feature = "local_fs")]
pub(crate) async fn npm_install(
    executor: &CommandBuilder,
    npm: &Npm,
    install_dir: &Path,
    packages: &[String],
) -> anyhow::Result<()> {
    async_fs::create_dir_all(install_dir)
        .await
        .with_context(|| format!("Failed to create {}", install_dir.display()))?;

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
        .current_dir(install_dir);

    let output = cmd.output().await.context("Failed to run npm install")?;
    anyhow::ensure!(
        output.status.success(),
        "npm install {} failed: {}",
        packages.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[async_trait]
#[cfg(feature = "local_fs")]
impl LanguageServerCandidate for ManifestCandidate {
    async fn should_suggest_for_repo(&self, path: &Path, executor: &CommandBuilder) -> bool {
        if !has_root_marker(path, &self.manifest.root_markers) {
            return false;
        }
        match &self.manifest.install {
            Install::GoInstall { .. } => {
                probe({
                    let mut command = executor.command("go");
                    command.arg("version");
                    command
                })
                .await
            }
            Install::Npm { .. } | Install::GithubRelease { .. } | Install::PathOnly { .. } => true,
        }
    }

    async fn is_installed_in_data_dir(&self, executor: &CommandBuilder) -> bool {
        self.find_installed_binary_config(executor.path_env_var())
            .await
            .is_some()
    }

    async fn is_installed_on_path(&self, executor: &CommandBuilder) -> bool {
        if !self.probes() {
            return on_path(&self.manifest.command, executor.path_env_var());
        }
        let mut command = executor.command(&self.manifest.command);
        command.arg(&self.manifest.version_arg);
        probe(command).await
    }

    async fn install(
        &self,
        metadata: LanguageServerMetadata,
        executor: &CommandBuilder,
    ) -> anyhow::Result<()> {
        log::info!("Installing {} {}", self.manifest.id, metadata.version);
        match &self.manifest.install {
            Install::Npm { packages } => self.install_npm(packages, &metadata, executor).await,
            Install::GithubRelease { binary, .. } => {
                self.install_github_release(binary, &metadata, executor)
                    .await
            }
            Install::GoInstall { package } => {
                let output = executor
                    .command("go")
                    .arg("install")
                    .arg(format!("{package}@latest"))
                    .output()
                    .await
                    .context("Failed to run go install")?;
                anyhow::ensure!(
                    output.status.success(),
                    "Failed to install {}: {}",
                    self.manifest.id,
                    String::from_utf8_lossy(&output.stderr)
                );
                Ok(())
            }
            Install::PathOnly { hint } => anyhow::bail!(
                "{} is not installable from Coconut. {}",
                self.manifest.command,
                hint.as_deref().unwrap_or("Install it on your PATH.")
            ),
        }
    }

    async fn fetch_latest_server_metadata(&self) -> anyhow::Result<LanguageServerMetadata> {
        match &self.manifest.install {
            Install::Npm { packages } => {
                let package = packages
                    .first()
                    .map(|p| npm_package_name(p))
                    .context("npm install lists no packages")?;
                let version = node_runtime::fetch_npm_package_version(&self.client, package)
                    .await
                    .with_context(|| format!("Failed to fetch {package} version from npm"))?;
                Ok(LanguageServerMetadata {
                    version,
                    url: None,
                    digest: None,
                })
            }
            Install::GithubRelease { repo, assets, .. } => {
                let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
                let asset = assets.get(&platform).with_context(|| {
                    format!(
                        "{} publishes no release asset for {platform}",
                        self.manifest.id
                    )
                })?;
                let (owner, name) = repo
                    .split_once('/')
                    .with_context(|| format!("`repo` must be owner/name, got {repo}"))?;
                fetch_latest_metadata_from_github_dynamic_asset(&self.client, owner, name, |tag| {
                    asset.replace("{tag}", tag)
                })
                .await
            }
            Install::GoInstall { .. } | Install::PathOnly { .. } => Ok(LanguageServerMetadata {
                version: "latest".to_string(),
                url: None,
                digest: None,
            }),
        }
    }
}

#[cfg(all(not(feature = "local_fs"), not(target_arch = "wasm32")))]
impl ManifestCandidate {
    /// How to run the data-dir install; there is none in this build.
    pub async fn find_installed_binary_config(
        &self,
        _path_env_var: Option<&str>,
    ) -> Option<crate::language_server_candidate::CustomBinaryConfig> {
        None
    }
}

#[async_trait]
#[cfg(not(feature = "local_fs"))]
impl LanguageServerCandidate for ManifestCandidate {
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
        anyhow::bail!("Language servers cannot be installed in this build")
    }

    async fn fetch_latest_server_metadata(&self) -> anyhow::Result<LanguageServerMetadata> {
        anyhow::bail!("Language servers cannot be installed in this build")
    }
}

#[cfg(all(test, feature = "local_fs"))]
#[path = "candidate_tests.rs"]
mod tests;
