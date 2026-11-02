pub mod clangd;
pub mod go;
pub mod pyright;
pub mod rust;
pub mod typescript_language_server;

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;

#[cfg(not(target_arch = "wasm32"))]
use crate::language_server_candidate::CustomBinaryConfig;
use crate::language_server_candidate::LanguageServerMetadata;
use crate::{CommandBuilder, LanguageServerCandidate, ServerId};

pub(crate) fn candidate_for(
    id: ServerId,
    client: Arc<http_client::Client>,
) -> Box<dyn LanguageServerCandidate> {
    match id.as_str() {
        "rust-analyzer" => Box::new(rust::RustAnalyzerCandidate::new(client)),
        "gopls" => Box::new(go::GoPlsCandidate::new(client)),
        "pyright" => Box::new(pyright::PyrightCandidate::new(client)),
        "typescript-language-server" => {
            Box::new(typescript_language_server::TypeScriptLanguageServerCandidate::new(client))
        }
        "clangd" => Box::new(clangd::ClangdCandidate::new(client)),
        _ => Box::new(Unregistered),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) async fn find_installed_binary_config(
    id: ServerId,
    path_env_var: Option<&str>,
) -> Option<CustomBinaryConfig> {
    match id.as_str() {
        "rust-analyzer" => rust::RustAnalyzerCandidate::find_installed_binary_in_data_dir()
            .await
            .map(|path| CustomBinaryConfig {
                binary_path: path,
                prepend_args: vec![],
            }),
        "pyright" => pyright::PyrightCandidate::find_installed_binary_config(path_env_var).await,
        "typescript-language-server" => {
            typescript_language_server::TypeScriptLanguageServerCandidate::find_installed_binary_config(path_env_var).await
        }
        "clangd" => clangd::ClangdCandidate::find_installed_binary_in_data_dir()
            .await
            .map(|path| CustomBinaryConfig {
                binary_path: path,
                prepend_args: vec![],
            }),
        _ => None,
    }
}

struct Unregistered;

#[async_trait]
impl LanguageServerCandidate for Unregistered {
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
        anyhow::bail!("no installer for this server")
    }

    async fn fetch_latest_server_metadata(&self) -> anyhow::Result<LanguageServerMetadata> {
        anyhow::bail!("no installer for this server")
    }
}
