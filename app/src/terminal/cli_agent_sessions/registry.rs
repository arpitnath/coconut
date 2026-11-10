//! Every live CLI agent session across windows, resolved to the tab it runs in.
use std::cmp::Reverse;
use std::time::Duration;

use instant::Instant;
use warpui::{AppContext, EntityId, SingletonEntity, WindowId};

use super::{BlockedSource, CLIAgentSessionStatus, CLIAgentSessionsModel};
use crate::projects::ProjectsModel;
use crate::terminal::CLIAgent;
use crate::workspace::WorkspaceRegistry;

/// Where a session's terminal lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSessionLocation {
    pub window_id: WindowId,
    pub pane_group_id: EntityId,
    pub tab_index: usize,
    pub tab_title: String,
    /// Name of the project bound to the tab's group, if any.
    pub project_name: Option<String>,
}

/// A live CLI agent session and the tab it runs in.
#[derive(Debug, Clone)]
pub struct AgentSessionEntry {
    pub terminal_view_id: EntityId,
    pub session_id: Option<String>,
    pub agent: CLIAgent,
    pub status: CLIAgentSessionStatus,
    pub status_since: Instant,
    pub query: Option<String>,
    pub summary: Option<String>,
    pub cwd: Option<String>,
    pub transcript_path: Option<String>,
    pub location: AgentSessionLocation,
}

/// All sessions whose terminal is still in a tab of some window, in display order.
pub fn agent_sessions(app: &AppContext) -> Vec<AgentSessionEntry> {
    let model = CLIAgentSessionsModel::as_ref(app);
    let projects = ProjectsModel::as_ref(app);
    let mut entries = Vec::new();
    for (window_id, workspace) in WorkspaceRegistry::as_ref(app).all_workspaces(app) {
        let workspace = workspace.as_ref(app);
        for (tab_index, tab) in workspace.tabs.iter().enumerate() {
            let pane_group = tab.pane_group.as_ref(app);
            let project_name = tab
                .group_id
                .and_then(|group_id| workspace.tab_groups.get(&group_id))
                .and_then(|group| {
                    let project = group.project.as_ref()?;
                    projects
                        .get(project)
                        .map(|config| config.name.clone())
                        .or_else(|| group.name.clone())
                });
            for terminal_view in pane_group.terminal_views(app) {
                let terminal_view_id = terminal_view.id();
                let Some(session) = model.session(terminal_view_id) else {
                    continue;
                };
                let context = &session.session_context;
                entries.push(AgentSessionEntry {
                    terminal_view_id,
                    session_id: context.session_id.clone(),
                    agent: session.agent,
                    status: session.status.clone(),
                    status_since: model
                        .status_since(terminal_view_id)
                        .unwrap_or_else(Instant::now),
                    query: context.latest_user_prompt(),
                    summary: context.title_like_text(),
                    cwd: context.cwd.clone(),
                    transcript_path: context.transcript_path.clone(),
                    location: AgentSessionLocation {
                        window_id,
                        pane_group_id: tab.pane_group.id(),
                        tab_index,
                        tab_title: pane_group.display_title(app),
                        project_name: project_name.clone(),
                    },
                });
            }
        }
    }
    entries.sort_by_key(|entry| sort_key(&entry.status, entry.status_since));
    entries
}

/// Blocked sessions first, then in-progress ones, then the rest; most recent change first
/// within each bucket.
pub fn sort_key(status: &CLIAgentSessionStatus, since: Instant) -> (u8, Reverse<Instant>) {
    let bucket = match status {
        CLIAgentSessionStatus::Blocked {
            source:
                BlockedSource::QuestionAsked
                | BlockedSource::NeedsInput
                | BlockedSource::PermissionRequest,
            ..
        } => 0,
        CLIAgentSessionStatus::InProgress => 1,
        CLIAgentSessionStatus::Success
        | CLIAgentSessionStatus::Failed { .. }
        | CLIAgentSessionStatus::Cancelled => 2,
    };
    (bucket, Reverse(since))
}

/// Compact time-in-state label: "12 s", "3 min", "2 h", "4 d".
pub fn format_time_in_state(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        3600..86400 => format!("{} h", secs / 3600),
        _ => format!("{} d", secs / 86400),
    }
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
