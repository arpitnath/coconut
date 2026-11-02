mod command_builder;
pub use command_builder::CommandBuilder;

mod candidate;
pub use candidate::{InstallState, ManifestCandidate};
mod config;
mod language_server_candidate;
#[cfg(not(target_arch = "wasm32"))]
pub use language_server_candidate::CustomBinaryConfig;
pub use language_server_candidate::LanguageServerCandidate;
pub mod install;
mod manager;
mod model;
pub mod registry;
mod requests;
pub use requests::{RequestKind, merge_completions, should_replay};

#[cfg_attr(not(target_family = "wasm"), path = "server_repo_watcher.rs")]
#[cfg_attr(target_family = "wasm", path = "server_repo_watcher_wasm.rs")]
mod server_repo_watcher;

mod service;
#[cfg(not(target_arch = "wasm32"))]
mod transport;
pub mod types;
#[cfg(feature = "local_fs")]
mod typescript;

pub mod encoding;

pub use config::{
    LanguageId, LspServerConfig, default_init_params, lsp_uri_to_path, path_to_lsp_uri,
};
pub use jsonrpc::{JsonRpcService, ServerNotificationEvent, Transport};
pub use lsp_types::notification::{self};
pub use lsp_types::{Position, Range};
pub use manager::{LspManagerModel, LspManagerModelEvent};
pub use model::{
    BackgroundTaskInfo, DocumentDiagnostics, LanguageServerId, LspCapability, LspEvent,
    LspServerModel, LspState,
};
pub use registry::{
    Install, Origin, ServerId, ServerManifest, ServerRegistry, registry, reload_registry,
    server_for, user_manifest_dir,
};
pub use service::LspService;
pub use types::{HoverContents, HoverResult, MarkupKind, ReferenceLocation};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LspServerLogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl std::fmt::Display for LspServerLogLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let level = match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        };
        f.write_str(level)
    }
}

use std::sync::Arc;

use anyhow::Result;
#[cfg(not(target_arch = "wasm32"))]
use simple_logger::SimpleLogger;
use warpui_core::AppContext;
use warpui_core::r#async::executor::Background;

pub struct LspServiceInitializationResult {
    pub service: LspService,
    pub channel: async_channel::Receiver<ServerNotificationEvent>,
}

/// Creates a complete LspService from an LSP server configuration.
///
/// If `logger` is provided, stderr output from the LSP server will be written
/// to its file for debugging purposes.
#[cfg(not(target_arch = "wasm32"))]
pub async fn spawn_lsp_service(
    config: LspServerConfig,
    executor: Arc<Background>,
    logger: Option<SimpleLogger>,
) -> Result<LspServiceInitializationResult> {
    let workspace_root = config.initial_workspace().to_path_buf();
    let settings = config.settings().clone();

    let resolved = match config.command_and_params().await {
        Ok(resolved) => resolved,
        Err(e) => {
            if let Some(ref logger) = logger {
                logger.log(format!("[startup error] {e}"));
            }
            return Err(e);
        }
    };

    let transport = match transport::ProcessTransport::new(
        resolved.command,
        executor.clone(),
        logger.clone(),
    ) {
        Ok(transport) => transport,
        Err(e) => {
            if let Some(ref logger) = logger {
                logger.log(format!("[startup error] {e}"));
            }
            return Err(e);
        }
    };

    let jsonrpc_service = JsonRpcService::new(
        Box::new(transport),
        executor,
        lsp_types::error_codes::REQUEST_FAILED,
    );

    let (notify_tx, notify_rx) = async_channel::unbounded::<ServerNotificationEvent>();
    let mut service = LspService::new(
        jsonrpc_service,
        notify_tx,
        workspace_root,
        settings,
        logger.clone(),
    )?;

    if let Err(e) = service.initialize(resolved.params).await {
        if let Some(ref logger) = logger {
            logger.log(format!("[startup error] {e}"));
        }
        return Err(e);
    }

    Ok(LspServiceInitializationResult {
        service,
        channel: notify_rx,
    })
}

#[cfg(target_arch = "wasm32")]
pub async fn spawn_lsp_service(
    _config: LspServerConfig,
    _executor: Arc<Background>,
    _logger: Option<()>,
) -> Result<LspServiceInitializationResult> {
    Err(anyhow::anyhow!("LSP is not supported in WASM environments"))
}

pub fn init(app: &mut AppContext) {
    app.add_singleton_model(|_| LspManagerModel::new());
}
