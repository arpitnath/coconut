use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
#[cfg(not(target_arch = "wasm32"))]
use command::r#async::Command;
use lsp_types::{
    ClientCapabilities, ClientInfo, DidChangeWatchedFilesClientCapabilities,
    DynamicRegistrationClientCapabilities, GotoCapability, HoverClientCapabilities,
    InitializeParams, MarkupKind, PublishDiagnosticsClientCapabilities,
    TextDocumentClientCapabilities, TextDocumentSyncClientCapabilities, Uri,
    WindowClientCapabilities, WorkDoneProgressParams, WorkspaceClientCapabilities, WorkspaceFolder,
};
use serde_json::Value;

#[cfg(not(target_arch = "wasm32"))]
use crate::LanguageServerCandidate;
use crate::registry::{ServerId, ServerManifest};

/// Result of resolving an LSP server command, including the command and init params.
#[cfg(not(target_arch = "wasm32"))]
pub struct ResolvedLspCommand {
    pub command: Command,
    pub params: InitializeParams,
}

pub use language_id::LanguageId;

/// Configuration for spawning an LSP server process.
#[derive(Clone)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub struct LspServerConfig {
    server_id: ServerId,
    manifest: ServerManifest,
    initial_workspace: PathBuf,
    /// The local PATH variable set when starting the server. This is needed when the app is started
    /// without a shell based parent process.
    /// TODO(kevin): This might not be sufficient for all cases (e.g. user might remove LSP from PATH).
    path_env_var: Option<String>,
    client_name: String,
    /// Shared HTTP client used for LSP installation checks and downloads.
    client: Arc<http_client::Client>,
    /// Optional path relative to the LSP log namespace for server stderr output.
    log_relative_path: Option<PathBuf>,
    /// User settings for this server, served through `workspace/configuration`.
    settings: Value,
}

impl fmt::Debug for LspServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LspServerConfig")
            .field("server_id", &self.server_id)
            .field("initial_workspace", &self.initial_workspace)
            .field("path_env_var", &self.path_env_var)
            .field("client_name", &self.client_name)
            .field("log_relative_path", &self.log_relative_path)
            .field("settings", &self.settings)
            .finish()
    }
}

impl LspServerConfig {
    pub fn new(
        server_id: ServerId,
        initial_workspace: PathBuf,
        path_env_var: Option<String>,
        client_name: String,
        client: Arc<http_client::Client>,
    ) -> Self {
        Self {
            server_id,
            manifest: server_id.manifest(),
            initial_workspace,
            path_env_var,
            client_name,
            client,
            log_relative_path: None,
            settings: Value::Null,
        }
    }

    /// Sets the user settings sent to the server.
    pub fn with_settings(mut self, settings: Value) -> Self {
        self.settings = settings;
        self
    }

    pub(crate) fn settings(&self) -> &Value {
        &self.settings
    }

    /// Sets the relative log path for this server's stderr output.
    pub fn with_log_relative_path(mut self, log_relative_path: PathBuf) -> Self {
        self.log_relative_path = Some(log_relative_path);
        self
    }
    /// Returns the relative log path if configured.
    pub fn log_relative_path(&self) -> Option<&PathBuf> {
        self.log_relative_path.as_ref()
    }

    /// Returns the initial workspace path.
    pub fn initial_workspace(&self) -> &Path {
        &self.initial_workspace
    }

    pub(crate) fn server_name(&self) -> String {
        self.server_id.to_string()
    }

    /// The candidate that installs and locates this server, with the PATH it starts with.
    #[cfg(all(not(target_arch = "wasm32"), feature = "local_fs"))]
    pub(crate) fn candidate(&self) -> (crate::ManifestCandidate, crate::CommandBuilder) {
        (
            crate::ManifestCandidate::new(self.manifest.clone(), self.client.clone()),
            crate::CommandBuilder::new(self.path_env_var.clone()),
        )
    }

    pub(crate) fn manifest_name(&self) -> &str {
        &self.manifest.name
    }

    pub(crate) fn languages(&self) -> &[LanguageId] {
        &self.manifest.languages
    }

    pub(crate) fn formatting_allowed(&self) -> bool {
        self.manifest.formatting
    }

    /// Creates the command and init params for the LSP server.
    ///
    /// PATH takes precedence over custom installations, except for npm servers, which only
    /// run from our installation. If the binary is available and working on PATH, we use
    /// that. Otherwise, we fall back to our custom installation.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn command_and_params(self) -> Result<ResolvedLspCommand> {
        let executor = crate::CommandBuilder::new(self.path_env_var.clone());
        let candidate = crate::ManifestCandidate::new(self.manifest.clone(), self.client.clone());
        let is_working_on_path = candidate.is_installed_on_path(&executor).await;
        let mut custom_binary_config = if is_working_on_path {
            None
        } else {
            candidate
                .find_installed_binary_config(executor.path_env_var())
                .await
        };

        // An enabled npm server with no working install is one set up before Coconut ran npm
        // servers on its own pinned Node, or before a Node bump: install it again rather than
        // leave it failing with nothing to click.
        if custom_binary_config.is_none()
            && matches!(self.manifest.install, crate::registry::Install::Npm { .. })
        {
            log::info!(
                "Installing {} on Coconut's Node before starting it",
                self.manifest.id
            );
            let metadata = candidate.fetch_latest_server_metadata().await?;
            candidate.install(metadata, &executor).await?;
            custom_binary_config = candidate
                .find_installed_binary_config(executor.path_env_var())
                .await;
        }

        if !is_working_on_path && custom_binary_config.is_none() {
            anyhow::bail!(
                "{} is not installed. Binary was not found on PATH and no custom installation exists",
                self.manifest.command
            );
        }

        let mut command = match &custom_binary_config {
            Some(config) => {
                let mut command = executor.command(&config.binary_path);
                command.args(&config.prepend_args);
                command
            }
            None => executor.command(&self.manifest.command),
        };
        command.args(&self.manifest.args);

        // Servers like rust-analyzer discover the project from the working directory.
        command.current_dir(&self.initial_workspace);

        log::info!(
            "LSP {} starting with custom_binary_config: {:?}",
            self.server_id,
            custom_binary_config
        );

        let mut params = default_init_params(&self.initial_workspace, self.client_name)?;
        params.initialization_options =
            initialization_options(&self.manifest, &self.initial_workspace);

        Ok(ResolvedLspCommand { command, params })
    }

    pub(crate) fn server_id(&self) -> ServerId {
        self.server_id
    }
}

/// The manifest's static options, unless a server computes them per workspace.
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(feature = "local_fs"), allow(unused_variables))]
fn initialization_options(manifest: &ServerManifest, workspace: &Path) -> Option<Value> {
    #[cfg(feature = "local_fs")]
    if manifest.id == crate::typescript::SERVER_ID
        && let Some(options) = crate::typescript::initialization_options(workspace)
    {
        return Some(options);
    }
    manifest.initialization_options.clone()
}

/// The value at a dotted `section` of `settings`; the whole object without a section, `Null`
/// when the path is missing.
pub(crate) fn configuration_section(settings: &Value, section: Option<&str>) -> Value {
    let Some(section) = section.filter(|s| !s.is_empty()) else {
        return settings.clone();
    };
    section
        .split('.')
        .try_fold(settings, |value, key| value.get(key))
        .cloned()
        .unwrap_or(Value::Null)
}

pub fn path_to_lsp_uri(path: &Path) -> Result<Uri> {
    if !path.is_absolute() {
        return Err(anyhow::anyhow!("Path must be absolute: {}", path.display()));
    }

    // url::Url::from_file_path handles percent-encoding internally but is not
    // available on WASM. LSP is not supported on WASM either, so the fallback
    // is a simple string concatenation.
    #[cfg(not(target_arch = "wasm32"))]
    {
        let url = url::Url::from_file_path(path).map_err(|()| {
            anyhow::anyhow!("Failed to convert path to file URI: {}", path.display())
        })?;

        // The url crate doesn't encode brackets, but LSP requires them to be
        // percent-encoded (e.g. Next.js [slug].tsx routes).
        let uri_str = url.as_str().replace('[', "%5B").replace(']', "%5D");

        uri_str.parse::<Uri>().map_err(anyhow::Error::from)
    }

    #[cfg(target_arch = "wasm32")]
    {
        let path_str = path.to_string_lossy();
        let uri_string = format!("file://{path_str}");
        uri_string.parse::<Uri>().map_err(anyhow::Error::from)
    }
}

pub fn lsp_uri_to_path(uri: &Uri) -> Result<PathBuf> {
    // Validate this is a file URI
    let scheme = uri.scheme().map(|s| s.as_str());
    if scheme != Some("file") {
        return Err(anyhow::anyhow!("Invalid file URI: {}", uri.as_str()));
    }

    // Decode percent-encoded characters (e.g., %40 -> @)
    // This is necessary because LSP servers return URL-encoded paths
    let decoded_path = uri
        .path()
        .as_estr()
        .decode()
        .into_string()
        .map_err(|e| anyhow::anyhow!("Invalid UTF-8 in URI path: {e}"))?;

    let mut path_str: &str = decoded_path.as_ref();

    // Windows URIs are formatted like: file:///C:/path/to/file
    // The path component is `/C:/path/to/file`, strip the leading slash.
    if cfg!(windows) {
        path_str = path_str.strip_prefix('/').unwrap_or(path_str);
        return Ok(PathBuf::from(path_str.replace('/', "\\")));
    }

    Ok(PathBuf::from(path_str))
}

fn path_to_workspace_folder(path: &Path) -> Result<WorkspaceFolder> {
    path_to_lsp_uri(path).map(|url| WorkspaceFolder {
        uri: url,
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
    })
}

fn default_client_capabilities() -> ClientCapabilities {
    ClientCapabilities {
        workspace: Some(WorkspaceClientCapabilities {
            configuration: Some(true),
            did_change_configuration: Some(DynamicRegistrationClientCapabilities {
                dynamic_registration: Some(false),
            }),
            did_change_watched_files: Option::from(DidChangeWatchedFilesClientCapabilities {
                dynamic_registration: Some(true),
                relative_pattern_support: Some(true),
            }),
            ..Default::default()
        }),
        window: Some(WindowClientCapabilities {
            work_done_progress: Some(true),
            ..Default::default()
        }),
        text_document: Some(TextDocumentClientCapabilities {
            synchronization: Some(TextDocumentSyncClientCapabilities {
                dynamic_registration: Some(true),
                will_save: Some(false),
                will_save_wait_until: Some(false),
                did_save: Some(true),
            }),
            definition: Some(GotoCapability {
                dynamic_registration: Some(false),
                link_support: Some(true),
            }),
            hover: Some(HoverClientCapabilities {
                dynamic_registration: Some(false),
                // Request Markdown content from the LSP for hover responses.
                // This enables proper syntax highlighting in hover tooltips.
                content_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
            }),
            rename: Some(lsp_types::RenameClientCapabilities {
                dynamic_registration: Some(false),
                prepare_support: Some(false),
                prepare_support_default_behavior: None,
                honors_change_annotations: Some(false),
            }),
            code_action: Some(lsp_types::CodeActionClientCapabilities {
                code_action_literal_support: Some(lsp_types::CodeActionLiteralSupport {
                    code_action_kind: lsp_types::CodeActionKindLiteralSupport {
                        value_set: [
                            "quickfix",
                            "refactor",
                            "refactor.extract",
                            "refactor.inline",
                            "refactor.rewrite",
                            "source",
                            "source.organizeImports",
                        ]
                        .map(String::from)
                        .to_vec(),
                    },
                }),
                disabled_support: Some(true),
                ..Default::default()
            }),
            signature_help: Some(lsp_types::SignatureHelpClientCapabilities {
                signature_information: Some(lsp_types::SignatureInformationSettings {
                    documentation_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
                    parameter_information: Some(lsp_types::ParameterInformationSettings {
                        label_offset_support: Some(true),
                    }),
                    active_parameter_support: Some(true),
                }),
                context_support: Some(true),
                ..Default::default()
            }),
            completion: Some(lsp_types::CompletionClientCapabilities {
                completion_item: Some(lsp_types::CompletionItemCapability {
                    // Plain insertions only: tabstop editing is not implemented, and servers
                    // send plain text when told snippets are unsupported.
                    snippet_support: Some(false),
                    documentation_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
                    resolve_support: Some(lsp_types::CompletionItemCapabilityResolveSupport {
                        properties: vec![
                            "documentation".to_string(),
                            "detail".to_string(),
                            "additionalTextEdits".to_string(),
                        ],
                    }),
                    ..Default::default()
                }),
                context_support: Some(true),
                ..Default::default()
            }),
            publish_diagnostics: Some(PublishDiagnosticsClientCapabilities {
                version_support: Some(true),
                related_information: Some(true),
                ..Default::default()
            }),
            document_symbol: Some(lsp_types::DocumentSymbolClientCapabilities {
                hierarchical_document_symbol_support: Some(true),
                ..Default::default()
            }),
            call_hierarchy: Some(lsp_types::CallHierarchyClientCapabilities {
                dynamic_registration: Some(false),
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

// `root_uri` and `root_path` are deprecated in LSP in favour of `workspace_folders`, but servers
// still read them: typescript-language-server locates the project's own TypeScript under
// `root_uri` and otherwise falls back to a global install, which may not exist or may be a
// version without tsserver.
#[allow(deprecated)]
pub fn default_init_params(workspace_uri: &Path, client_name: String) -> Result<InitializeParams> {
    let workspace_folder = path_to_workspace_folder(workspace_uri)?;

    Ok(InitializeParams {
        process_id: Some(std::process::id()),
        root_uri: Some(workspace_folder.uri.clone()),
        root_path: Some(workspace_uri.to_string_lossy().into_owned()),
        capabilities: default_client_capabilities(),
        workspace_folders: Some(vec![workspace_folder]),
        client_info: Some(ClientInfo {
            name: client_name,
            version: option_env!("GIT_RELEASE_TAG").map(|s| s.to_string()),
        }),
        locale: None,
        work_done_progress_params: WorkDoneProgressParams::default(),
        ..Default::default()
    })
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
