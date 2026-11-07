#![cfg_attr(target_family = "wasm", allow(dead_code))]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use warp_util::git::run_git_command;

use warpui::{AppContext, Entity, ModelContext, SingletonEntity};

use super::blame::MAX_BLAME_LINES;
use super::trail::{self, FileChange, TrailStore};
use crate::projects::{ProjectsModel, root_for_path};
use crate::terminal::CLIAgent;
use crate::terminal::cli_agent_sessions::event::{CLIAgentEvent, CLIAgentEventType};

#[cfg(test)]
#[path = "edit_log_tests.rs"]
mod tests;

pub const AGENT_CLAUDE: &str = "claude";

const MAX_PROMPT_CHARS: usize = 200;
const EDIT_TOOLS: [&str; 4] = ["Edit", "MultiEdit", "Write", "NotebookEdit"];

pub fn first_line(prompt: &str) -> String {
    let line = prompt.lines().map(str::trim).find(|line| !line.is_empty());
    line.unwrap_or_default().chars().take(MAX_PROMPT_CHARS).collect()
}

/// Where agent trails live: beside the project file for repos inside a project, in
/// `~/.coconut` for the rest.
#[derive(Debug, Clone, Default)]
pub struct LogLocation {
    pub config_dir: PathBuf,
    /// Project slug and its roots.
    pub projects: Vec<(String, Vec<PathBuf>)>,
    /// Slugs of projects whose trail is turned off.
    pub trail_disabled: Vec<String>,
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
            trail_disabled: projects
                .iter()
                .filter(|(_, config)| !config.trail_enabled())
                .map(|(id, _)| id.as_str().to_string())
                .collect(),
            projects: projects
                .into_iter()
                .map(|(id, config)| (id.as_str().to_string(), config.canonical_roots().to_vec()))
                .collect(),
        })
    }

    pub fn trail_enabled(&self, repo_root: &Path) -> bool {
        self.project_for(repo_root)
            .is_none_or(|slug| !self.trail_disabled.contains(&slug))
    }

    pub fn project_for(&self, path: &Path) -> Option<String> {
        self.projects
            .iter()
            .find(|(_, roots)| root_for_path(roots, path).is_some())
            .map(|(slug, _)| slug.clone())
    }

    pub fn log_path(&self, repo_root: &Path) -> Option<PathBuf> {
        if let Some(slug) = self.project_for(repo_root) {
            return Some(self.config_dir.join(slug).join("edits.jsonl"));
        }
        let hash = root_hash(repo_root);
        Some(dirs::home_dir()?.join(".coconut/edits").join(format!("{hash}.jsonl")))
    }

    /// The agent trail database for the repo's project, else one for the repo alone.
    pub fn store_path(&self, repo_root: &Path) -> Option<PathBuf> {
        if let Some(slug) = self.project_for(repo_root) {
            return Some(self.config_dir.join(slug).join("trail.sqlite"));
        }
        let hash = root_hash(repo_root);
        Some(dirs::home_dir()?.join(".coconut/trail").join(format!("{hash}.sqlite")))
    }
}

fn root_hash(repo_root: &Path) -> String {
    let digest = Sha256::digest(repo_root.to_string_lossy().as_bytes());
    format!("{digest:x}").chars().take(16).collect()
}

/// Sent after an agent turn ends and its records, if any, are written.
pub struct TurnEnded {
    /// The session's working directory and every repo root the turn touched.
    pub paths: Vec<PathBuf>,
}

/// Tells views that an agent turn has finished.
pub struct EditNotifier;

impl Entity for EditNotifier {
    type Event = TurnEnded;
}

impl SingletonEntity for EditNotifier {}

enum Observed {
    Prompt(String),
    Stop {
        transcript: Option<String>,
        query: Option<String>,
        done: async_channel::Sender<Vec<PathBuf>>,
    },
}

struct Job {
    session_id: String,
    cwd: Option<String>,
    location: LogLocation,
    observed: Observed,
    at: DateTime<Utc>,
}

/// Feeds a Claude Code hook event to the edit recorder. The files a turn edited are read from
/// the transcript when it stops, since `tool_complete` carries no path.
pub fn observe<T: Entity>(event: &CLIAgentEvent, location: LogLocation, ctx: &mut ModelContext<T>) {
    if event.agent != CLIAgent::Claude {
        return;
    }
    let Some(session_id) = event.session_id.clone() else {
        return;
    };
    let payload = &event.payload;
    let mut notified = None;
    let observed = match &event.event {
        CLIAgentEventType::PromptSubmit => {
            Observed::Prompt(first_line(payload.query.as_deref().unwrap_or_default()))
        }
        CLIAgentEventType::Stop => {
            if payload.has_pending_background_work() {
                return;
            }
            let (done, finished) = async_channel::bounded(1);
            notified = Some(finished);
            Observed::Stop {
                transcript: payload.transcript_path.clone(),
                query: payload.query.clone(),
                done,
            }
        }
        CLIAgentEventType::ToolComplete
        | CLIAgentEventType::SessionStart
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
    if let Some(finished) = notified {
        ctx.spawn(
            async move { finished.recv().await.unwrap_or_default() },
            |_, paths, ctx| {
                if ctx.has_singleton_model::<EditNotifier>() {
                    EditNotifier::handle(ctx).update(ctx, |_, ctx| ctx.emit(TurnEnded { paths }));
                }
            },
        );
    }
}

struct Turn {
    id: String,
    prompt: String,
    started: DateTime<Utc>,
}

async fn work(jobs: async_channel::Receiver<Job>) {
    let mut turns: HashMap<String, Turn> = HashMap::new();
    let mut last_stop: HashMap<String, DateTime<Utc>> = HashMap::new();
    while let Ok(job) = jobs.recv().await {
        match job.observed {
            Observed::Prompt(prompt) => {
                let short: String = job.session_id.chars().take(8).collect();
                turns.insert(
                    job.session_id,
                    Turn {
                        id: format!("{short}-{}", job.at.timestamp_millis()),
                        prompt,
                        started: job.at,
                    },
                );
            }
            Observed::Stop {
                transcript,
                query,
                done,
            } => {
                let previous_stop = last_stop.insert(job.session_id.clone(), job.at);
                let turn = turns.remove(&job.session_id).or_else(|| {
                    let started = previous_stop?;
                    let short: String = job.session_id.chars().take(8).collect();
                    Some(Turn {
                        id: format!("{short}-{}", started.timestamp_millis()),
                        prompt: first_line(query.as_deref().unwrap_or_default()),
                        started,
                    })
                });
                let mut paths: Vec<PathBuf> = job.cwd.iter().map(PathBuf::from).collect();
                if let Some(turn) = turn {
                    let files = transcript_files(transcript.as_deref(), turn.started);
                    if files.is_empty() {
                        log::info!("[edit-log] turn {} edited no files in the transcript", turn.id);
                    }
                    let mut by_root: Vec<(PathBuf, Vec<FileChange>)> = Vec::new();
                    for file in files {
                        let Some((repo_root, change)) =
                            touch(&job.location, &file, job.cwd.as_deref()).await
                        else {
                            continue;
                        };
                        paths.push(repo_root.clone());
                        log::info!("[edit-log] turn {} file {}", turn.id, change.path);
                        if change.before.as_ref() == Some(&change.after) {
                            continue;
                        }
                        match by_root.iter_mut().find(|(root, _)| *root == repo_root) {
                            Some((_, changes)) => changes.push(change),
                            None => by_root.push((repo_root, vec![change])),
                        }
                    }
                    for (index, (repo_root, changes)) in by_root.iter().enumerate() {
                        let record = trail::Turn {
                            turn_id: match index {
                                0 => turn.id.clone(),
                                _ => format!("{}-{index}", turn.id),
                            },
                            session_id: job.session_id.clone(),
                            agent: AGENT_CLAUDE.to_string(),
                            prompt: turn.prompt.clone(),
                            started: turn.started,
                            ended: job.at,
                            repo_root: repo_root.to_string_lossy().into_owned(),
                            transcript_path: transcript.clone(),
                        };
                        let recorded = TrailStore::for_repo(&job.location, repo_root)
                            .map(|store| store.record_turn(&record, changes));
                        if let Some(Err(err)) = recorded {
                            log::warn!("Failed to record an agent turn: {err:#}");
                        }
                    }
                } else {
                    log::info!("[edit-log] stop for session {} without a known turn start", job.session_id);
                }
                let _ = done.send(paths).await;
            }
        }
    }
}

/// The file's repo root and its change, for files in repos whose trail is on and within the
/// blame size limit.
async fn touch(
    location: &LogLocation,
    file: &str,
    cwd: Option<&str>,
) -> Option<(PathBuf, FileChange)> {
    let mut absolute = PathBuf::from(file);
    if absolute.is_relative() {
        absolute = Path::new(cwd?).join(absolute);
    }
    let parent = dunce::canonicalize(absolute.parent()?).ok()?;
    let absolute = parent.join(absolute.file_name()?);
    let top = run_git_command(&parent, &["rev-parse", "--show-toplevel"])
        .await
        .ok()?;
    let repo_root = PathBuf::from(top.trim());
    if !location.trail_enabled(&repo_root) {
        return None;
    }
    let path = absolute
        .strip_prefix(&repo_root)
        .ok()
        .map(|path| path.to_string_lossy().replace('\\', "/"))?;
    let after = std::fs::read(&absolute).ok()?;
    if after.iter().filter(|byte| **byte == b'\n').count() > MAX_BLAME_LINES {
        return None;
    }
    let before = previous_contents(location, &repo_root, &path).await;
    Some((repo_root, FileChange { path, before, after }))
}

/// The file as the last recorded turn left it, else as it is in HEAD.
async fn previous_contents(location: &LogLocation, repo_root: &Path, path: &str) -> Option<Vec<u8>> {
    let last = TrailStore::for_repo(location, repo_root).and_then(|store| {
        let (_, file) = store.turns_for_path(repo_root, path).pop()?;
        store.object(&file.after_hash)
    });
    if last.is_some() {
        return last;
    }
    let head = run_git_command(repo_root, &["cat-file", "blob", &format!("HEAD:{path}")])
        .await
        .ok()?;
    Some(head.into_bytes())
}

/// Files the transcript's edit-tool calls changed after `since`, without repeats, in order.
pub fn files_since(transcript: &str, since: DateTime<Utc>) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for line in transcript.lines() {
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let at = entry
            .get("timestamp")
            .and_then(|at| at.as_str())
            .and_then(|at| DateTime::parse_from_rfc3339(at).ok());
        if at.is_none_or(|at| at <= since) {
            continue;
        }
        let Some(parts) = entry.pointer("/message/content").and_then(|c| c.as_array()) else {
            continue;
        };
        for part in parts {
            let is_edit = part.get("type").and_then(|t| t.as_str()) == Some("tool_use")
                && part
                    .get("name")
                    .and_then(|name| name.as_str())
                    .is_some_and(|name| EDIT_TOOLS.contains(&name));
            let file = part
                .get("input")
                .and_then(|input| input.get("file_path").or_else(|| input.get("notebook_path")))
                .and_then(|file| file.as_str());
            if let (true, Some(file)) = (is_edit, file)
                && !files.iter().any(|seen| seen == file)
            {
                files.push(file.to_string());
            }
        }
    }
    files
}

fn transcript_files(transcript: Option<&str>, since: DateTime<Utc>) -> Vec<String> {
    let Some(path) = transcript else {
        return Vec::new();
    };
    match std::fs::read_to_string(path) {
        Ok(text) => files_since(&text, since),
        Err(err) => {
            log::info!("[edit-log] cannot read transcript {path}: {err}");
            Vec::new()
        }
    }
}
