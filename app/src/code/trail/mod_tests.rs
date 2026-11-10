use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::{TimeZone, Utc};

use super::{FileChange, TrailStore, Turn, blob_hash, parse_records};
use crate::code::edit_log::LogLocation;
use crate::code::editor_management::CommitSha;

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn turn(id: &str, session: &str, minute: u32) -> Turn {
    Turn {
        turn_id: id.to_string(),
        session_id: session.to_string(),
        agent: "claude".to_string(),
        prompt: format!("prompt {id}"),
        started: Utc.with_ymd_and_hms(2026, 1, 1, 0, minute, 0).unwrap(),
        ended: Utc.with_ymd_and_hms(2026, 1, 1, 0, minute, 30).unwrap(),
        repo_root: "/r".to_string(),
        transcript_path: Some("/t.jsonl".to_string()),
    }
}

#[test]
fn hash_matches_git_hash_object() {
    let dir = tempfile::tempdir().unwrap();
    let content = "fn main() {}\nünïcode\n";
    std::fs::write(dir.path().join("a.rs"), content).unwrap();
    assert_eq!(blob_hash(content.as_bytes()), git(dir.path(), &["hash-object", "a.rs"]));
    assert_eq!(blob_hash(b""), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
}

#[test]
fn bad_lines_are_skipped() {
    let good = r#"{"turn_id":"t","session_id":"s","agent":"claude","prompt":"p","started":"2026-01-01T00:00:00Z","ended":"2026-01-01T00:01:00Z","repo_root":"/r","path":"a.rs","before":null,"after":"abc"}"#;
    let records = parse_records(&format!("{good}\nnot json\n{good}\n"));
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].before, None);
}

#[test]
fn record_and_query_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let store = TrailStore::open(&dir.path().join("trail.sqlite")).unwrap();
    let root = Path::new("/r");
    let first = turn("t1", "s1", 1);
    store
        .record_turn(
            &first,
            &[
                FileChange {
                    path: "a.rs".to_string(),
                    before: None,
                    after: b"one\n".to_vec(),
                },
                FileChange {
                    path: "b.rs".to_string(),
                    before: Some(b"old\n".to_vec()),
                    after: b"one\n".to_vec(),
                },
            ],
        )
        .unwrap();
    let second = turn("t2", "s2", 5);
    store
        .record_turn(
            &second,
            &[FileChange {
                path: "a.rs".to_string(),
                before: Some(b"one\n".to_vec()),
                after: b"two\n".to_vec(),
            }],
        )
        .unwrap();

    let history = store.turns_for_path(root, "a.rs");
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].0, first);
    assert_eq!(history[0].1.before_hash, None);
    assert_eq!(history[1].1.before_hash, Some(blob_hash(b"one\n")));
    assert_eq!(store.object(&history[1].1.after_hash), Some(b"two\n".to_vec()));
    assert!(store.turns_for_path(Path::new("/other"), "a.rs").is_empty());
    assert_eq!(store.object(&blob_hash(b"missing")), None);

    let sessions = store.turns_by_session(root);
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions["s1"], vec![first]);
    let summary = store.sessions_summary(root);
    assert_eq!(summary[0].session_id, "s2");
    assert_eq!((summary[1].turns, summary[1].files), (1, 2));
}

#[test]
fn imports_the_jsonl_log_once() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dunce::canonicalize(dir.path()).unwrap().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.rs"), "one\n").unwrap();
    let before = git(&repo, &["hash-object", "-w", "a.rs"]);
    std::fs::write(repo.join("a.rs"), "two\n").unwrap();
    let after = git(&repo, &["hash-object", "-w", "a.rs"]);
    let config_dir = dir.path().join("projects");
    let location = LogLocation {
        config_dir: config_dir.clone(),
        projects: vec![("demo".to_string(), vec![repo.clone()])],
        trail_disabled: Vec::new(),
    };
    let log = config_dir.join("demo/edits.jsonl");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    let root = repo.to_string_lossy();
    let line = |turn: &str, path: &str, before: &str| {
        format!(
            r#"{{"turn_id":"{turn}","session_id":"s","agent":"claude","prompt":"p","started":"2026-01-01T00:00:00Z","ended":"2026-01-01T00:01:00Z","repo_root":"{root}","path":"{path}","before":{before},"after":"{after}"}}"#
        )
    };
    let text = [
        line("t1", "a.rs", &format!("\"{before}\"")),
        line("t1", "new.rs", "null"),
    ]
    .join("\n");
    std::fs::write(&log, text).unwrap();

    let store = TrailStore::for_repo(&location, &repo).unwrap();
    assert!(!log.exists());
    assert!(PathBuf::from(format!("{}.imported", log.display())).exists());
    assert!(config_dir.join("demo/trail.sqlite").exists());
    let history = store.turns_for_path(&repo, "a.rs");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].0.turn_id, "t1");
    assert_eq!(store.object(&before), Some(b"one\n".to_vec()));
    assert_eq!(store.object(&after), Some(b"two\n".to_vec()));
    assert_eq!(store.turns_for_path(&repo, "new.rs")[0].1.before_hash, None);
    assert!(std::sync::Arc::ptr_eq(&store, &TrailStore::for_repo(&location, &repo).unwrap()));
}

#[test]
fn finds_the_commit_that_holds_a_blob() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    git(repo, &["init", "-q"]);
    std::fs::write(repo.join("a.rs"), "one\n").unwrap();
    let commit = |message: &str| {
        git(repo, &["add", "."]);
        git(
            repo,
            &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", message],
        );
        git(repo, &["rev-parse", "HEAD"])
    };
    let first = commit("one");
    std::fs::write(repo.join("b.rs"), "b\n").unwrap();
    commit("two");
    let found = futures_lite::future::block_on(TrailStore::commit_containing(
        repo,
        &blob_hash(b"one\n"),
    ));
    assert_eq!(found, CommitSha::parse(&first));
    let missing = futures_lite::future::block_on(TrailStore::commit_containing(
        repo,
        &blob_hash(b"never\n"),
    ));
    assert_eq!(missing, None);
}
