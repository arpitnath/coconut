use std::collections::HashMap;

use warpui::platform::keyboard::KeyCode;

use super::{
    FileOpenRoute, PlusAction, SelectedTabColor, ShortcutModifierKind, TAB_ACTIVATE_BINDING_NAMES,
    TAB_ACTIVATE_LAST_BINDING_NAME, TabShortcutModifierState, ViewKeyRoute, ViewKind, is_closable,
    next_tab_color, route_focus_view, tab_activate_binding_name, tab_group_menu_entry_flags,
    views_in_order,
};
use crate::themes::theme::AnsiColorIdentifier;
use crate::ui_components::color_dot::TAB_COLOR_OPTIONS;
use crate::workspace::tab_group::{TabGroup, TabGroupId};

/// Build a `tab_groups` map containing exactly the given group ids.
fn groups(ids: &[TabGroupId]) -> HashMap<TabGroupId, TabGroup> {
    ids.iter()
        .map(|id| {
            let mut group = TabGroup::new();
            group.id = *id;
            (*id, group)
        })
        .collect()
}

// GH-13073: a tab that is the sole member of its group must NOT be offered
// "New group with tab" (it would just recreate an identical single-tab group);
// it offers "Remove from group" instead.
#[test]
fn sole_member_of_group_hides_new_group_and_offers_remove() {
    let gid = TabGroupId::new();
    let (show_new_group, _show_move_to_group, show_remove_from_group) =
        tab_group_menu_entry_flags(Some(gid), &groups(&[gid]), /* is_only_member */ true);

    assert!(
        !show_new_group,
        "the sole member of a group should not offer 'New group with tab'"
    );
    assert!(
        show_remove_from_group,
        "a tab in a group should offer 'Remove from group'"
    );
}

#[test]
fn tab_shortcut_modifier_state_clear_reports_whether_state_changed() {
    let mut state = TabShortcutModifierState::new();

    assert!(!state.clear_held_keys());

    assert!(state.held_keys.insert(KeyCode::SuperLeft));
    assert!(state.held_kinds().is_empty());
    assert!(state.reveal_key_if_held(KeyCode::SuperLeft));
    assert_eq!(
        state.held_kinds(),
        [ShortcutModifierKind::Super].into_iter().collect()
    );

    assert!(state.clear_held_keys());
    assert!(state.held_kinds().is_empty());
    assert!(!state.clear_held_keys());
}

#[test]
fn tab_shortcut_modifier_state_only_reveals_keys_that_remain_held() {
    let mut state = TabShortcutModifierState::new();

    assert!(!state.reveal_key_if_held(KeyCode::SuperLeft));

    assert!(state.held_keys.insert(KeyCode::SuperLeft));
    assert!(state.held_keys.remove(&KeyCode::SuperLeft));
    assert!(!state.reveal_key_if_held(KeyCode::SuperLeft));
    assert!(state.held_kinds().is_empty());
}

#[test]
fn tab_activate_binding_name_prefers_numbered_binding_for_final_tab() {
    assert_eq!(
        tab_activate_binding_name(2, 3),
        Some(TAB_ACTIVATE_BINDING_NAMES[2])
    );
    assert_eq!(
        tab_activate_binding_name(7, 8),
        Some(TAB_ACTIVATE_BINDING_NAMES[7])
    );
}

#[test]
fn tab_activate_binding_name_uses_last_tab_binding_beyond_numbered_tabs() {
    assert_eq!(
        tab_activate_binding_name(8, 9),
        Some(TAB_ACTIVATE_LAST_BINDING_NAME)
    );
    assert_eq!(
        tab_activate_binding_name(9, 10),
        Some(TAB_ACTIVATE_LAST_BINDING_NAME)
    );
}

#[test]
fn tab_activate_binding_name_omits_unbound_and_out_of_bounds_tabs() {
    assert_eq!(tab_activate_binding_name(8, 10), None);
    assert_eq!(tab_activate_binding_name(10, 10), None);
    assert_eq!(tab_activate_binding_name(0, 0), None);
}

// GH-13073 follow-up: a tab that shares a group with siblings SHOULD still be
// offered "New group with tab" so it can be pulled out into its own new group
// (à la Chrome), and it offers "Remove from group" as well.
#[test]
fn grouped_tab_with_siblings_offers_new_group_and_remove() {
    let gid = TabGroupId::new();
    let (show_new_group, _show_move_to_group, show_remove_from_group) =
        tab_group_menu_entry_flags(Some(gid), &groups(&[gid]), /* is_only_member */ false);

    assert!(
        show_new_group,
        "a grouped tab with siblings should still offer 'New group with tab'"
    );
    assert!(
        show_remove_from_group,
        "a grouped tab should offer 'Remove from group'"
    );
}

// An ungrouped tab always offers "New group with tab" and never offers
// "Remove from group". `is_only_member` is irrelevant when ungrouped.
#[test]
fn ungrouped_tab_offers_new_group_and_hides_remove() {
    let (show_new_group, _show_move_to_group, show_remove_from_group) =
        tab_group_menu_entry_flags(None, &HashMap::new(), /* is_only_member */ false);

    assert!(
        show_new_group,
        "an ungrouped tab should offer 'New group with tab'"
    );
    assert!(
        !show_remove_from_group,
        "an ungrouped tab should not offer 'Remove from group'"
    );
}

// "Move to group" should only appear when a group other than the tab's own
// exists — for both grouped and ungrouped tabs.
#[test]
fn move_to_group_only_shown_when_other_groups_exist() {
    let own = TabGroupId::new();
    let other = TabGroupId::new();

    // Grouped tab whose group is the only one: no other groups to move to.
    let (_n, move_only_own, _r) = tab_group_menu_entry_flags(Some(own), &groups(&[own]), true);
    assert!(!move_only_own);

    // Grouped tab with another group present: offer "Move to group".
    let (_n, move_with_other, _r) =
        tab_group_menu_entry_flags(Some(own), &groups(&[own, other]), true);
    assert!(move_with_other);

    // Ungrouped tab with an existing group: offer "Move to group".
    let (_n, move_ungrouped, _r) = tab_group_menu_entry_flags(None, &groups(&[other]), false);
    assert!(move_ungrouped);
}

#[test]
fn next_tab_color_follows_the_canonical_palette_and_clears_after_the_last_color() {
    assert_eq!(
        next_tab_color(None),
        SelectedTabColor::Color(TAB_COLOR_OPTIONS[0])
    );
    for adjacent_colors in TAB_COLOR_OPTIONS.windows(2) {
        assert_eq!(
            next_tab_color(Some(adjacent_colors[0])),
            SelectedTabColor::Color(adjacent_colors[1])
        );
    }
    let last_color = TAB_COLOR_OPTIONS
        .last()
        .copied()
        .expect("the canonical tab color palette should not be empty");
    assert_eq!(next_tab_color(Some(last_color)), SelectedTabColor::Cleared);
    assert_eq!(
        next_tab_color(SelectedTabColor::Cleared.resolve(None)),
        SelectedTabColor::Color(TAB_COLOR_OPTIONS[0])
    );
    assert_eq!(
        next_tab_color(Some(AnsiColorIdentifier::White)),
        SelectedTabColor::Color(TAB_COLOR_OPTIONS[0])
    );
}

#[test]
fn view_kind_plus_and_file_open_semantics() {
    assert_eq!(ViewKind::default(), ViewKind::Terminal);
    assert_eq!(ViewKind::Terminal.plus_action(), PlusAction::NewTab);
    assert_eq!(ViewKind::Review.plus_action(), PlusAction::NewTab);
    assert_eq!(ViewKind::Editor.plus_action(), PlusAction::NewEditorTab);

    assert_eq!(
        ViewKind::Editor.file_open_route(true),
        FileOpenRoute::ThisTab
    );
    assert_eq!(
        ViewKind::Editor.file_open_route(false),
        FileOpenRoute::ThisTab
    );
    assert_eq!(
        ViewKind::Terminal.file_open_route(true),
        FileOpenRoute::GroupEditor
    );
    assert_eq!(
        ViewKind::Terminal.file_open_route(false),
        FileOpenRoute::Default
    );
    assert_eq!(
        ViewKind::Review.file_open_route(true),
        FileOpenRoute::GroupEditor
    );
    assert_eq!(
        ViewKind::Review.file_open_route(false),
        FileOpenRoute::Default
    );
}

#[test]
fn view_kind_persistence_round_trips_and_defaults_to_terminal() {
    for kind in [ViewKind::Editor, ViewKind::Terminal, ViewKind::Review] {
        assert_eq!(ViewKind::from_persisted(kind.as_persisted()), kind);
    }
    assert_eq!(ViewKind::from_persisted(None), ViewKind::Terminal);
    assert_eq!(ViewKind::from_persisted(Some("bogus")), ViewKind::Terminal);
    assert_eq!(ViewKind::from_name("review"), Some(ViewKind::Review));
    assert_eq!(ViewKind::from_name("nope"), None);
}

#[test]
fn views_are_ordered_editor_terminal_review_and_stable() {
    let members = [
        (4, ViewKind::Terminal),
        (5, ViewKind::Review),
        (6, ViewKind::Editor),
        (7, ViewKind::Terminal),
    ];
    assert_eq!(views_in_order(&members), vec![6, 4, 7, 5]);
}

#[test]
fn focus_view_falls_back_to_tab_number_outside_a_group() {
    assert_eq!(route_focus_view(2, None), ViewKeyRoute::TabNumber(2));

    let members = [(3, ViewKind::Terminal), (4, ViewKind::Editor)];
    assert_eq!(route_focus_view(1, Some(&members)), ViewKeyRoute::Tab(4));
    assert_eq!(route_focus_view(2, Some(&members)), ViewKeyRoute::Tab(3));
    assert_eq!(route_focus_view(3, Some(&members)), ViewKeyRoute::None);
    assert_eq!(route_focus_view(0, Some(&members)), ViewKeyRoute::None);
}

#[test]
fn default_views_close_only_with_their_group() {
    assert!(!is_closable(true, true));
    assert!(is_closable(true, false));
    assert!(is_closable(false, true));
    assert!(is_closable(false, false));
}
