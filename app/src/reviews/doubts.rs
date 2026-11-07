//! Doubts: a question about lines of the PR, handed to an agent session and answered from its
//! transcript.

use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::{DateTime, Utc};
use diesel::prelude::*;

use super::PrRef;
use super::store::ReviewStore;
use crate::code::trail::schema::review_doubts;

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
            let content = record.get("message").and_then(|message| message.get("content"));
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
}
