use super::{ProcessRow, Snapshot, memory};

#[test]
fn memory_formats_mb_and_gb() {
    assert_eq!(memory(0), "0 MB");
    assert_eq!(memory(512 * 1024 * 1024), "512 MB");
    assert_eq!(memory(3 * 1024 * 1024 * 1024 / 2), "1.50 GB");
}

#[test]
fn plain_text_leads_with_numbers_and_indents_children() {
    let snapshot = Snapshot {
        rows: vec![
            ProcessRow {
                pid: 1,
                depth: 0,
                name: "warp-oss".into(),
                label: None,
                rss_bytes: 200 * 1024 * 1024,
                cpu: 3.0,
            },
            ProcessRow {
                pid: 2,
                depth: 1,
                name: "zsh".into(),
                label: Some("tab 1 · ~/code".into()),
                rss_bytes: 6 * 1024 * 1024,
                cpu: 0.0,
            },
        ],
        total_rss_bytes: 206 * 1024 * 1024,
    };
    let text = snapshot.plain_text();
    assert!(text.starts_with("2 processes · 206 MB resident\n"));
    assert!(text.contains("   200 MB   3.0%       1  warp-oss\n"));
    assert!(text.contains("     6 MB   0.0%       2    zsh  tab 1 · ~/code\n"));
}
