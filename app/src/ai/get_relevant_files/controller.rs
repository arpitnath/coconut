use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ai::index::locations::CodeContextLocation;
use warpui::{AppContext, Entity, ModelContext};

use crate::ai::agent::{AIAgentActionId, SearchCodebaseFailureReason, SearchCodebaseResult};
use crate::ai::blocklist::SessionContext;
use crate::server::team_scope::RequestTeamScope;

#[derive(Debug)]
pub enum GetRelevantFilesControllerEvent {
    Success {
        action_id: AIAgentActionId,
        result: GetRelevantFilesControllerResult,
    },
    Error {
        action_id: AIAgentActionId,
    },
}

impl GetRelevantFilesControllerEvent {
    pub fn action_id(&self) -> &AIAgentActionId {
        match self {
            GetRelevantFilesControllerEvent::Success { action_id, .. } => action_id,
            GetRelevantFilesControllerEvent::Error { action_id } => action_id,
        }
    }
}

#[derive(Debug)]
pub enum GetRelevantFilesControllerResult {
    Locations(Arc<HashSet<CodeContextLocation>>),
    SearchResult(SearchCodebaseResult),
}

pub enum GetRelevantFilesRequestTarget {
    Local {
        directory: PathBuf,
    },
    Remote {
        session_context: SessionContext,
        requested_codebase_path: Option<String>,
    },
}
#[derive(Debug, thiserror::Error)]
pub enum GetRelevantFilesError {
    #[error("Repo outline is still being computed.")]
    Pending,
    #[error("Failed to create outline.")]
    CreateFailed,
    #[error("Failed to create outline.")]
    Missing,
}

#[derive(Default)]
pub struct GetRelevantFilesController;

impl GetRelevantFilesController {
    pub fn new(_ctx: &mut ModelContext<Self>) -> Self {
        Self
    }

    pub fn send_request(
        &mut self,
        target: GetRelevantFilesRequestTarget,
        _query: String,
        _partial_path_segments: Option<&Vec<String>>,
        action_id: AIAgentActionId,
        _team_scope: RequestTeamScope,
        ctx: &mut ModelContext<Self>,
    ) -> Result<(), GetRelevantFilesError> {
        match target {
            GetRelevantFilesRequestTarget::Local { .. } => Err(GetRelevantFilesError::Missing),
            GetRelevantFilesRequestTarget::Remote { .. } => {
                ctx.emit(GetRelevantFilesControllerEvent::Success {
                    action_id,
                    result: GetRelevantFilesControllerResult::SearchResult(
                        SearchCodebaseResult::Failed {
                            reason: SearchCodebaseFailureReason::CodebaseNotIndexed,
                            message: "Codebase search is not available.".to_string(),
                        },
                    ),
                });
                Ok(())
            }
        }
    }

    pub fn root_directory_for_search(&self, _directory: &Path, _app: &AppContext) -> Option<PathBuf> {
        None
    }

    pub fn root_directory_for_remote_search(
        &self,
        _session_context: &SessionContext,
        _requested_codebase_path: Option<&str>,
        _app: &AppContext,
    ) -> Option<PathBuf> {
        None
    }

    pub fn cancel_request_for_action(
        &mut self,
        _action_id: &AIAgentActionId,
        _ctx: &mut ModelContext<Self>,
    ) {
    }
}

impl Entity for GetRelevantFilesController {
    type Event = GetRelevantFilesControllerEvent;
}
