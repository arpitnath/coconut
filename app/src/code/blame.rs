#![cfg_attr(target_family = "wasm", allow(dead_code))]

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use similar::{ChangeTag, TextDiff};
use warp_util::git::run_git_command;

use super::edit_log::{EditRecord, records_for};
use super::session_names::display_name;
use crate::projects::format_last_opened;

#[cfg(test)]
#[path = "blame_tests.rs"]
mod tests;

/// Files with more lines than this are not blamed.
pub const MAX_BLAME_LINES: usize = 20_000;

/// Where an annotation came from. Other sources can be added beside git.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotationSource {
    Git {
        sha: String,
    },
    /// An uncommitted line an agent turn wrote; `Annotation::summary` is the turn's prompt.
    Session {
        session_id: String,
        agent: String,
        prompt: String,
        turn_id: String,
    },
}

/// Who last touched a line, when, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    pub author: String,
    pub time: DateTime<Utc>,
    pub summary: String,
    pub source: AnnotationSource,
}

impl Annotation {
    pub fn sha(&self) -> Option<&str> {
        match &self.source {
            AnnotationSource::Git { sha } => Some(sha),
            AnnotationSource::Session { .. } => None,
        }
    }

    pub fn short_sha(&self) -> Option<&str> {
        self.sha().map(|sha| sha.get(..7).unwrap_or(sha))
    }

    pub fn is_agent(&self) -> bool {
        matches!(self.source, AnnotationSource::Session { .. })
    }

    /// Lines with the same key belong to one commit or one agent turn.
    pub fn group_key(&self) -> &str {
        match &self.source {
            AnnotationSource::Git { sha } => sha,
            AnnotationSource::Session { turn_id, .. } => turn_id,
        }
    }

    /// The commit's author, or a session's display name.
    pub fn author_name(&self) -> String {
        match &self.source {
            AnnotationSource::Session {
                session_id, agent, ..
            } => display_name(session_id, agent),
            AnnotationSource::Git { .. } => self.author.clone(),
        }
    }

    /// "claude 1 · session 1a2b3c4d".
    pub fn session_label(&self) -> Option<String> {
        match &self.source {
            AnnotationSource::Session {
                session_id, agent, ..
            } => Some(format!(
                "{} · session {}",
                display_name(session_id, agent),
                session_id.get(..8).unwrap_or(session_id)
            )),
            AnnotationSource::Git { .. } => None,
        }
    }
}

/// One agent turn's change to a file.
pub struct Turn {
    pub annotation: Arc<Annotation>,
    pub before: String,
    pub after: String,
}

/// How many of a file's newest turns are read, to bound the git calls.
const MAX_TURNS: usize = 20;

fn turn_annotation(record: &EditRecord) -> Arc<Annotation> {
    Arc::new(Annotation {
        author: record.agent.clone(),
        time: record.ended,
        summary: record.prompt.clone(),
        source: AnnotationSource::Session {
            session_id: record.session_id.clone(),
            agent: record.agent.clone(),
            prompt: record.prompt.clone(),
            turn_id: record.turn_id.clone(),
        },
    })
}

async fn blob_text(repo_root: &Path, blob: Option<&str>) -> Option<String> {
    match blob {
        Some(blob) => run_git_command(repo_root, &["cat-file", "-p", blob]).await.ok(),
        None => Some(String::new()),
    }
}

async fn load_turns(repo_root: &Path, path: &str, log: &Path) -> Vec<Turn> {
    let root = dunce::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let mut records = records_for(log, &root.to_string_lossy(), path);
    records.drain(..records.len().saturating_sub(MAX_TURNS));
    let mut turns = Vec::new();
    for record in &records {
        let (Some(before), Some(after)) = (
            blob_text(&root, record.before.as_deref()).await,
            blob_text(&root, Some(&record.after)).await,
        ) else {
            continue;
        };
        turns.push(Turn {
            annotation: turn_annotation(record),
            before,
            after,
        });
    }
    turns
}

/// The lines each turn added that later turns kept, as annotations over the last turn's text.
pub fn agent_layer(turns: &[Turn]) -> (LineAnnotations, String) {
    let mut layer = LineAnnotations::new();
    let mut text = String::new();
    for turn in turns {
        let carried = remap(&layer, &text, &turn.before);
        layer = Vec::new();
        for change in TextDiff::from_lines(&turn.before, &turn.after).iter_all_changes() {
            match change.tag() {
                ChangeTag::Equal => layer.push(
                    change
                        .old_index()
                        .and_then(|index| carried.get(index).cloned())
                        .flatten(),
                ),
                ChangeTag::Insert => layer.push(Some(turn.annotation.clone())),
                ChangeTag::Delete => {}
            }
        }
        text.clone_from(&turn.after);
    }
    (layer, text)
}

/// Git's annotations, with an agent's wherever git has no commit for the line.
pub fn lay_under(git: LineAnnotations, agent: &LineAnnotations) -> LineAnnotations {
    git.into_iter()
        .enumerate()
        .map(|(index, line)| line.or_else(|| agent.get(index).cloned().flatten()))
        .collect()
}

/// One entry per line; `None` is a line git has no commit for yet.
pub type LineAnnotations = Vec<Option<Arc<Annotation>>>;

/// What the editor needs to draw a blame column down its gutter.
#[derive(Debug, Clone, PartialEq)]
pub struct BlameGutter {
    pub lines: Arc<LineAnnotations>,
    /// The newest and oldest commit times in the file.
    pub span: Option<(DateTime<Utc>, DateTime<Utc>)>,
    pub now: DateTime<Utc>,
    /// Characters the column is wide enough for.
    pub label_chars: usize,
}

const MAX_GUTTER_CHARS: usize = 32;

impl BlameGutter {
    pub fn new(lines: Arc<LineAnnotations>, now: DateTime<Utc>) -> Self {
        let span = time_span(&lines);
        let label_chars = lines
            .iter()
            .map(|line| gutter_text(line.as_deref(), now).chars().count())
            .max()
            .unwrap_or(0)
            .min(MAX_GUTTER_CHARS);
        Self {
            lines,
            span,
            now,
            label_chars,
        }
    }

    /// How bright the text for `line` is, from 0 to 1.
    pub fn fade(&self, line: Option<&Annotation>) -> f32 {
        match (line, self.span) {
            (Some(annotation), Some((newest, oldest))) => {
                age_fade(annotation.time, newest, oldest, self.now)
            }
            _ => 1.,
        }
    }
}

/// A file's annotations as of the text they were computed from.
pub struct FileBlame {
    pub lines: LineAnnotations,
    pub text: String,
}

/// Blames `path` (repo-relative) as it is on disk. `None` for files git doesn't track and for
/// files over [`MAX_BLAME_LINES`].
pub async fn load(repo_root: &Path, path: &str, edit_log: Option<&Path>) -> Option<FileBlame> {
    let text = std::fs::read_to_string(repo_root.join(path)).ok()?;
    if text.lines().count() > MAX_BLAME_LINES {
        return None;
    }
    let output = run_git_command(repo_root, &["blame", "--porcelain", "--", path])
        .await
        .ok()?;
    let mut lines = parse_porcelain(&output);
    if let Some(log) = edit_log {
        let turns = load_turns(repo_root, path, log).await;
        if !turns.is_empty() {
            let (layer, layer_text) = agent_layer(&turns);
            lines = lay_under(lines, &remap(&layer, &layer_text, &text));
        }
    }
    Some(FileBlame { lines, text })
}

/// Whether an agent turn wrote each line of `path` as it is on disk.
pub async fn load_agent_lines(repo_root: &Path, path: &str, edit_log: &Path) -> Option<FileBlame> {
    let text = std::fs::read_to_string(repo_root.join(path)).ok()?;
    let turns = load_turns(repo_root, path, edit_log).await;
    if turns.is_empty() {
        return None;
    }
    let (layer, layer_text) = agent_layer(&turns);
    Some(FileBlame {
        lines: remap(&layer, &layer_text, &text),
        text,
    })
}

/// The GitHub web URL of the repo's `origin`, when it is one.
pub async fn remote_url(repo_root: &Path) -> Option<String> {
    let url = run_git_command(repo_root, &["remote", "get-url", "origin"])
        .await
        .ok()?;
    github_web_url(url.trim())
}

/// `git@github.com:o/r.git` or `https://github.com/o/r.git` → `https://github.com/o/r`.
pub fn github_web_url(remote: &str) -> Option<String> {
    let rest = remote
        .strip_prefix("git@github.com:")
        .or_else(|| remote.strip_prefix("ssh://git@github.com/"))
        .or_else(|| remote.strip_prefix("https://github.com/"))?;
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    (!rest.is_empty()).then(|| format!("https://github.com/{rest}"))
}

pub fn parse_porcelain(output: &str) -> LineAnnotations {
    struct Pending {
        author: String,
        time: i64,
        summary: String,
    }
    let mut commits: HashMap<&str, Arc<Annotation>> = HashMap::new();
    let mut pending: HashMap<&str, Pending> = HashMap::new();
    let mut lines: LineAnnotations = Vec::new();
    let mut current: Option<(&str, usize)> = None;
    for line in output.lines() {
        if let Some(content_sha) = line.strip_prefix('\t').and(current) {
            let (sha, final_line) = content_sha;
            if lines.len() < final_line {
                lines.resize(final_line, None);
            }
            if !commits.contains_key(sha)
                && let Some(done) = pending.remove(sha)
            {
                let annotation = (!sha.bytes().all(|byte| byte == b'0')).then(|| {
                    Arc::new(Annotation {
                        author: done.author,
                        time: DateTime::from_timestamp(done.time, 0).unwrap_or_default(),
                        summary: done.summary,
                        source: AnnotationSource::Git {
                            sha: sha.to_string(),
                        },
                    })
                });
                if let Some(annotation) = annotation {
                    commits.insert(sha, annotation);
                }
            }
            lines[final_line - 1] = commits.get(sha).cloned();
            current = None;
        } else if let Some((sha, final_line)) = header(line) {
            current = Some((sha, final_line));
            pending.entry(sha).or_insert(Pending {
                author: String::new(),
                time: 0,
                summary: String::new(),
            });
        } else if let Some((sha, _)) = current {
            let Some(entry) = pending.get_mut(sha) else {
                continue;
            };
            if let Some(author) = line.strip_prefix("author ") {
                entry.author = author.to_string();
            } else if let Some(time) = line.strip_prefix("author-time ") {
                entry.time = time.parse().unwrap_or_default();
            } else if let Some(summary) = line.strip_prefix("summary ") {
                entry.summary = summary.to_string();
            }
        }
    }
    lines
}

/// `<sha> <original line> <final line> [<lines in group>]`.
fn header(line: &str) -> Option<(&str, usize)> {
    let mut parts = line.split(' ');
    let sha = parts.next()?;
    if sha.len() != 40 || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    parts.next()?.parse::<usize>().ok()?;
    let final_line = parts.next()?.parse::<usize>().ok()?;
    (final_line > 0).then_some((sha, final_line))
}

/// Carries annotations from the text they were computed for over to `current`. Lines that
/// aren't in the old text have no annotation.
pub fn remap(saved: &LineAnnotations, saved_text: &str, current: &str) -> LineAnnotations {
    if saved_text == current {
        return saved.clone();
    }
    let mut mapped = Vec::new();
    for change in TextDiff::from_lines(saved_text, current).iter_all_changes() {
        match change.tag() {
            ChangeTag::Equal => mapped.push(
                change
                    .old_index()
                    .and_then(|index| saved.get(index).cloned())
                    .flatten(),
            ),
            ChangeTag::Insert => mapped.push(None),
            ChangeTag::Delete => {}
        }
    }
    mapped
}

pub const UNCOMMITTED: &str = "You, uncommitted";

/// "Arpit, 2 days ago · fix url parsing", with the summary cut to fit `max_chars`.
pub fn inline_text(annotation: Option<&Annotation>, now: DateTime<Utc>, max_chars: usize) -> String {
    let Some(annotation) = annotation else {
        return UNCOMMITTED.to_string();
    };
    let text = format!(
        "{}, {} · {}",
        annotation.author_name(),
        format_last_opened(annotation.time, now),
        annotation.summary
    );
    truncate(&text, max_chars)
}

/// "Arpit · 2 days ago".
pub fn gutter_text(annotation: Option<&Annotation>, now: DateTime<Utc>) -> String {
    match annotation {
        Some(annotation) => format!(
            "{} · {}",
            annotation.author_name(),
            format_last_opened(annotation.time, now)
        ),
        None => UNCOMMITTED.to_string(),
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let kept: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// How bright a line's blame text is, from 1 for the file's newest commit to 0 for its oldest,
/// on a log scale of age.
pub fn age_fade(
    time: DateTime<Utc>,
    newest: DateTime<Utc>,
    oldest: DateTime<Utc>,
    now: DateTime<Utc>,
) -> f32 {
    let age = |at: DateTime<Utc>| (now - at).num_seconds().max(0) as f32 / 86_400.;
    let (young, old, this) = (age(newest).ln_1p(), age(oldest).ln_1p(), age(time).ln_1p());
    if old - young < f32::EPSILON {
        return 1.;
    }
    (1. - (this - young) / (old - young)).clamp(0., 1.)
}

/// The newest and oldest commit times among `lines`.
pub fn time_span(lines: &LineAnnotations) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let mut times = lines.iter().flatten().map(|annotation| annotation.time);
    let first = times.next()?;
    Some(times.fold((first, first), |(newest, oldest), time| {
        (newest.max(time), oldest.min(time))
    }))
}
