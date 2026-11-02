use std::time::Duration;

use lsp_types::{CompletionItem, CompletionItemKind, CompletionList};

use super::*;

fn item(label: &str, kind: CompletionItemKind) -> CompletionItem {
    CompletionItem {
        label: label.to_string(),
        kind: Some(kind),
        ..Default::default()
    }
}

#[test]
fn completions_merge_in_priority_order_without_duplicates() {
    let first = CompletionList {
        is_incomplete: false,
        items: vec![
            item("print", CompletionItemKind::FUNCTION),
            item("path", CompletionItemKind::MODULE),
        ],
    };
    let second = CompletionList {
        is_incomplete: true,
        items: vec![
            item("print", CompletionItemKind::FUNCTION),
            item("print", CompletionItemKind::KEYWORD),
            item("pass", CompletionItemKind::KEYWORD),
        ],
    };
    let (items, is_incomplete) = merge_completions(vec![Some(first), None, Some(second)]);
    let labels: Vec<_> = items
        .iter()
        .map(|(source, item)| (*source, item.label.as_str(), item.kind))
        .collect();
    assert_eq!(
        labels,
        vec![
            (0, "print", Some(CompletionItemKind::FUNCTION)),
            (0, "path", Some(CompletionItemKind::MODULE)),
            (2, "print", Some(CompletionItemKind::KEYWORD)),
            (2, "pass", Some(CompletionItemKind::KEYWORD)),
        ]
    );
    assert!(is_incomplete);
}

#[test]
fn replays_only_an_unchanged_recent_latest_request() {
    let kind = RequestKind::Completion;
    let recent = Duration::from_secs(3);
    assert!(should_replay(kind, 7, Some(kind), 7, recent));
    assert!(should_replay(kind, 7, Some(kind), 7, REPLAY_WINDOW));
    assert!(!should_replay(kind, 7, Some(kind), 8, recent));
    assert!(!should_replay(kind, 7, Some(RequestKind::Hover), 7, recent));
    assert!(!should_replay(kind, 7, None, 7, recent));
    assert!(!should_replay(
        kind,
        7,
        Some(kind),
        7,
        REPLAY_WINDOW + Duration::from_secs(1)
    ));
}
