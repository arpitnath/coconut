use std::time::Duration;

use instant::Instant;

use super::*;

fn blocked(source: BlockedSource) -> CLIAgentSessionStatus {
    CLIAgentSessionStatus::Blocked {
        message: None,
        source,
    }
}

#[test]
fn sort_order_puts_blocked_then_in_progress_then_rest() {
    let now = Instant::now();
    let older = now - Duration::from_secs(60);
    let mut rows = vec![
        ("done", CLIAgentSessionStatus::Success, now),
        ("working-old", CLIAgentSessionStatus::InProgress, older),
        (
            "permission",
            blocked(BlockedSource::PermissionRequest),
            older,
        ),
        ("cancelled", CLIAgentSessionStatus::Cancelled, older),
        ("working-new", CLIAgentSessionStatus::InProgress, now),
        ("question", blocked(BlockedSource::QuestionAsked), now),
        (
            "failed",
            CLIAgentSessionStatus::Failed {
                error_type: None,
                message: None,
            },
            now - Duration::from_secs(5),
        ),
    ];
    rows.sort_by_key(|(_, status, since)| sort_key(status, *since));
    let order: Vec<&str> = rows.iter().map(|(name, _, _)| *name).collect();
    assert_eq!(
        order,
        [
            "question",
            "permission",
            "working-new",
            "working-old",
            "done",
            "failed",
            "cancelled"
        ]
    );
}

#[test]
fn time_in_state_formatting() {
    assert_eq!(format_time_in_state(Duration::from_secs(0)), "0 s");
    assert_eq!(format_time_in_state(Duration::from_secs(12)), "12 s");
    assert_eq!(format_time_in_state(Duration::from_secs(59)), "59 s");
    assert_eq!(format_time_in_state(Duration::from_secs(60)), "1 min");
    assert_eq!(
        format_time_in_state(Duration::from_secs(3 * 60 + 59)),
        "3 min"
    );
    assert_eq!(format_time_in_state(Duration::from_secs(2 * 3600)), "2 h");
    assert_eq!(format_time_in_state(Duration::from_secs(3 * 86400)), "3 d");
}
