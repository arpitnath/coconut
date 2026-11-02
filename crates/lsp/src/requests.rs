use std::collections::HashSet;

use lsp_types::{CompletionItem, CompletionList};

/// Merges completion answers given in server priority order. Items keep that order, an item whose
/// label and kind a higher-priority server already offered is dropped, and the merge is incomplete
/// when any answer was. Each item comes with the index of the answer it came from.
pub fn merge_completions(
    answers: Vec<Option<CompletionList>>,
) -> (Vec<(usize, CompletionItem)>, bool) {
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    let mut is_incomplete = false;
    for (index, list) in answers.into_iter().enumerate() {
        let Some(list) = list else {
            continue;
        };
        is_incomplete |= list.is_incomplete;
        for item in list.items {
            let key = (
                item.label.clone(),
                item.kind.map(|kind| format!("{kind:?}")),
            );
            if seen.insert(key) {
                items.push((index, item));
            }
        }
    }
    (items, is_incomplete)
}

#[cfg(test)]
#[path = "requests_tests.rs"]
mod tests;
