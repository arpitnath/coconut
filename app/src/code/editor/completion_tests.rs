use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation, InsertTextFormat,
    Position, Range, TextEdit,
};
use string_offset::CharOffset;
use warp_core::ui::icons::Icon;

use super::{
    ColourRole, CompletionMenu, VISIBLE_ROWS, cursor_after_insertion, edit_range, icon_for_kind,
    insertion_text, merge_resolved_item, rank, strip_snippet,
};

fn item(label: &str) -> CompletionItem {
    CompletionItem {
        label: label.to_string(),
        ..Default::default()
    }
}

fn labels(items: &[CompletionItem], order: &[usize]) -> Vec<String> {
    order.iter().map(|&i| items[i].label.clone()).collect()
}

#[test]
fn rank_prefers_exact_then_word_starts_then_subsequence() {
    let items = [
        item("map"),
        item("flatMap"),
        item("Map"),
        item("myApp"),
        item("zip"),
    ];
    assert_eq!(
        labels(&items, &rank(&items, "map")),
        ["map", "Map", "myApp", "flatMap"],
        "exact (matching case first), then camelCase starts; zip excluded"
    );
}

#[test]
fn rank_uses_sort_text_then_label_for_equal_scores() {
    let mut late = item("aaa");
    late.sort_text = Some("zzz".to_string());
    let items = [late, item("abc"), item("aab")];
    assert_eq!(labels(&items, &rank(&items, "a")), ["aab", "abc", "aaa"]);
}

#[test]
fn rank_matches_filter_text_when_present() {
    let mut aliased = item("Something Else");
    aliased.filter_text = Some("console".to_string());
    let items = [item("const"), aliased];
    assert_eq!(
        labels(&items, &rank(&items, "cons")),
        ["Something Else", "const"]
    );
}

#[test]
fn empty_query_sorts_by_label() {
    // LSP: when sortText is omitted, the label is the sort text.
    let items = [item("b"), item("a")];
    assert_eq!(rank(&items, ""), [1, 0]);
}

#[test]
fn insertion_text_prefers_edit_then_insert_text_then_label() {
    let mut with_edit = item("label");
    with_edit.insert_text = Some("insert".to_string());
    with_edit.text_edit = Some(CompletionTextEdit::Edit(TextEdit {
        range: Range::new(Position::new(0, 0), Position::new(0, 3)),
        new_text: "edited".to_string(),
    }));
    assert_eq!(insertion_text(&with_edit), "edited");
    assert_eq!(edit_range(&with_edit).unwrap().end.character, 3);

    let mut with_insert = item("label");
    with_insert.insert_text = Some("insert".to_string());
    assert_eq!(insertion_text(&with_insert), "insert");
    assert_eq!(edit_range(&with_insert), None);

    assert_eq!(insertion_text(&item("label")), "label");
}

#[test]
fn snippet_items_are_reduced_to_plain_text() {
    let mut snippet = item("forEach");
    snippet.insert_text = Some("forEach((${1:item}) => {\n\t$0\n})".to_string());
    snippet.insert_text_format = Some(InsertTextFormat::SNIPPET);
    assert_eq!(insertion_text(&snippet), "forEach((item) => {\n\t\n})");
}

#[test]
fn strip_snippet_handles_choices_nesting_and_escapes() {
    assert_eq!(strip_snippet("${1|public,private|} $2 \\$x"), "public  $x");
    assert_eq!(strip_snippet("${1:outer ${2:inner}}"), "outer inner");
    assert_eq!(strip_snippet("plain"), "plain");
}

#[test]
fn menu_ignores_stale_answers_and_tracks_the_query() {
    let mut menu = CompletionMenu::default();
    let first = menu.begin_request(CharOffset::from(0), CharOffset::from(1), "m".into(), None);
    let second = menu.begin_request(CharOffset::from(0), CharOffset::from(2), "ma".into(), None);
    assert!(!menu.receive(first.id, vec![item("stale")], false));
    assert!(!menu.is_open());
    assert!(menu.receive(
        second.id,
        vec![item("map"), item("max"), item("zip")],
        false
    ));
    assert!(menu.is_open());
    assert_eq!(menu.match_count(), 2);
    assert_eq!(menu.selected_item().unwrap().label, "map");

    assert!(
        !menu.update_query("max".into()),
        "extending a complete answer filters locally"
    );
    assert_eq!(menu.match_count(), 1);
    assert!(
        menu.update_query("m".into()),
        "shrinking below the asked prefix re-queries"
    );
    assert_eq!(
        menu.match_count(),
        2,
        "and keeps filtering locally meanwhile"
    );
}

#[test]
fn incomplete_answers_always_requery() {
    let mut menu = CompletionMenu::default();
    let request = menu.begin_request(CharOffset::from(0), CharOffset::from(1), "a".into(), None);
    menu.receive(request.id, vec![item("abc")], true);
    assert!(menu.update_query("ab".into()));
}

#[test]
fn requery_answer_keeps_the_selected_label() {
    let mut menu = CompletionMenu::default();
    let first = menu.begin_request(CharOffset::from(0), CharOffset::from(1), "m".into(), None);
    menu.receive(first.id, vec![item("map"), item("max"), item("min")], true);
    menu.select_next();
    assert_eq!(menu.selected_item().unwrap().label, "max");

    let second = menu.begin_request(CharOffset::from(0), CharOffset::from(1), "m".into(), None);
    menu.receive(
        second.id,
        vec![item("mab"), item("map"), item("max"), item("min")],
        true,
    );
    assert_eq!(menu.selected_item().unwrap().label, "max");

    let third = menu.begin_request(CharOffset::from(0), CharOffset::from(1), "m".into(), None);
    menu.receive(third.id, vec![item("mab"), item("min")], true);
    assert_eq!(
        menu.selected_item().unwrap().label,
        "mab",
        "falls back to the first row when the label is gone"
    );
}

#[test]
fn label_match_positions_follow_the_ranked_rows() {
    let mut menu = CompletionMenu::default();
    let request = menu.begin_request(
        CharOffset::from(0),
        CharOffset::from(0),
        "fb".to_string(),
        None,
    );
    let mut aliased = item("fooBaz");
    aliased.filter_text = Some("zzfb".to_string());
    menu.receive(request.id, vec![item("fooBar"), aliased], false);
    assert_eq!(menu.label_match_positions(0), [0, 3]);
    assert!(menu.label_match_positions(1).is_empty());
}

#[test]
fn selection_wraps_and_the_visible_window_follows_it() {
    let mut menu = CompletionMenu::default();
    let request = menu.begin_request(
        CharOffset::from(0),
        CharOffset::from(0),
        String::new(),
        None,
    );
    let items: Vec<_> = (0..15).map(|i| item(&format!("item{i:02}"))).collect();
    menu.receive(request.id, items, false);
    menu.select_prev();
    assert_eq!(menu.selected_item().unwrap().label, "item14");
    let rows: Vec<_> = menu.visible_rows().collect();
    assert_eq!(rows.len(), VISIBLE_ROWS);
    assert_eq!(rows[0].1.label, "item05");
    assert!(rows.last().unwrap().2, "the selected row is in the window");
    menu.select_next();
    assert_eq!(menu.selected_item().unwrap().label, "item00");
}

#[test]
fn close_keeps_triggers_and_request_numbering() {
    let mut menu = CompletionMenu::default();
    menu.set_triggers(vec![".".to_string()]);
    let first = menu.begin_request(
        CharOffset::from(0),
        CharOffset::from(0),
        String::new(),
        None,
    );
    menu.close();
    assert!(!menu.is_active());
    assert!(menu.is_trigger_char('.'));
    let second = menu.begin_request(
        CharOffset::from(0),
        CharOffset::from(0),
        String::new(),
        None,
    );
    assert!(second.id > first.id);
}

#[test]
fn cursor_lands_after_the_inserted_text_accounting_for_earlier_edits() {
    let primary_start = CharOffset::from(20);
    let import = (
        "import x;\n".to_string(),
        CharOffset::from(0)..CharOffset::from(0),
    );
    let later = (
        "ignored".to_string(),
        CharOffset::from(30)..CharOffset::from(31),
    );
    assert_eq!(
        cursor_after_insertion(primary_start, "value", &[import, later]),
        CharOffset::from(20 + 5 + 10)
    );
}

fn import_edit() -> TextEdit {
    TextEdit {
        range: Range::new(Position::new(0, 0), Position::new(0, 0)),
        new_text: "import { map } from './map';\n".to_string(),
    }
}

#[test]
fn merge_resolved_item_fills_lazy_fields_and_keeps_the_rest() {
    let mut original = item("map");
    original.detail = Some("list detail".to_string());
    original.sort_text = Some("0".to_string());
    let resolved = CompletionItem {
        label: "map".to_string(),
        documentation: Some(Documentation::String("Maps each item.".to_string())),
        additional_text_edits: Some(vec![import_edit()]),
        ..Default::default()
    };
    merge_resolved_item(&mut original, resolved);
    assert_eq!(
        original.documentation,
        Some(Documentation::String("Maps each item.".to_string()))
    );
    assert_eq!(original.additional_text_edits, Some(vec![import_edit()]));
    assert_eq!(original.detail.as_deref(), Some("list detail"));
    assert_eq!(original.sort_text.as_deref(), Some("0"));
}

#[test]
fn resolve_targets_the_selection_once_and_drops_stale_answers() {
    let mut menu = CompletionMenu::default();
    let request = menu.begin_request(
        CharOffset::from(0),
        CharOffset::from(0),
        String::new(),
        None,
    );
    let mut documented = item("b");
    documented.documentation = Some(Documentation::String("docs".to_string()));
    menu.receive(request.id, vec![item("a"), documented], false);

    let (key, target) = menu.resolve_target().expect("undocumented selection");
    assert_eq!(target.label, "a");

    let resolved = CompletionItem {
        additional_text_edits: Some(vec![import_edit()]),
        ..item("a")
    };
    assert!(menu.merge_resolved(key, Some(resolved)));
    assert_eq!(
        menu.selected_item().unwrap().additional_text_edits,
        Some(vec![import_edit()])
    );
    assert!(menu.resolve_target().is_none(), "resolved once");

    menu.select_next();
    assert!(menu.resolve_target().is_none(), "already documented");

    let requery = menu.begin_request(CharOffset::from(0), CharOffset::from(1), "a".into(), None);
    menu.receive(requery.id, vec![item("a")], false);
    assert!(!menu.merge_resolved(key, Some(item("a"))), "stale list");
    assert!(menu.resolve_target().is_some());
}

#[test]
fn icon_for_kind_colours_by_syntax_role() {
    assert_eq!(
        icon_for_kind(Some(CompletionItemKind::METHOD)),
        (Icon::Code2, ColourRole::Function)
    );
    assert_eq!(
        icon_for_kind(Some(CompletionItemKind::FUNCTION)),
        icon_for_kind(Some(CompletionItemKind::METHOD))
    );
    assert_eq!(
        icon_for_kind(Some(CompletionItemKind::INTERFACE)).1,
        ColourRole::Type
    );
    assert_eq!(
        icon_for_kind(Some(CompletionItemKind::KEYWORD)).1,
        ColourRole::Keyword
    );
    assert_eq!(
        icon_for_kind(Some(CompletionItemKind::FIELD)).1,
        ColourRole::Property
    );
    assert_eq!(
        icon_for_kind(Some(CompletionItemKind::SNIPPET)).1,
        ColourRole::Muted
    );
    assert_eq!(
        icon_for_kind(Some(CompletionItemKind::FOLDER)),
        (Icon::Folder, ColourRole::Muted)
    );
    assert_eq!(icon_for_kind(None), (Icon::Circle, ColourRole::Muted));
}
