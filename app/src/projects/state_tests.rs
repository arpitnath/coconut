use chrono::{Duration, TimeZone};

use super::*;

#[test]
fn formats_relative_times() {
    let now = Utc.with_ymd_and_hms(2026, 11, 2, 12, 0, 0).unwrap();
    let ago = |duration: Duration| format_last_opened(now - duration, now);
    assert_eq!(ago(Duration::seconds(20)), "just now");
    assert_eq!(ago(Duration::seconds(-5)), "just now");
    assert_eq!(ago(Duration::minutes(5)), "5 min ago");
    assert_eq!(ago(Duration::minutes(130)), "2 h ago");
    assert_eq!(ago(Duration::hours(30)), "yesterday");
    assert_eq!(ago(Duration::days(3)), "3 days ago");
    assert_eq!(ago(Duration::days(40)), "Sep 23, 2026");
}

#[test]
fn orders_by_most_recent_with_unopened_last() {
    let now = Utc.with_ymd_and_hms(2026, 11, 2, 12, 0, 0).unwrap();
    let ids = ["alpha", "beta", "gamma", "delta"].map(|slug| ProjectId(slug.into()));
    let last_opened = LastOpened::from([
        ("beta".to_string(), now - Duration::days(2)),
        ("delta".to_string(), now),
    ]);
    let mut items: Vec<_> = ids.iter().map(|id| (id, ())).collect();
    sort_by_last_opened(&mut items, &last_opened);
    let order: Vec<&str> = items.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(order, ["delta", "beta", "alpha", "gamma"]);
}

#[test]
fn round_trips_state_file() {
    let dir = tempfile::tempdir().unwrap();
    assert!(load(dir.path()).is_empty());
    let last_opened = LastOpened::from([(
        "coconut".to_string(),
        Utc.with_ymd_and_hms(2026, 11, 2, 12, 0, 0).unwrap(),
    )]);
    save(dir.path(), &last_opened).unwrap();
    assert!(
        std::fs::read_to_string(state_path(dir.path()))
            .unwrap()
            .contains("2026-11-02T12:00:00Z")
    );
    assert_eq!(load(dir.path()), last_opened);
}
