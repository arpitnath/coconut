use std::collections::HashSet;
use std::time::Duration;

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

/// An editor request that can be re-issued once after its server restarts.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RequestKind {
    Completion,
    SignatureHelp,
    Hover,
    CodeActions,
    Rename,
}

/// How long after it was sent a request is still worth re-issuing.
pub const REPLAY_WINDOW: Duration = Duration::from_secs(10);

/// Whether a request of `kind` sent at buffer version `sent_version`, `age` ago, should be
/// re-issued now that its server restarted after a crash: the buffer is still at that version, it
/// is still the editor's latest request kind, and it is recent.
pub fn should_replay(
    kind: RequestKind,
    sent_version: usize,
    latest_kind: Option<RequestKind>,
    current_version: usize,
    age: Duration,
) -> bool {
    sent_version == current_version && latest_kind == Some(kind) && age <= REPLAY_WINDOW
}

#[cfg(test)]
#[path = "requests_tests.rs"]
mod tests;
