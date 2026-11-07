//! Doubts: a question about lines of the PR, handed to an agent session and answered from its
//! transcript.

use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::{DateTime, Utc};
use diesel::prelude::*;

use super::PrRef;
use super::store::ReviewStore;
use crate::code::trail::schema::{review_doubts, review_entries};

#[cfg(test)]
#[path = "doubts_tests.rs"]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq, Queryable, Selectable, Insertable)]
#[diesel(table_name = review_doubts)]
#[diesel(treat_none_as_null = true)]
pub struct Doubt {
    pub id: String,
    pub path: String,
    pub line_start: i32,
    pub line_end: i32,
    pub question: String,
    /// The lines as they read at `head_sha`, so a later head can tell the range went stale.
    pub snippet: String,
    pub answer: String,
    pub session_id: Option<String>,
    /// Carried in the message, found again in the session's transcript.
    pub marker: String,
    /// The session it went to.
    pub title: String,
    pub done: bool,
    pub resolved: bool,
    /// The answer has been looked at.
    pub seen: bool,
    pub head_sha: String,
    pub at: DateTime<Utc>,
}

impl Doubt {
    pub fn new(
        path: String,
        (line_start, line_end): (u32, u32),
        question: String,
        snippet: String,
        head_sha: String,
    ) -> Self {
        let at = Utc::now();
        let id = base36(at.timestamp_millis().max(0) as u64);
        Self {
            marker: format!("[doubt {id}]"),
            id,
            path,
            line_start: line_start as i32,
            line_end: line_end as i32,
            question,
            snippet,
            answer: String::new(),
            session_id: None,
            title: String::new(),
            done: false,
            resolved: false,
            seen: false,
            head_sha,
            at,
        }
    }

    /// `path:a` or `path:a-b`.
    pub fn place(&self) -> String {
        place(&self.path, self.line_start as u32, self.line_end as u32)
    }

    /// What the session is handed: where, the code, then the question.
    pub fn message(&self, pr: &PrRef) -> String {
        let head = &self.head_sha[..self.head_sha.len().min(7)];
        let mut lines = vec![format!(
            "Review comment on {} (PR #{} {}/{}, head {head}) {}",
            self.place(),
            pr.number,
            pr.owner,
            pr.repo,
            self.marker
        )];
        if !self.snippet.is_empty() {
            lines.extend(["```".to_string(), self.snippet.clone(), "```".to_string()]);
        }
        lines.push(self.question.trim().to_string());
        lines.join("\n")
    }
}

/// One line of a review's conversation: a note, an ask, an Instruct comment or an agent's answer.
#[derive(Debug, Clone, PartialEq, Eq, Queryable, Selectable, Insertable)]
#[diesel(table_name = review_entries)]
#[diesel(treat_none_as_null = true)]
pub struct Entry {
    pub entry_id: String,
    /// `user` or `agent`.
    pub author_kind: String,
    pub author_name: String,
    pub session_id: Option<String>,
    pub created: DateTime<Utc>,
    pub path: String,
    pub line_start: i32,
    pub line_end: i32,
    pub head_sha: String,
    /// Agent text is kept as written and only ever shown, never routed.
    pub body: String,
    /// Empty for a note, `all` for the Instruct batch, else the session's name.
    pub target: String,
    pub reply_to: Option<String>,
    pub resolved: bool,
}

pub const ALL: &str = "all";

impl Entry {
    pub fn by_user(
        entry_id: String,
        path: String,
        (line_start, line_end): (u32, u32),
        head_sha: String,
        body: String,
        target: String,
    ) -> Self {
        Self {
            entry_id,
            author_kind: "user".to_string(),
            author_name: "you".to_string(),
            session_id: None,
            created: Utc::now(),
            path,
            line_start: line_start as i32,
            line_end: line_end as i32,
            head_sha,
            body,
            target,
            reply_to: None,
            resolved: false,
        }
    }

    pub fn ask(doubt: &Doubt) -> Self {
        Self {
            session_id: doubt.session_id.clone(),
            created: doubt.at,
            resolved: doubt.resolved,
            ..Self::by_user(
                doubt.id.clone(),
                doubt.path.clone(),
                (doubt.line_start as u32, doubt.line_end as u32),
                doubt.head_sha.clone(),
                doubt.question.clone(),
                doubt.title.clone(),
            )
        }
    }

    pub fn answer(doubt: &Doubt) -> Self {
        Self {
            entry_id: format!("{}.answer", doubt.id),
            author_kind: "agent".to_string(),
            author_name: doubt.title.clone(),
            body: doubt.answer.clone(),
            target: "you".to_string(),
            reply_to: Some(doubt.id.clone()),
            created: Utc::now(),
            ..Self::ask(doubt)
        }
    }

    pub fn is_agent(&self) -> bool {
        self.author_kind == "agent"
    }

    pub fn place(&self) -> String {
        place(&self.path, self.line_start as u32, self.line_end as u32)
    }
}

pub fn place(path: &str, start: u32, end: u32) -> String {
    if start == end {
        format!("{path}:{start}")
    } else {
        format!("{path}:{start}-{end}")
    }
}

fn base36(mut n: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    loop {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// Claude Code's folder of transcripts for sessions started in `cwd`.
pub fn project_dir(cwd: &Path) -> Option<PathBuf> {
    let config = match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => dirs::home_dir()?.join(".claude"),
    };
    let encoded: String = cwd
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    Some(config.join("projects").join(encoded))
}

enum Turn {
    User(String),
    Assistant(String),
    End,
}

fn turns(transcript: &str) -> Vec<Turn> {
    transcript
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|record| {
            let kind = record.get("type")?.as_str()?;
            if kind == "system" && record.get("subtype")?.as_str()? == "turn_duration" {
                return Some(Turn::End);
            }
            let content = record
                .get("message")
                .and_then(|message| message.get("content"));
            let text = match content {
                Some(serde_json::Value::String(text)) => text.clone(),
                Some(serde_json::Value::Array(blocks)) => blocks
                    .iter()
                    .filter(|block| block.get("type").and_then(|t| t.as_str()) == Some("text"))
                    .filter_map(|block| block.get("text")?.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            match kind {
                "user" => Some(Turn::User(text)),
                "assistant" => Some(Turn::Assistant(text)),
                _ => None,
            }
        })
        .collect()
}

/// The assistant's reply to the user turn carrying `marker`, and whether that turn has ended;
/// `None` until the turn exists.
pub fn answer_to(transcript: &str, marker: &str) -> Option<(String, bool)> {
    let all = turns(transcript);
    let asked = all
        .iter()
        .position(|turn| matches!(turn, Turn::User(text) if text.contains(marker)))?;
    let mut parts = Vec::new();
    let mut done = false;
    for turn in &all[asked + 1..] {
        match turn {
            Turn::End => {
                done = true;
                break;
            }
            // Tool results come back as user turns too; only prose from the user ends the answer.
            Turn::User(text) if !text.trim().is_empty() && !text.starts_with('<') => {
                done = true;
                break;
            }
            Turn::User(_) => {}
            Turn::Assistant(text) if !text.is_empty() => parts.push(text.as_str()),
            Turn::Assistant(_) => {}
        }
    }
    Some((parts.join("\n\n").trim().to_string(), done))
}

impl ReviewStore {
    pub fn doubts(&self, pr: &PrRef) -> Vec<Doubt> {
        review_doubts::table
            .filter(review_doubts::pr.eq(pr.key()))
            .order(review_doubts::at.asc())
            .select(Doubt::as_select())
            .load(&mut *self.trail().conn())
            .unwrap_or_default()
    }

    pub fn save_doubt(&self, pr: &PrRef, doubt: &Doubt) -> Result<()> {
        diesel::replace_into(review_doubts::table)
            .values((review_doubts::pr.eq(pr.key()), doubt))
            .execute(&mut *self.trail().conn())?;
        Ok(())
    }

    pub fn entries(&self, pr: &PrRef) -> Vec<Entry> {
        review_entries::table
            .filter(review_entries::pr.eq(pr.key()))
            .order(review_entries::created.asc())
            .select(Entry::as_select())
            .load(&mut *self.trail().conn())
            .unwrap_or_default()
    }

    pub fn save_entry(&self, pr: &PrRef, entry: &Entry) -> Result<()> {
        diesel::replace_into(review_entries::table)
            .values((review_entries::pr.eq(pr.key()), entry))
            .execute(&mut *self.trail().conn())?;
        Ok(())
    }

    pub fn delete_entry(&self, pr: &PrRef, entry_id: &str) -> Result<()> {
        diesel::delete(review_entries::table.find((pr.key(), entry_id)))
            .execute(&mut *self.trail().conn())?;
        Ok(())
    }
}

/// Where a session runs, against the PR under review: what it will see when it reads files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    ThisPr,
    OtherPr,
    Clone,
    Other,
}

pub fn relation(cwd: &Path, checkout: &Path, pr: &PrRef) -> Relation {
    if cwd == checkout {
        return Relation::ThisPr;
    }
    if let Some(rest) = super::reviews_root().and_then(|root| cwd.strip_prefix(root).ok()) {
        let prefix = format!("{}-{}-", pr.owner, pr.repo).to_lowercase();
        let other_pr = rest
            .to_string_lossy()
            .to_lowercase()
            .strip_prefix(&prefix)
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        return if other_pr {
            Relation::OtherPr
        } else {
            Relation::Other
        };
    }
    let Ok(config) = std::fs::read_to_string(cwd.join(".git/config")) else {
        return Relation::Other;
    };
    let config = config.to_lowercase();
    let clone = ["github.com/", "github.com:"].iter().any(|host| {
        let needle = format!("{host}{}/{}", pr.owner, pr.repo).to_lowercase();
        config.contains(&format!("{needle}.git")) || config.contains(&format!("{needle}\n"))
    });
    if clone {
        Relation::Clone
    } else {
        Relation::Other
    }
}

/// A Claude Code session running in a terminal of any window.
pub struct Live {
    pub terminal: warpui::EntityId,
    pub window: warpui::WindowId,
    pub session_id: Option<String>,
    pub cwd: Option<PathBuf>,
    /// At its prompt, ready to be handed text.
    pub idle: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub cwd: PathBuf,
    pub branch: Option<String>,
    pub modified: Option<DateTime<Utc>>,
    /// Bytes of transcript.
    pub size: u64,
    pub relation: Relation,
    /// Its folder is gone.
    pub missing: bool,
    pub terminal: Option<warpui::EntityId>,
}

/// Live sessions first, then every Claude Code session the trail stores know of, latest first.
/// `trails` pairs each project's trail database with the roots it records.
pub fn sessions(
    live: Vec<Live>,
    trails: Vec<(PathBuf, Vec<PathBuf>)>,
    checkout: &Path,
    pr: &PrRef,
) -> Vec<Session> {
    let agent = crate::terminal::CLIAgent::Claude.command_prefix();
    let session = |id: String, cwd: PathBuf, terminal, ended: Option<DateTime<Utc>>| {
        let file = project_dir(&cwd).map(|dir| dir.join(format!("{id}.jsonl")));
        let meta = file.as_ref().and_then(|file| std::fs::metadata(file).ok());
        Session {
            title: if id.is_empty() {
                agent.to_string()
            } else {
                crate::code::session_names::display_name(&id, agent)
            },
            branch: file.as_deref().and_then(git_branch),
            modified: meta
                .as_ref()
                .and_then(|meta| meta.modified().ok())
                .map(DateTime::<Utc>::from)
                .or(ended),
            size: meta.map_or(0, |meta| meta.len()),
            relation: relation(&cwd, checkout, pr),
            missing: !cwd.exists(),
            id,
            cwd,
            terminal,
        }
    };
    let mut open: Vec<Session> = live
        .into_iter()
        .filter_map(|live| {
            let cwd = live.cwd?;
            Some(session(
                live.session_id.unwrap_or_default(),
                cwd,
                Some(live.terminal),
                None,
            ))
        })
        .collect();
    let mut known: Vec<Session> = Vec::new();
    for (db, roots) in trails.into_iter().filter(|(db, _)| db.exists()) {
        let Some(store) = crate::code::trail::TrailStore::at(&db) else {
            continue;
        };
        for root in roots {
            for summary in store.sessions_summary(&root) {
                let seen = open
                    .iter()
                    .chain(&known)
                    .any(|s| s.id == summary.session_id);
                if summary.agent == agent && !seen {
                    known.push(session(
                        summary.session_id,
                        root.clone(),
                        None,
                        Some(summary.last_ended),
                    ));
                }
            }
        }
    }
    known.sort_by(|a, b| b.modified.cmp(&a.modified));
    open.extend(known);
    open
}

/// The branch the session's transcript recorded first.
fn git_branch(transcript: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut head = Vec::new();
    std::fs::File::open(transcript)
        .ok()?
        .take(64 * 1024)
        .read_to_end(&mut head)
        .ok()?;
    let head = String::from_utf8_lossy(&head);
    let (_, rest) = head.split_once("\"gitBranch\":\"")?;
    let branch = rest.split('"').next()?;
    (!branch.is_empty()).then(|| branch.to_string())
}
