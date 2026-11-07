use std::path::{Path, PathBuf};

use super::{first_line, LogLocation};

#[test]
fn prompt_is_first_non_empty_line_cut_to_200() {
    assert_eq!(first_line("\n  fix the bug  \nmore"), "fix the bug");
    assert_eq!(first_line(&"x".repeat(300)).chars().count(), 200);
}

#[test]
fn project_repos_keep_the_trail_beside_the_project() {
    let repo = Path::new("/nonexistent/repo");
    let mut location = LogLocation {
        config_dir: PathBuf::from("/c"),
        projects: vec![("demo".to_string(), vec![repo.to_path_buf()])],
        trail_disabled: Vec::new(),
    };
    assert_eq!(location.log_path(repo), Some(PathBuf::from("/c/demo/edits.jsonl")));
    assert_eq!(location.store_path(repo), Some(PathBuf::from("/c/demo/trail.sqlite")));
    assert!(location.trail_enabled(repo));
    location.trail_disabled.push("demo".to_string());
    assert!(!location.trail_enabled(repo));
    assert!(location.trail_enabled(Path::new("/elsewhere")));
}

#[test]
fn transcript_files_after_the_turn_start_without_repeats() {
    use chrono::{TimeZone, Utc};
    let since = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 10).unwrap();
    let line = |at: &str, name: &str, file: &str| {
        format!(
            r#"{{"type":"assistant","timestamp":"{at}","message":{{"content":[{{"type":"tool_use","name":"{name}","input":{{"file_path":"{file}"}}}}]}}}}"#
        )
    };
    let transcript = [
        line("2026-01-01T00:00:05Z", "Edit", "/r/old.rs"),
        line("2026-01-01T00:00:20Z", "Edit", "/r/a.rs"),
        line("2026-01-01T00:00:30Z", "Read", "/r/read.rs"),
        line("2026-01-01T00:00:40Z", "Write", "/r/a.rs"),
        line("2026-01-01T00:00:50Z", "Write", "/r/b.rs"),
    ]
    .join("\n");
    assert_eq!(super::files_since(&transcript, since), vec!["/r/a.rs", "/r/b.rs"]);
}
