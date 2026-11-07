#![cfg_attr(target_family = "wasm", allow(dead_code))]

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use warp_util::git::run_git_command;

use warpui::{AppContext, Entity, ModelContext, SingletonEntity};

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

/// The records for `path` in the log, oldest first.
pub fn records_for(log: &Path, repo_root: &str, path: &str) -> Vec<EditRecord> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let mut records = parse_records(&text);
    records.retain(|record| record.repo_root == repo_root && record.path == path);
    records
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
                    for file in files {
                        let Some(touched) =
                            touch(&job.location, &file, job.cwd.as_deref()).await
                        else {
                            continue;
                        };
                        paths.push(touched.repo_root.clone());
                        let record = record_for(&job.session_id, &turn, &touched, job.at);
                        log::info!(
                            "[edit-log] turn {} file {} before {} after {}",
                            turn.id,
                            touched.path,
                            touched.before.as_deref().unwrap_or("none"),
                            touched.after
                        );
                        if touched.before.as_deref() == Some(touched.after.as_str()) {
                            continue;
                        }
                        if let Err(err) = append(&job.location, &record) {
                            log::warn!("Failed to record an agent edit: {err:#}");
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

async fn touch(location: &LogLocation, file: &str, cwd: Option<&str>) -> Option<Touched> {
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
    let path = absolute
        .strip_prefix(&repo_root)
        .ok()
        .map(|path| path.to_string_lossy().replace('\\', "/"))?;
    let after = snapshot(&repo_root, &absolute).await?;
    let before = previous_blob(location, &repo_root, &path).await;
    Some(Touched {
        repo_root,
        path,
        before,
        after,
    })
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

fn record_for(
    session_id: &str,
    turn: &Turn,
    touched: &Touched,
    ended: DateTime<Utc>,
) -> EditRecord {
    EditRecord {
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
