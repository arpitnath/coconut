use std::time::Duration;

use super::*;

#[test]
fn backoff_doubles_for_crashes_in_a_row() {
    let quick = Some(Duration::from_secs(5));
    assert_eq!(next_crash(0, None), (1, Some(Duration::from_secs(1))));
    assert_eq!(next_crash(1, quick), (2, Some(Duration::from_secs(2))));
    assert_eq!(next_crash(2, quick), (3, Some(Duration::from_secs(4))));
}

#[test]
fn gives_up_after_max_auto_restarts() {
    assert_eq!(
        next_crash(MAX_AUTO_RESTARTS, Some(Duration::from_secs(5))),
        (MAX_AUTO_RESTARTS + 1, None)
    );
}

#[test]
fn crash_after_window_resets_count() {
    let late = Some(CRASH_WINDOW + Duration::from_secs(1));
    assert_eq!(
        next_crash(MAX_AUTO_RESTARTS, late),
        (1, Some(Duration::from_secs(1)))
    );
}

#[test]
fn capabilities_follow_the_advertised_providers() {
    let capabilities = lsp_types::ServerCapabilities {
        hover_provider: Some(lsp_types::HoverProviderCapability::Simple(false)),
        rename_provider: Some(lsp_types::OneOf::Left(true)),
        code_action_provider: Some(lsp_types::CodeActionProviderCapability::Simple(true)),
        ..Default::default()
    };
    assert!(!advertises(&capabilities, LspCapability::Hover));
    assert!(advertises(&capabilities, LspCapability::Rename));
    assert!(advertises(&capabilities, LspCapability::CodeAction));
    assert!(!advertises(&capabilities, LspCapability::Completion));
    assert!(!advertises(&capabilities, LspCapability::Formatting));
}

#[test]
fn reinstalls_once_after_three_failed_starts() {
    assert!(!should_reinstall(2, false));
    assert!(should_reinstall(3, false));
    assert!(!should_reinstall(4, true));
}
