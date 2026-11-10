use super::*;

#[test]
fn maps_known_commands_and_lists_the_rest() {
    let import = parse_import(
        r#"[
            // comment
            { "key": "ctrl+shift+p", "command": "workbench.action.showCommands" },
            { "key": "ctrl+k ctrl+s", "command": "workbench.action.openGlobalKeybindings" },
            { "key": "ctrl+x", "command": "editor.action.unknown" }
        ]"#,
    )
    .unwrap();
    assert_eq!(import.applied.len(), 1);
    assert_eq!(import.applied[0].0, "workspace:toggle_command_palette");
    assert_eq!(import.skipped.len(), 2);
}
