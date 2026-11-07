//! Doubts: a question about lines of the PR, handed to an agent session and answered from its
//! transcript.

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
