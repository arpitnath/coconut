use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use anyhow::{Result, anyhow};
use chrono::{DateTime, Utc};
use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::sqlite::SqliteConnection;
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};
use serde::Deserialize;
use sha1::{Digest, Sha1};
use warp_util::git::run_git_command;

use super::edit_log::LogLocation;
use super::editor_management::CommitSha;
use schema::{objects, turn_files, turns};

pub(crate) mod schema;

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

const MIGRATIONS: EmbeddedMigrations = embed_migrations!("src/code/trail/migrations");

/// One agent turn in one repo.
#[derive(Debug, Clone, PartialEq, Eq, Queryable, Selectable, Insertable)]
#[diesel(table_name = turns)]
pub struct Turn {
    pub turn_id: String,
    pub session_id: String,
    pub agent: String,
    /// First line of the prompt, at most 200 characters.
    pub prompt: String,
    pub started: DateTime<Utc>,
    pub ended: DateTime<Utc>,
    pub repo_root: String,
    pub transcript_path: Option<String>,
}

/// A turn's change to one file, as hashes into the store's objects.
#[derive(Debug, Clone, PartialEq, Eq, Queryable, Selectable, Insertable)]
#[diesel(table_name = turn_files)]
pub struct TurnFile {
    pub turn_id: String,
    /// Relative to the turn's repo root.
    pub path: String,
    /// `None` for a file the turn created.
    pub before_hash: Option<String>,
    pub after_hash: String,
}

#[derive(Insertable)]
#[diesel(table_name = objects)]
struct Object<'a> {
    hash: &'a str,
    size: i64,
    bytes: &'a [u8],
}

/// A file's contents before and after a turn.
pub struct FileChange {
    /// Relative to the turn's repo root.
    pub path: String,
    /// `None` for a file the turn created.
    pub before: Option<Vec<u8>>,
    pub after: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub session_id: String,
    pub agent: String,
    pub turns: usize,
    /// Distinct files the session's turns changed.
    pub files: usize,
    pub first_started: DateTime<Utc>,
    pub last_ended: DateTime<Utc>,
}

/// A line of the JSONL edit log the store replaced; its hashes are git blobs in the repo.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EditRecord {
    pub turn_id: String,
    pub session_id: String,
    pub agent: String,
    pub prompt: String,
    pub started: DateTime<Utc>,
    pub ended: DateTime<Utc>,
    pub repo_root: String,
    pub path: String,
    pub before: Option<String>,
    pub after: String,
}

/// Records in file order; lines that don't parse are skipped.
pub fn parse_records(text: &str) -> Vec<EditRecord> {
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// Git's blob id for `bytes`, so stored hashes match `git ls-tree`.
pub fn blob_hash(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {}\0", bytes.len()));
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// One project's agent trail: turns, the files they changed, and the contents by hash.
pub struct TrailStore {
    conn: Mutex<SqliteConnection>,
}

static OPEN: LazyLock<Mutex<HashMap<PathBuf, Arc<TrailStore>>>> = LazyLock::new(Default::default);

impl TrailStore {
    /// The store for `repo_root`, opened once per database. The first open imports the old
    /// JSONL edit log beside it.
    pub fn for_repo(location: &LogLocation, repo_root: &Path) -> Option<Arc<Self>> {
        let db = location.store_path(repo_root)?;
        let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(store) = open.get(&db) {
            return Some(store.clone());
        }
        let store = Self::open_logged(&db)?;
        if let Some(log) = location.log_path(repo_root)
            && let Err(err) = store.import(&log)
        {
            log::warn!("Failed to import {}: {err:#}", log.display());
        }
        open.insert(db, store.clone());
        Some(store)
    }

    /// The store at `db`, opened once per database.
    pub fn at(db: &Path) -> Option<Arc<Self>> {
        let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(store) = open.get(db) {
            return Some(store.clone());
        }
        let store = Self::open_logged(db)?;
        open.insert(db.to_path_buf(), store.clone());
        Some(store)
    }

    fn open_logged(db: &Path) -> Option<Arc<Self>> {
        match Self::open(db) {
            Ok(store) => Some(Arc::new(store)),
            Err(err) => {
                log::warn!("Failed to open the agent trail at {}: {err:#}", db.display());
                None
            }
        }
    }

    pub fn open(db: &Path) -> Result<Self> {
        if let Some(dir) = db.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let url = db.to_str().ok_or_else(|| anyhow!("non UTF-8 path {}", db.display()))?;
        let mut conn = SqliteConnection::establish(url)?;
        conn.batch_execute(
            "PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 1000; PRAGMA journal_mode = WAL;",
        )?;
        conn.run_pending_migrations(MIGRATIONS)
            .map_err(|err| anyhow!(err))?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub(crate) fn conn(&self) -> MutexGuard<'_, SqliteConnection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes the turn, its files and their new contents in one transaction.
    pub fn record_turn(&self, turn: &Turn, files: &[FileChange]) -> Result<()> {
        if files.is_empty() {
            return Ok(());
        }
        let mut rows = Vec::new();
        let mut blobs = Vec::new();
        for file in files {
            let before = file.before.as_deref().map(|bytes| (blob_hash(bytes), bytes));
            let after = (blob_hash(&file.after), file.after.as_slice());
            rows.push(TurnFile {
                turn_id: turn.turn_id.clone(),
                path: file.path.clone(),
                before_hash: before.as_ref().map(|(hash, _)| hash.clone()),
                after_hash: after.0.clone(),
            });
            blobs.extend(before);
            blobs.push(after);
        }
        self.conn()
            .transaction(|conn| insert(conn, [(turn, rows.as_slice())], &blobs))?;
        Ok(())
    }

    /// The turns that changed `path` in `repo_root`, oldest first.
    pub fn turns_for_path(&self, repo_root: &Path, path: &str) -> Vec<(Turn, TurnFile)> {
        let loaded = turns::table
            .inner_join(turn_files::table)
            .filter(turns::repo_root.eq(repo_root.to_string_lossy()))
            .filter(turn_files::path.eq(path))
            .order((turns::ended.asc(), turns::turn_id.asc()))
            .select((Turn::as_select(), TurnFile::as_select()))
            .load(&mut *self.conn());
        loaded.unwrap_or_else(|err| {
            log::warn!("Failed to read the agent trail: {err}");
            Vec::new()
        })
    }

    pub fn object(&self, hash: &str) -> Option<Vec<u8>> {
        objects::table
            .find(hash)
            .select(objects::bytes)
            .first(&mut *self.conn())
            .optional()
            .ok()
            .flatten()
    }

    /// The repo's turns grouped by session, each oldest first.
    #[cfg_attr(not(test), expect(dead_code))]
    pub fn turns_by_session(&self, repo_root: &Path) -> BTreeMap<String, Vec<Turn>> {
        let loaded = turns::table
            .filter(turns::repo_root.eq(repo_root.to_string_lossy()))
            .order((turns::started.asc(), turns::turn_id.asc()))
            .select(Turn::as_select())
            .load(&mut *self.conn())
            .unwrap_or_default();
        let mut sessions: BTreeMap<String, Vec<Turn>> = BTreeMap::new();
        for turn in loaded {
            sessions.entry(turn.session_id.clone()).or_default().push(turn);
        }
        sessions
    }

    /// One line per session that changed files in the repo, latest first.
    #[cfg_attr(not(test), expect(dead_code))]
    pub fn sessions_summary(&self, repo_root: &Path) -> Vec<SessionSummary> {
        let loaded: Vec<(Turn, String)> = turns::table
            .inner_join(turn_files::table)
            .filter(turns::repo_root.eq(repo_root.to_string_lossy()))
            .select((Turn::as_select(), turn_files::path))
            .load(&mut *self.conn())
            .unwrap_or_default();
        let mut by_session: BTreeMap<String, (SessionSummary, BTreeSet<String>, BTreeSet<String>)> =
            BTreeMap::new();
        for (turn, path) in loaded {
            let (summary, turn_ids, paths) =
                by_session.entry(turn.session_id.clone()).or_insert_with(|| {
                    let summary = SessionSummary {
                        session_id: turn.session_id.clone(),
                        agent: turn.agent.clone(),
                        turns: 0,
                        files: 0,
                        first_started: turn.started,
                        last_ended: turn.ended,
                    };
                    (summary, BTreeSet::new(), BTreeSet::new())
                });
            summary.first_started = summary.first_started.min(turn.started);
            summary.last_ended = summary.last_ended.max(turn.ended);
            turn_ids.insert(turn.turn_id);
            paths.insert(path);
        }
        let mut summaries: Vec<SessionSummary> = by_session
            .into_values()
            .map(|(summary, turn_ids, paths)| SessionSummary {
                turns: turn_ids.len(),
                files: paths.len(),
                ..summary
            })
            .collect();
        summaries.sort_by(|a, b| b.last_ended.cmp(&a.last_ended));
        summaries
    }

    /// The oldest commit on HEAD whose tree holds the blob `hash`.
    #[cfg_attr(not(test), expect(dead_code))]
    pub async fn commit_containing(repo_root: &Path, hash: &str) -> Option<CommitSha> {
        static FOUND: LazyLock<Mutex<HashMap<(PathBuf, String), CommitSha>>> =
            LazyLock::new(Default::default);
        let key = (repo_root.to_path_buf(), hash.to_string());
        if let Some(sha) = FOUND.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return Some(*sha);
        }
        let find = format!("--find-object={hash}");
        let output = run_git_command(repo_root, &["log", "--format=%H", &find])
            .await
            .ok()?;
        let sha = CommitSha::parse(output.lines().last()?.trim())?;
        FOUND
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, sha);
        Some(sha)
    }

    /// Imports a JSONL edit log, reading its blobs from each record's repo, then renames it.
    fn import(&self, log: &Path) -> Result<()> {
        let Ok(text) = std::fs::read_to_string(log) else {
            return Ok(());
        };
        let mut blobs: HashMap<String, Vec<u8>> = HashMap::new();
        let mut order: HashMap<String, usize> = HashMap::new();
        let mut imported: Vec<(Turn, Vec<TurnFile>)> = Vec::new();
        for record in parse_records(&text) {
            let repo_root = Path::new(&record.repo_root);
            for hash in record.before.iter().chain([&record.after]) {
                if !blobs.contains_key(hash)
                    && let Some(bytes) = git_blob(repo_root, hash)
                {
                    blobs.insert(hash.clone(), bytes);
                }
            }
            let file = TurnFile {
                turn_id: record.turn_id.clone(),
                path: record.path,
                before_hash: record.before,
                after_hash: record.after,
            };
            match order.get(&record.turn_id) {
                Some(&index) => {
                    let (turn, files) = &mut imported[index];
                    turn.ended = turn.ended.max(record.ended);
                    files.push(file);
                }
                None => {
                    order.insert(record.turn_id.clone(), imported.len());
                    let turn = Turn {
                        turn_id: record.turn_id,
                        session_id: record.session_id,
                        agent: record.agent,
                        prompt: record.prompt,
                        started: record.started,
                        ended: record.ended,
                        repo_root: record.repo_root,
                        transcript_path: None,
                    };
                    imported.push((turn, vec![file]));
                }
            }
        }
        let blobs: Vec<(String, &[u8])> = blobs
            .iter()
            .map(|(hash, bytes)| (hash.clone(), bytes.as_slice()))
            .collect();
        let turns = imported.iter().map(|(turn, files)| (turn, files.as_slice()));
        self.conn().transaction(|conn| insert(conn, turns, &blobs))?;
        std::fs::rename(log, log.with_extension("jsonl.imported"))?;
        log::info!("Imported {} agent turns from {}", imported.len(), log.display());
        Ok(())
    }
}

fn insert<'a>(
    conn: &mut SqliteConnection,
    turns: impl IntoIterator<Item = (&'a Turn, &'a [TurnFile])>,
    blobs: &[(String, &[u8])],
) -> QueryResult<()> {
    for (turn, files) in turns {
        diesel::insert_or_ignore_into(turns::table)
            .values(turn)
            .execute(conn)?;
        diesel::insert_or_ignore_into(turn_files::table)
            .values(files)
            .execute(conn)?;
    }
    for (hash, bytes) in blobs {
        diesel::insert_or_ignore_into(objects::table)
            .values(Object {
                hash,
                size: bytes.len() as i64,
                bytes,
            })
            .execute(conn)?;
    }
    Ok(())
}

fn git_blob(repo_root: &Path, hash: &str) -> Option<Vec<u8>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["cat-file", "blob", hash])
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}
