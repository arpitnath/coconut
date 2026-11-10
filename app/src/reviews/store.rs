//! Reviews in the project's trail database, keyed by pull request so they outlive checkouts.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use chrono::{DateTime, Utc};
use diesel::prelude::*;

use super::{Chunk, Commit, FileKind, PrFile, PrRef, Review, Verdict};
use crate::code::trail::TrailStore;
use crate::code::trail::schema::{
    review_chunks, review_commits, review_files, review_read_files, review_sessions,
};

#[derive(Queryable, Selectable, Insertable, AsChangeset)]
#[diesel(table_name = review_sessions)]
#[diesel(treat_none_as_null = true)]
struct SessionRow {
    pr: String,
    owner: String,
    repo: String,
    number: i64,
    title: String,
    author: String,
    body: String,
    base_ref: String,
    head_sha: String,
    base_sha: String,
    prev_head_sha: Option<String>,
    worktree: String,
    last_active: DateTime<Utc>,
}

#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = review_commits)]
struct CommitRow {
    pr: String,
    position: i32,
    sha: String,
    subject: String,
    author: String,
    parents: String,
}

#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = review_files)]
struct FileRow {
    pr: String,
    path: String,
    old_path: Option<String>,
    status: String,
    adds: i32,
    dels: i32,
    old_blob: String,
    new_blob: String,
    kind: String,
    ws_only: bool,
    changed_since: bool,
}

#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = review_chunks)]
struct ChunkRow {
    pr: String,
    position: i32,
    sha: String,
    path: String,
    status: String,
    adds: i32,
    dels: i32,
    verdict: String,
}

#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = review_read_files)]
struct ReadRow {
    pr: String,
    path: String,
    old_blob: String,
    new_blob: String,
}

/// A checkout the store knows about, for the idle sweep.
pub struct CheckoutRecord {
    pub pr: String,
    pub worktree: PathBuf,
    pub last_active: DateTime<Utc>,
}

#[derive(Clone)]
pub struct ReviewStore {
    trail: Arc<TrailStore>,
}

impl ReviewStore {
    pub fn at(db: &Path) -> Option<Self> {
        Some(Self {
            trail: TrailStore::at(db)?,
        })
    }

    pub(super) fn trail(&self) -> &TrailStore {
        &self.trail
    }

    pub fn load(&self, pr: &PrRef) -> Option<Review> {
        let key = pr.key();
        let conn = &mut *self.trail.conn();
        let session: SessionRow = review_sessions::table
            .find(&key)
            .select(SessionRow::as_select())
            .first(conn)
            .optional()
            .ok()??;
        let commits: Vec<CommitRow> = review_commits::table
            .filter(review_commits::pr.eq(&key))
            .order(review_commits::position.asc())
            .select(CommitRow::as_select())
            .load(conn)
            .ok()?;
        let files: Vec<FileRow> = review_files::table
            .filter(review_files::pr.eq(&key))
            .select(FileRow::as_select())
            .load(conn)
            .ok()?;
        let chunks: Vec<ChunkRow> = review_chunks::table
            .filter(review_chunks::pr.eq(&key))
            .order(review_chunks::position.asc())
            .select(ChunkRow::as_select())
            .load(conn)
            .ok()?;
        let read: Vec<ReadRow> = review_read_files::table
            .filter(review_read_files::pr.eq(&key))
            .select(ReadRow::as_select())
            .load(conn)
            .ok()?;
        let changed_since: HashSet<String> = files
            .iter()
            .filter(|file| file.changed_since)
            .map(|file| file.path.clone())
            .collect();
        Some(Review {
            pr: pr.clone(),
            title: session.title,
            author: session.author,
            body: session.body,
            base_ref: session.base_ref,
            head_sha: session.head_sha,
            base_sha: session.base_sha,
            prev_head_sha: session.prev_head_sha,
            dir: PathBuf::from(session.worktree),
            commits: commits
                .into_iter()
                .map(|row| Commit {
                    sha: row.sha,
                    subject: row.subject,
                    author: row.author,
                    parents: row.parents.split_whitespace().map(str::to_string).collect(),
                })
                .collect(),
            chunks: chunks
                .into_iter()
                .map(|row| Chunk {
                    sha: row.sha,
                    path: row.path,
                    status: row.status,
                    adds: row.adds as u32,
                    dels: row.dels as u32,
                    verdict: Verdict::parse(&row.verdict),
                })
                .collect(),
            files: files
                .into_iter()
                .map(|row| PrFile {
                    path: row.path,
                    old_path: row.old_path,
                    status: row.status,
                    adds: row.adds as u32,
                    dels: row.dels as u32,
                    old_blob: row.old_blob,
                    new_blob: row.new_blob,
                    kind: FileKind::parse(&row.kind),
                    ws_only: row.ws_only,
                })
                .collect(),
            read_files: read
                .into_iter()
                .map(|row| (row.path, format!("{}:{}", row.old_blob, row.new_blob)))
                .collect(),
            changed_since,
            signals: Default::default(),
        })
    }

    /// Writes the whole review in one transaction. The session row is updated in place so rows
    /// that hang off it survive a new head.
    pub fn save(&self, review: &Review) -> Result<()> {
        let key = review.pr.key();
        let session = SessionRow {
            pr: key.clone(),
            owner: review.pr.owner.clone(),
            repo: review.pr.repo.clone(),
            number: review.pr.number as i64,
            title: review.title.clone(),
            author: review.author.clone(),
            body: review.body.clone(),
            base_ref: review.base_ref.clone(),
            head_sha: review.head_sha.clone(),
            base_sha: review.base_sha.clone(),
            prev_head_sha: review.prev_head_sha.clone(),
            worktree: review.dir.to_string_lossy().into_owned(),
            last_active: Utc::now(),
        };
        let commits: Vec<CommitRow> = review
            .commits
            .iter()
            .enumerate()
            .map(|(position, commit)| CommitRow {
                pr: key.clone(),
                position: position as i32,
                sha: commit.sha.clone(),
                subject: commit.subject.clone(),
                author: commit.author.clone(),
                parents: commit.parents.join(" "),
            })
            .collect();
        let files: Vec<FileRow> = review
            .files
            .iter()
            .map(|file| FileRow {
                pr: key.clone(),
                path: file.path.clone(),
                old_path: file.old_path.clone(),
                status: file.status.clone(),
                adds: file.adds as i32,
                dels: file.dels as i32,
                old_blob: file.old_blob.clone(),
                new_blob: file.new_blob.clone(),
                kind: file.kind.as_str().to_string(),
                ws_only: file.ws_only,
                changed_since: review.changed_since.contains(&file.path),
            })
            .collect();
        let chunks: Vec<ChunkRow> = review
            .chunks
            .iter()
            .enumerate()
            .map(|(position, chunk)| chunk_row(&key, position, chunk))
            .collect();
        self.trail.conn().transaction(|conn| {
            let updated = diesel::update(review_sessions::table.find(&key))
                .set(&session)
                .execute(conn)?;
            if updated == 0 {
                diesel::insert_into(review_sessions::table)
                    .values(&session)
                    .execute(conn)?;
            }
            diesel::delete(review_commits::table.filter(review_commits::pr.eq(&key)))
                .execute(conn)?;
            diesel::delete(review_files::table.filter(review_files::pr.eq(&key)))
                .execute(conn)?;
            diesel::delete(review_chunks::table.filter(review_chunks::pr.eq(&key)))
                .execute(conn)?;
            for commit in &commits {
                diesel::insert_into(review_commits::table)
                    .values(commit)
                    .execute(conn)?;
            }
            for file in &files {
                diesel::insert_into(review_files::table)
                    .values(file)
                    .execute(conn)?;
            }
            for chunk in &chunks {
                diesel::insert_into(review_chunks::table)
                    .values(chunk)
                    .execute(conn)?;
            }
            write_read_files(conn, review)
        })?;
        Ok(())
    }

    /// Writes the verdicts of the chunks `target` picks, and the read files they imply.
    pub fn save_verdicts(&self, review: &Review, target: impl Fn(&Chunk) -> bool) -> Result<()> {
        let key = review.pr.key();
        self.trail.conn().transaction(|conn| {
            for chunk in review.chunks.iter().filter(|chunk| target(chunk)) {
                diesel::update(review_chunks::table.find((&key, &chunk.sha, &chunk.path)))
                    .set(review_chunks::verdict.eq(chunk.verdict.as_str()))
                    .execute(conn)?;
            }
            diesel::update(review_sessions::table.find(&key))
                .set(review_sessions::last_active.eq(Utc::now()))
                .execute(conn)?;
            write_read_files(conn, review)
        })?;
        Ok(())
    }

    pub fn touch(&self, pr: &PrRef) {
        let updated = diesel::update(review_sessions::table.find(pr.key()))
            .set(review_sessions::last_active.eq(Utc::now()))
            .execute(&mut *self.trail.conn());
        if let Err(err) = updated {
            log::warn!("Failed to stamp review {}: {err}", pr.key());
        }
    }

    pub fn checkouts(&self) -> Vec<CheckoutRecord> {
        review_sessions::table
            .select((
                review_sessions::pr,
                review_sessions::worktree,
                review_sessions::last_active,
            ))
            .load::<(String, String, DateTime<Utc>)>(&mut *self.trail.conn())
            .unwrap_or_default()
            .into_iter()
            .map(|(pr, worktree, last_active)| CheckoutRecord {
                pr,
                worktree: PathBuf::from(worktree),
                last_active,
            })
            .collect()
    }
}

fn chunk_row(key: &str, position: usize, chunk: &Chunk) -> ChunkRow {
    ChunkRow {
        pr: key.to_string(),
        position: position as i32,
        sha: chunk.sha.clone(),
        path: chunk.path.clone(),
        status: chunk.status.clone(),
        adds: chunk.adds as i32,
        dels: chunk.dels as i32,
        verdict: chunk.verdict.as_str().to_string(),
    }
}

fn write_read_files(conn: &mut SqliteConnection, review: &Review) -> QueryResult<()> {
    let key = review.pr.key();
    diesel::delete(review_read_files::table.filter(review_read_files::pr.eq(&key)))
        .execute(conn)?;
    for (path, pair) in &review.read_files {
        let (old_blob, new_blob) = pair.split_once(':').unwrap_or((pair, ""));
        diesel::insert_into(review_read_files::table)
            .values(ReadRow {
                pr: key.clone(),
                path: path.clone(),
                old_blob: old_blob.to_string(),
                new_blob: new_blob.to_string(),
            })
            .execute(conn)?;
    }
    Ok(())
}
