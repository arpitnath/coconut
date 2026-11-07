use std::path::{Path, PathBuf};

use super::{first_line, parse_records, LogLocation};

#[test]
fn prompt_is_first_non_empty_line_cut_to_200() {
    assert_eq!(first_line("\n  fix the bug  \nmore"), "fix the bug");
    assert_eq!(first_line(&"x".repeat(300)).chars().count(), 200);
}

#[test]
fn bad_lines_are_skipped() {
    let good = r#"{"turn_id":"t","session_id":"s","agent":"claude","prompt":"p","started":"2026-01-01T00:00:00Z","ended":"2026-01-01T00:01:00Z","repo_root":"/r","path":"a.rs","before":null,"after":"abc"}"#;
    let records = parse_records(&format!("{good}\nnot json\n{good}\n"));
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].before, None);
}

#[test]
fn project_repos_log_beside_the_project() {
    let location = LogLocation {
        config_dir: PathBuf::from("/c"),
        projects: vec![("demo".to_string(), vec![PathBuf::from("/nonexistent/repo")])],
    };
    assert_eq!(
        location.log_path(Path::new("/nonexistent/repo")),
        Some(PathBuf::from("/c/demo/edits.jsonl"))
    );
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
