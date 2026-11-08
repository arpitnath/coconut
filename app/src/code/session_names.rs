#![cfg_attr(target_family = "wasm", allow(dead_code))]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::RwLock;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use warpui::{Entity, ModelContext, SingletonEntity};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEntry {
    pub name: Option<String>,
    /// The title the agent's own session carries, such as Claude Code's `/rename`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_title: Option<String>,
    pub agent: String,
    pub first_seen: DateTime<Utc>,
    pub project: Option<String>,
}

static REGISTRY: RwLock<BTreeMap<String, SessionEntry>> = RwLock::new(BTreeMap::new());

fn registry_path() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join(".coconut/sessions.json"))
}

fn save(entries: &BTreeMap<String, SessionEntry>) {
    let Some(path) = registry_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match serde_json::to_string_pretty(entries) {
        Ok(text) => {
            if let Err(err) = std::fs::write(&path, text) {
                log::warn!("Failed to write {}: {err}", path.display());
            }
        }
        Err(err) => log::warn!("Failed to encode session names: {err}"),
    }
}

/// The user's name for a session, else the agent's own title for it, else "<agent> <n>" by order
/// of first sight among the agent's sessions in the same project.
pub fn display_name(session_id: &str, agent: &str) -> String {
    let Ok(entries) = REGISTRY.read() else {
        return agent.to_string();
    };
    let Some(entry) = entries.get(session_id) else {
        return agent.to_string();
    };
    if let Some(name) = entry.name.as_ref().or(entry.agent_title.as_ref()) {
        return name.clone();
    }
    let earlier = entries
        .iter()
        .filter(|(id, other)| {
            other.agent == entry.agent
                && other.project == entry.project
                && (other.first_seen, id.as_str()) < (entry.first_seen, session_id)
        })
        .count();
    format!("{} {}", entry.agent, earlier + 1)
}

/// The latest `custom-title` entry Claude Code wrote to a transcript.
pub fn custom_title(transcript: &str) -> Option<String> {
    transcript
        .lines()
        .rev()
        .filter(|line| line.contains("\"custom-title\""))
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|entry| entry.get("type").and_then(|kind| kind.as_str()) == Some("custom-title"))
        .and_then(|entry| Some(entry.get("customTitle")?.as_str()?.trim().to_string()))
        .filter(|title| !title.is_empty())
}

pub struct SessionNamesChanged;

pub struct SessionNames;

impl SessionNames {
    pub fn new(_: &mut ModelContext<Self>) -> Self {
        let loaded = registry_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        if let Ok(mut entries) = REGISTRY.write() {
            *entries = loaded;
        }
        Self
    }

    pub fn register(
        &mut self,
        session_id: &str,
        agent: &str,
        project: Option<String>,
        ctx: &mut ModelContext<Self>,
    ) {
        let Ok(mut entries) = REGISTRY.write() else {
            return;
        };
        if entries.contains_key(session_id) {
            return;
        }
        entries.insert(
            session_id.to_string(),
            SessionEntry {
                name: None,
                agent_title: None,
                agent: agent.to_string(),
                first_seen: Utc::now(),
                project,
            },
        );
        save(&entries);
        drop(entries);
        ctx.emit(SessionNamesChanged);
    }

    /// Picks up a Claude Code `/rename` from the session's transcript, read off the main thread.
    pub fn read_title_from_transcript(
        &mut self,
        session_id: String,
        transcript: String,
        ctx: &mut ModelContext<Self>,
    ) {
        ctx.spawn(
            async move {
                let text = async_fs::read_to_string(&transcript).await.ok()?;
                custom_title(&text)
            },
            move |_, title, ctx| {
                let Ok(mut entries) = REGISTRY.write() else {
                    return;
                };
                let Some(entry) = entries.get_mut(&session_id) else {
                    return;
                };
                if entry.agent_title == title {
                    return;
                }
                entry.agent_title = title;
                save(&entries);
                drop(entries);
                ctx.emit(SessionNamesChanged);
            },
        );
    }

    /// An empty name goes back to the default.
    pub fn rename(&mut self, session_id: &str, name: &str, ctx: &mut ModelContext<Self>) {
        let Ok(mut entries) = REGISTRY.write() else {
            return;
        };
        let Some(entry) = entries.get_mut(session_id) else {
            return;
        };
        let name = name.trim();
        entry.name = (!name.is_empty()).then(|| name.to_string());
        save(&entries);
        drop(entries);
        ctx.emit(SessionNamesChanged);
    }
}

impl Entity for SessionNames {
    type Event = SessionNamesChanged;
}

impl SingletonEntity for SessionNames {}

#[cfg(test)]
#[path = "session_names_tests.rs"]
mod tests;
