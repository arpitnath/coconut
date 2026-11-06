use warpui::keymap::Keystroke;

/// VS Code command ids and the Coconut binding each one maps to.
const COMMANDS: &[(&str, &str)] = &[
    ("workbench.action.showCommands", "workspace:toggle_command_palette"),
    ("workbench.action.quickOpen", "workspace:toggle_files_palette"),
    ("workbench.action.gotoSymbol", "workspace:toggle_symbols_palette"),
    ("workbench.action.closeActiveEditor", "workspace:close_active_tab"),
    ("workbench.action.closeAllEditors", "code_view:close_all_tabs"),
    ("workbench.action.closeWindow", "workspace:close_window"),
    ("workbench.action.nextEditor", "workspace:activate_next_tab"),
    ("workbench.action.previousEditor", "workspace:activate_prev_tab"),
    ("workbench.action.toggleSidebarVisibility", "workspace:toggle_left_panel"),
    ("workbench.action.openSettings", "workspace:show_settings"),
    (
        "workbench.action.openGlobalKeybindings",
        "workspace:show_settings_keyboard_shortcuts_page",
    ),
    ("workbench.action.selectTheme", "workspace:show_theme_chooser"),
    ("workbench.action.zoomIn", "workspace:increase_zoom"),
    ("workbench.action.zoomOut", "workspace:decrease_zoom"),
    ("workbench.action.zoomReset", "workspace:reset_zoom"),
    ("workbench.action.splitEditorRight", "pane_group:add_right"),
    ("workbench.action.splitEditorDown", "pane_group:add_down"),
    ("workbench.action.focusNextGroup", "pane_group:navigate_next"),
    ("workbench.action.focusPreviousGroup", "pane_group:navigate_prev"),
    ("workbench.action.files.saveAs", "code_view:save_as"),
    ("workbench.action.terminal.new", "workspace:new_tab"),
];

/// Bindings the "VS Code" base keymap rebinds, with VS Code's default keystrokes.
pub const BASE_KEYMAP: &[(&str, &str)] = &[
    ("workspace:toggle_command_palette", "cmdorctrl-shift-P"),
    ("workspace:toggle_files_palette", "cmdorctrl-p"),
    ("workspace:toggle_symbols_palette", "cmdorctrl-shift-O"),
    ("workspace:close_active_tab", "cmdorctrl-w"),
    ("workspace:toggle_left_panel", "cmdorctrl-b"),
    ("workspace:show_settings", "cmdorctrl-,"),
    ("workspace:increase_zoom", "cmdorctrl-="),
    ("workspace:decrease_zoom", "cmdorctrl--"),
    ("workspace:reset_zoom", "cmdorctrl-0"),
];

#[derive(Debug, Default, PartialEq)]
pub struct Import {
    pub applied: Vec<(String, Keystroke)>,
    pub skipped: Vec<String>,
}

fn strip_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut previous = ' ';
                for next in chars.by_ref() {
                    if previous == '*' && next == '/' {
                        break;
                    }
                    previous = next;
                }
            }
            _ => out.push(c),
        }
    }
    out
}

fn to_keystroke(key: &str) -> Option<Keystroke> {
    if key.contains(' ') || key.ends_with("++") {
        return None;
    }
    let (modifiers, last) = match key.rsplit_once('+') {
        Some((modifiers, last)) => (modifiers, last),
        None => ("", key),
    };
    let mut parts: Vec<String> = modifiers
        .split('+')
        .filter(|part| !part.is_empty())
        .map(|part| match part.to_lowercase().as_str() {
            "win" | "meta" | "super" => "cmd".to_string(),
            other => other.to_string(),
        })
        .collect();
    // The keymap expects shift + letter spelled as the uppercase letter.
    let shifted = parts.iter().any(|part| part == "shift");
    let last = if shifted && last.chars().count() == 1 && last.chars().all(char::is_alphabetic) {
        last.to_uppercase()
    } else {
        last.to_lowercase()
    };
    parts.push(last);
    Keystroke::parse(parts.join("-")).ok()
}

/// Maps the commands of a VS Code `keybindings.json` that Coconut knows; the rest are listed in
/// `skipped`.
pub fn parse_import(source: &str) -> Result<Import, String> {
    let value: serde_json::Value =
        serde_json::from_str(&strip_comments(source)).map_err(|err| err.to_string())?;
    let entries = value.as_array().ok_or("expected a JSON array")?;
    let mut import = Import::default();
    for entry in entries {
        let (Some(key), Some(command)) = (entry["key"].as_str(), entry["command"].as_str()) else {
            continue;
        };
        let Some((_, name)) = COMMANDS.iter().find(|(id, _)| *id == command) else {
            import.skipped.push(format!("{key}: {command} (no matching command)"));
            continue;
        };
        match to_keystroke(key) {
            Some(keystroke) => import.applied.push((name.to_string(), keystroke)),
            None => import.skipped.push(format!("{key}: {command} (unsupported key)")),
        }
    }
    Ok(import)
}

#[cfg(test)]
#[path = "vscode_keymap_tests.rs"]
mod tests;
