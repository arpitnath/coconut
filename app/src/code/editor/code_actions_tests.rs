use std::collections::HashMap;
use std::str::FromStr;

use lsp_types::{
    AnnotatedTextEdit, CodeAction, CodeActionDisabled, CodeActionOrCommand, Command,
    DocumentChanges, OneOf, OptionalVersionedTextDocumentIdentifier, Position, Range,
    TextDocumentEdit, TextEdit, Uri, WorkspaceEdit,
};
use string_offset::CharOffset;

use super::{CodeActionsMenu, edits_per_file};

fn uri(path: &str) -> Uri {
    Uri::from_str(&format!("file://{path}")).unwrap()
}

fn edit(text: &str) -> TextEdit {
    TextEdit {
        range: Range::new(Position::new(0, 0), Position::new(0, 1)),
        new_text: text.to_string(),
    }
}

fn action(title: &str, edit: Option<WorkspaceEdit>) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title: title.to_string(),
        edit,
        ..Default::default()
    })
}

fn with_changes(path: &str, edits: Vec<TextEdit>) -> WorkspaceEdit {
    WorkspaceEdit {
        changes: Some(HashMap::from([(uri(path), edits)])),
        ..Default::default()
    }
}

#[test]
fn only_enabled_actions_with_edits_are_kept() {
    let mut disabled = CodeAction {
        title: "nope".to_string(),
        edit: Some(with_changes("/a.ts", vec![edit("x")])),
        ..Default::default()
    };
    disabled.disabled = Some(CodeActionDisabled {
        reason: "not here".to_string(),
    });
    let answer = vec![
        action(
            "Add import",
            Some(with_changes("/a.ts", vec![edit("import x;")])),
        ),
        action("Command only", None),
        CodeActionOrCommand::Command(Command::new("Run".into(), "cmd".into(), None)),
        CodeActionOrCommand::CodeAction(disabled),
        action("Fix all", Some(with_changes("/a.ts", vec![edit("y")]))),
    ];

    let mut menu = CodeActionsMenu::default();
    let request = menu.begin_request(CharOffset::from(5));
    assert!(menu.receive(request.id, answer));
    let titles: Vec<_> = menu
        .rows()
        .map(|(_, action, _)| action.title.as_str())
        .collect();
    assert_eq!(titles, ["Add import", "Fix all"]);
    assert_eq!(menu.anchor(), Some(CharOffset::from(5)));
    assert_eq!(menu.selected_action().unwrap().title, "Add import");
}

#[test]
fn stale_answers_are_ignored_and_empty_answers_close() {
    let mut menu = CodeActionsMenu::default();
    let first = menu.begin_request(CharOffset::from(1));
    let second = menu.begin_request(CharOffset::from(2));
    assert!(!menu.receive(
        first.id,
        vec![action("x", Some(with_changes("/a", vec![edit("x")])))]
    ));
    assert!(menu.receive(second.id, vec![]));
    assert!(!menu.is_open());
    assert!(!menu.is_active());
    assert_eq!(menu.anchor(), None);
}

#[test]
fn selection_wraps() {
    let mut menu = CodeActionsMenu::default();
    let request = menu.begin_request(CharOffset::from(0));
    menu.receive(
        request.id,
        vec![
            action("a", Some(with_changes("/a", vec![edit("1")]))),
            action("b", Some(with_changes("/a", vec![edit("2")]))),
        ],
    );
    menu.select_prev();
    assert_eq!(menu.selected_action().unwrap().title, "b");
    menu.select_next();
    assert_eq!(menu.selected_action().unwrap().title, "a");
    menu.select(1);
    assert_eq!(menu.selected_action().unwrap().title, "b");
}

#[test]
fn edits_are_collected_from_changes_and_document_changes() {
    let mut workspace_edit = with_changes("/a.ts", vec![edit("from changes")]);
    workspace_edit.document_changes = Some(DocumentChanges::Edits(vec![TextDocumentEdit {
        text_document: OptionalVersionedTextDocumentIdentifier {
            uri: uri("/b.ts"),
            version: None,
        },
        edits: vec![
            OneOf::Left(edit("plain")),
            OneOf::Right(AnnotatedTextEdit {
                text_edit: edit("annotated"),
                annotation_id: "id".to_string(),
            }),
        ],
    }]));

    let per_file = edits_per_file(&workspace_edit);
    assert_eq!(per_file.len(), 2);
    assert_eq!(per_file[0].0, uri("/a.ts"));
    assert_eq!(per_file[0].1[0].new_text, "from changes");
    assert_eq!(per_file[1].0, uri("/b.ts"));
    let texts: Vec<_> = per_file[1].1.iter().map(|e| e.new_text.as_str()).collect();
    assert_eq!(texts, ["plain", "annotated"]);
}
