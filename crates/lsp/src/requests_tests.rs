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
