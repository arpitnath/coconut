//! Code actions menu state and the pure shaping of a server's answer: which actions we can
//! apply, and the per-file text edits inside a `WorkspaceEdit`.
use lsp_types::{
    AnnotatedTextEdit, CodeAction, CodeActionOrCommand, DocumentChangeOperation, DocumentChanges,
    OneOf, TextEdit, Uri, WorkspaceEdit,
};
use string_offset::CharOffset;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RequestId(u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeActionsRequest {
    pub id: RequestId,
    pub cursor: CharOffset,
}

#[derive(Debug, Default)]
pub struct CodeActionsMenu {
    next_id: u64,
    current: Option<(RequestId, CharOffset)>,
    actions: Vec<CodeAction>,
    anchor: Option<CharOffset>,
    selected: usize,
}

impl CodeActionsMenu {
    pub fn is_open(&self) -> bool {
        !self.actions.is_empty()
    }

    pub fn is_active(&self) -> bool {
        self.current.is_some() || self.is_open()
    }

    pub fn anchor(&self) -> Option<CharOffset> {
        self.anchor
    }

    pub fn begin_request(&mut self, cursor: CharOffset) -> CodeActionsRequest {
        self.next_id += 1;
        let id = RequestId(self.next_id);
        self.current = Some((id, cursor));
        CodeActionsRequest { id, cursor }
    }

    /// Stores the applicable actions from the answer to `id`, ignoring superseded answers.
    /// Returns whether anything changed.
    pub fn receive(&mut self, id: RequestId, answer: Vec<CodeActionOrCommand>) -> bool {
        let Some((current_id, cursor)) = self.current else {
            return false;
        };
        if current_id != id {
            return false;
        }
        self.current = None;
        self.actions = answer.into_iter().filter_map(applicable).collect();
        self.anchor = self.is_open().then_some(cursor);
        self.selected = 0;
        true
    }

    pub fn close(&mut self) {
        self.current = None;
        self.actions.clear();
        self.anchor = None;
        self.selected = 0;
    }

    pub fn select_next(&mut self) {
        if !self.actions.is_empty() {
            self.selected = (self.selected + 1) % self.actions.len();
        }
    }

    pub fn select_prev(&mut self) {
        if !self.actions.is_empty() {
            self.selected = (self.selected + self.actions.len() - 1) % self.actions.len();
        }
    }

    pub fn select(&mut self, row: usize) {
        if row < self.actions.len() {
            self.selected = row;
        }
    }

    pub fn selected_action(&self) -> Option<&CodeAction> {
        self.actions.get(self.selected)
    }

    /// `(row, action, is selected)` for every row.
    pub fn rows(&self) -> impl Iterator<Item = (usize, &CodeAction, bool)> {
        self.actions
            .iter()
            .enumerate()
            .map(move |(row, action)| (row, action, row == self.selected))
    }
}

/// An action we can apply: one that carries a workspace edit and is not disabled. Command-only
/// actions need `workspace/executeCommand` and the server's `applyEdit` round trip, which the
/// client does not answer yet.
fn applicable(action: CodeActionOrCommand) -> Option<CodeAction> {
    match action {
        CodeActionOrCommand::CodeAction(action)
            if action.edit.is_some() && action.disabled.is_none() =>
        {
            Some(action)
        }
        _ => None,
    }
}

/// The text edits in a workspace edit, grouped per file. Resource operations (create, rename,
/// delete) are not applied and are left out.
pub fn edits_per_file(edit: &WorkspaceEdit) -> Vec<(Uri, Vec<TextEdit>)> {
    let mut per_file = Vec::new();
    if let Some(changes) = &edit.changes {
        for (uri, edits) in changes {
            per_file.push((uri.clone(), edits.clone()));
        }
    }
    match &edit.document_changes {
        Some(DocumentChanges::Edits(document_edits)) => {
            for document_edit in document_edits {
                per_file.push((
                    document_edit.text_document.uri.clone(),
                    plain_edits(&document_edit.edits),
                ));
            }
        }
        Some(DocumentChanges::Operations(operations)) => {
            for operation in operations {
                if let DocumentChangeOperation::Edit(document_edit) = operation {
                    per_file.push((
                        document_edit.text_document.uri.clone(),
                        plain_edits(&document_edit.edits),
                    ));
                }
            }
        }
        None => {}
    }
    per_file
}

fn plain_edits(edits: &[OneOf<TextEdit, AnnotatedTextEdit>]) -> Vec<TextEdit> {
    edits
        .iter()
        .map(|edit| match edit {
            OneOf::Left(edit) => edit.clone(),
            OneOf::Right(annotated) => annotated.text_edit.clone(),
        })
        .collect()
}

#[cfg(test)]
#[path = "code_actions_tests.rs"]
mod tests;
