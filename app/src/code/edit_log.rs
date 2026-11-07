#![cfg_attr(target_family = "wasm", allow(dead_code))]

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use warp_util::git::run_git_command;

use warpui::{AppContext, SingletonEntity};

use crate::projects::{ProjectsModel, root_for_path};
use crate::terminal::CLIAgent;
use crate::terminal::cli_agent_sessions::event::{CLIAgentEvent, CLIAgentEventType};

#[cfg(test)]
#[path = "edit_log_tests.rs"]
mod tests;

pub const AGENT_CLAUDE: &str = "claude";

const MAX_PROMPT_CHARS: usize = 200;
const EDIT_TOOLS: [&str; 4] = ["Edit", "MultiEdit", "Write", "NotebookEdit"];

/// One agent turn's change to one file, as git blobs in the repo's object store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditRecord {
    pub turn_id: String,
    pub session_id: String,
    pub agent: String,
    /// First line of the prompt, at most 200 characters.
    pub prompt: String,
    pub started: DateTime<Utc>,
    pub ended: DateTime<Utc>,
    pub repo_root: String,
    /// Relative to `repo_root`.
    pub path: String,
    /// `None` for a file the turn created.
    pub before: Option<String>,
    pub after: String,
}

pub fn first_line(prompt: &str) -> String {
    let line = prompt.lines().map(str::trim).find(|line| !line.is_empty());
    line.unwrap_or_default().chars().take(MAX_PROMPT_CHARS).collect()
}

/// Records in file order; lines that don't parse are skipped.
pub fn parse_records(text: &str) -> Vec<EditRecord> {
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// Where edit logs live: beside the project file for repos inside a project, in
/// `~/.coconut/edits` for the rest.
#[derive(Debug, Clone, Default)]
pub struct LogLocation {
    pub config_dir: PathBuf,
    /// Project slug and its roots.
    pub projects: Vec<(String, Vec<PathBuf>)>,
}

impl LogLocation {
    /// `None` before the projects model exists.
    pub fn current(ctx: &AppContext) -> Option<Self> {
        if !ctx.has_singleton_model::<ProjectsModel>() {
            return None;
        }
        let projects = ProjectsModel::as_ref(ctx).projects_by_last_opened();
        Some(Self {
            config_dir: ProjectsModel::config_dir(ctx),
            projects: projects
                .into_iter()
                .map(|(id, config)| (id.as_str().to_string(), config.canonical_roots().to_vec()))
                .collect(),
        })
    }

    pub fn log_path(&self, repo_root: &Path) -> Option<PathBuf> {
        let project = self
            .projects
            .iter()
            .find(|(_, roots)| root_for_path(roots, repo_root).is_some());
        if let Some((slug, _)) = project {
            return Some(self.config_dir.join(slug).join("edits.jsonl"));
        }
        let digest = Sha256::digest(repo_root.to_string_lossy().as_bytes());
        let hash: String = format!("{digest:x}").chars().take(16).collect();
        Some(dirs::home_dir()?.join(".coconut/edits").join(format!("{hash}.jsonl")))
    }
}

/// The records for `path` in the log, oldest first.
pub fn records_for(log: &Path, repo_root: &str, path: &str) -> Vec<EditRecord> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let mut records = parse_records(&text);
    records.retain(|record| record.repo_root == repo_root && record.path == path);
    records
}

enum Observed {
    Prompt(String),
    Edit {
        tool: String,
        file: Option<String>,
        transcript: Option<String>,
    },
    Stop,
}

struct Job {
    session_id: String,
    cwd: Option<String>,
    location: LogLocation,
    observed: Observed,
    at: DateTime<Utc>,
}

/// Feeds a Claude Code hook event to the edit recorder.
pub fn observe(event: &CLIAgentEvent, location: LogLocation) {
    if event.agent != CLIAgent::Claude {
        return;
    }
    let Some(session_id) = event.session_id.clone() else {
        return;
    };
    let payload = &event.payload;
    let observed = match &event.event {
        CLIAgentEventType::PromptSubmit => Observed::Prompt(first_line(
            payload.query.as_deref().unwrap_or_default(),
        )),
        CLIAgentEventType::ToolComplete => {
            let Some(tool) = payload
                .tool_name
                .clone()
                .filter(|tool| EDIT_TOOLS.contains(&tool.as_str()))
            else {
                return;
            };
            Observed::Edit {
                tool,
                file: payload.tool_input_preview.clone(),
                transcript: payload.transcript_path.clone(),
            }
        }
        CLIAgentEventType::Stop => Observed::Stop,
        CLIAgentEventType::SessionStart
        | CLIAgentEventType::StopFailure
        | CLIAgentEventType::PermissionRequest
        | CLIAgentEventType::PermissionReplied
        | CLIAgentEventType::QuestionAsked
        | CLIAgentEventType::NeedsInput
        | CLIAgentEventType::IdlePrompt
        | CLIAgentEventType::Unknown(_) => return,
    };
    static WORKER: OnceLock<async_channel::Sender<Job>> = OnceLock::new();
    let sender = WORKER.get_or_init(|| {
        let (tx, rx) = async_channel::unbounded();
        let spawned = std::thread::Builder::new()
            .name("edit-log".to_string())
            .spawn(move || futures_lite::future::block_on(work(rx)));
        if let Err(err) = spawned {
            log::warn!("Failed to start the edit log worker: {err}");
        }
        tx
    });
    let _ = sender.try_send(Job {
        session_id,
        cwd: event.cwd.clone(),
        location,
        observed,
        at: Utc::now(),
    });
}

struct Touched {
    repo_root: PathBuf,
    path: String,
    before: Option<String>,
    after: String,
}

struct Turn {
    id: String,
    prompt: String,
    started: DateTime<Utc>,
    location: LogLocation,
    touched: Vec<Touched>,
}

async fn work(jobs: async_channel::Receiver<Job>) {
    let mut turns: HashMap<String, Turn> = HashMap::new();
    while let Ok(job) = jobs.recv().await {
        match job.observed {
            Observed::Prompt(prompt) => {
                if let Some(open) = turns.remove(&job.session_id) {
                    flush(&job.session_id, open, job.at);
                }
                let short: String = job.session_id.chars().take(8).collect();
                turns.insert(
                    job.session_id.clone(),
                    Turn {
                        id: format!("{short}-{}", job.at.timestamp_millis()),
                        prompt,
                        started: job.at,
                        location: job.location,
                        touched: Vec::new(),
                    },
                );
            }
            Observed::Edit {
                tool,
                file,
                transcript,
            } => {
                let Some(turn) = turns.get_mut(&job.session_id) else {
                    continue;
                };
                let file = match file {
                    Some(file) => Some(file),
                    None => file_from_transcript(transcript.as_deref(), &tool),
                };
                let Some(file) = file else {
                    continue;
                };
                record_touch(turn, &file, job.cwd.as_deref()).await;
            }
            Observed::Stop => {
                if let Some(turn) = turns.remove(&job.session_id) {
                    flush(&job.session_id, turn, job.at);
                }
            }
        }
    }
}

async fn record_touch(turn: &mut Turn, file: &str, cwd: Option<&str>) {
    let mut absolute = PathBuf::from(file);
    if absolute.is_relative() {
        let Some(cwd) = cwd else {
            return;
        };
        absolute = Path::new(cwd).join(absolute);
    }
    let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name()) else {
        return;
    };
    let Ok(parent) = dunce::canonicalize(parent) else {
        return;
    };
    let Ok(top) = run_git_command(&parent, &["rev-parse", "--show-toplevel"]).await else {
        return;
    };
    let repo_root = PathBuf::from(top.trim());
    let absolute = parent.join(name);
    let Some(path) = absolute
        .strip_prefix(&repo_root)
        .ok()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
    else {
        return;
    };
    let Some(after) = snapshot(&repo_root, &absolute).await else {
        return;
    };
    if let Some(touched) = turn
        .touched
        .iter_mut()
        .find(|touched| touched.repo_root == repo_root && touched.path == path)
    {
        touched.after = after;
        return;
    }
    let before = previous_blob(&turn.location, &repo_root, &path).await;
    turn.touched.push(Touched {
        repo_root,
        path,
        before,
        after,
    });
}

async fn snapshot(repo_root: &Path, file: &Path) -> Option<String> {
    let file = file.to_str()?;
    let sha = run_git_command(repo_root, &["hash-object", "-w", "--", file])
        .await
        .ok()?;
    Some(sha.trim().to_string())
}

/// The blob the file had when the last recorded turn ended, else the one in HEAD.
async fn previous_blob(location: &LogLocation, repo_root: &Path, path: &str) -> Option<String> {
    let root = repo_root.to_string_lossy();
    let last = location
        .log_path(repo_root)
        .and_then(|log| records_for(&log, &root, path).pop());
    if let Some(last) = last {
        return Some(last.after);
    }
    let sha = run_git_command(repo_root, &["rev-parse", &format!("HEAD:{path}")])
        .await
        .ok()?;
    Some(sha.trim().to_string())
}

fn flush(session_id: &str, turn: Turn, ended: DateTime<Utc>) {
    let records: Vec<_> = turn
        .touched
        .iter()
        .filter(|touched| touched.before.as_deref() != Some(touched.after.as_str()))
        .map(|touched| EditRecord {
            turn_id: turn.id.clone(),
            session_id: session_id.to_string(),
            agent: AGENT_CLAUDE.to_string(),
            prompt: turn.prompt.clone(),
            started: turn.started,
            ended,
            repo_root: touched.repo_root.to_string_lossy().into_owned(),
            path: touched.path.clone(),
            before: touched.before.clone(),
            after: touched.after.clone(),
        })
        .collect();
    for record in records {
        if let Err(err) = append(&turn.location, &record) {
            log::warn!("Failed to record an agent edit: {err:#}");
        }
    }
}

fn append(location: &LogLocation, record: &EditRecord) -> anyhow::Result<()> {
    let path = location
        .log_path(Path::new(&record.repo_root))
        .ok_or_else(|| anyhow::anyhow!("no edit log location"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{}", serde_json::to_string(record)?)?;
    Ok(())
}

/// The file the newest `tool` call in the transcript edited.
fn file_from_transcript(transcript: Option<&str>, tool: &str) -> Option<String> {
    let text = std::fs::read_to_string(transcript?).ok()?;
    text.lines().rev().find_map(|line| {
        let entry: serde_json::Value = serde_json::from_str(line).ok()?;
        let parts = entry.pointer("/message/content")?.as_array()?;
        parts.iter().rev().find_map(|part| {
            (part.get("type")?.as_str()? == "tool_use" && part.get("name")?.as_str()? == tool)
                .then(|| {
                    let input = part.get("input")?;
                    let file = input.get("file_path").or_else(|| input.get("notebook_path"))?;
                    Some(file.as_str()?.to_string())
                })
                .flatten()
        })
    })
}
