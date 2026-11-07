#![cfg_attr(target_family = "wasm", allow(dead_code))]

use std::collections::{HashMap, HashSet};
use std::path::Path;

use warp_util::git::run_git_command;

use super::edit_log::parse_records;
use super::session_names::display_name;

/// The agent sessions that changed a file since its last commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Touch {
    /// Session id and agent, oldest first.
    pub sessions: Vec<(String, String)>,
    /// The newest turn's prompt line.
    pub prompt: String,
}

impl Touch {
    /// The session's display name, or "<n> sessions".
    pub fn label(&self) -> String {
        match self.sessions.as_slice() {
            [(id, agent)] => display_name(id, agent),
            many => format!("{} sessions", many.len()),
        }
    }

    pub fn tooltip(&self) -> String {
        format!("{} · {}", self.label(), self.prompt)
    }
}

/// Which of `paths` (relative to `repo_root`) an agent turn changed after the file's last commit,
/// or at all when it has no commit.
pub async fn touched(repo_root: &Path, log: &Path, paths: &[String]) -> HashMap<String, Touch> {
    let root = dunce::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let root_text = root.to_string_lossy();
    let wanted: HashSet<&str> = paths.iter().map(String::as_str).collect();
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let mut by_path: HashMap<String, Vec<_>> = HashMap::new();
    for record in parse_records(&text) {
        if record.repo_root == root_text && wanted.contains(record.path.as_str()) {
            by_path.entry(record.path.clone()).or_default().push(record);
        }
    }
    let mut result = HashMap::new();
    for (path, mut records) in by_path {
        let committed = run_git_command(&root, &["log", "-1", "--format=%ct", "--", &path])
            .await
            .ok()
            .and_then(|out| out.trim().parse::<i64>().ok());
        if let Some(committed) = committed {
            records.retain(|record| record.ended.timestamp() > committed);
        }
        records.sort_by_key(|record| record.ended);
        let Some(latest) = records.last() else {
            continue;
        };
        let prompt = latest.prompt.clone();
        let mut sessions: Vec<(String, String)> = Vec::new();
        for record in &records {
            if !sessions.iter().any(|(id, _)| *id == record.session_id) {
                sessions.push((record.session_id.clone(), record.agent.clone()));
            }
        }
        result.insert(path, Touch { sessions, prompt });
    }
    result
}
