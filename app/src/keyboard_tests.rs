use anyhow::{Ok, Result};
use vec1::vec1;
use warpui::keymap::Keystroke;

use crate::keyboard::{
    PersistedEntry, PersistedTrigger, REMOVED_KEYBINDING_SERIALIZATION, UserDefinedKeybinding,
    unescape_bytes,
};

#[test]
fn test_short_user_defined_keybinding_to_persisted_trigger() {
    let keystroke = Keystroke::parse("ctrl-p").unwrap();
    let keybinding = UserDefinedKeybinding::Keystrokes(vec1![keystroke]);
    let persisted_trigger: PersistedTrigger = keybinding.into();

    assert_eq!(persisted_trigger, PersistedTrigger("ctrl-p".to_string()));
}

#[test]
fn test_long_user_defined_keybinding_to_persisted_trigger() {
    let keystroke = Keystroke::parse("ctrl-p").unwrap();
    let other_keystroke = Keystroke::parse("1").unwrap();

    let keybinding = UserDefinedKeybinding::Keystrokes(vec1![keystroke, other_keystroke]);
    let persisted_trigger: PersistedTrigger = keybinding.into();

    assert_eq!(persisted_trigger, PersistedTrigger("ctrl-p 1".to_string()));
}

#[test]
fn test_short_persisted_trigger_to_user_defined_keybinding() -> Result<()> {
    let persisted_trigger = PersistedTrigger("ctrl-x".to_string());
    let keybinding = UserDefinedKeybinding::try_from(persisted_trigger)?;

    let correct_keybinding =
        UserDefinedKeybinding::Keystrokes(vec1![Keystroke::parse("ctrl-x").unwrap()]);

    assert_eq!(keybinding, correct_keybinding);
    Ok(())
}

#[test]
fn test_long_persisted_trigger_to_user_defined_keybinding() -> Result<()> {
    let persisted_trigger = PersistedTrigger("ctrl-x 8".to_string());
    let keybinding = UserDefinedKeybinding::try_from(persisted_trigger)?;

    let correct_keybinding = UserDefinedKeybinding::Keystrokes(vec1![
        Keystroke::parse("ctrl-x").unwrap(),
        Keystroke::parse("8").unwrap()
    ]);

    assert_eq!(keybinding, correct_keybinding);
    Ok(())
}

#[test]
fn test_persisted_trigger_to_removed_user_keybinding() -> Result<()> {
    let persisted_trigger = PersistedTrigger(REMOVED_KEYBINDING_SERIALIZATION.to_string());
    let keybinding = UserDefinedKeybinding::try_from(persisted_trigger)?;

    assert_eq!(keybinding, UserDefinedKeybinding::Removed);
    Ok(())
}

#[test]
fn test_removed_user_keybinding_to_persisted_trigger() {
    let keybinding = UserDefinedKeybinding::Removed;
    let persisted_trigger: PersistedTrigger = keybinding.into();

    assert_eq!(
        persisted_trigger,
        PersistedTrigger(REMOVED_KEYBINDING_SERIALIZATION.to_string())
    );
}

#[test]
fn test_unparsable_persisted_trigger() {
    let persisted_trigger = PersistedTrigger("".to_string());
    let keybinding = UserDefinedKeybinding::try_from(persisted_trigger);

    assert!(keybinding.is_err());
}

#[test]
fn unescapes_send_bytes() {
    assert_eq!(unescape_bytes(r"\e[13;2u"), b"\x1b[13;2u");
    assert_eq!(unescape_bytes(r"\x1b[A\r\n\t\\"), b"\x1b[A\r\n\t\\");
    assert_eq!(unescape_bytes("\x1b[Z"), b"\x1b[Z");
    assert_eq!(unescape_bytes(r"\xZ \q é"), "\\xZ \\q é".as_bytes());
}

#[test]
fn reads_triggers_and_send_bindings_from_one_file() {
    let source = r#"
"editor:delete_all_left": cmd-shift-A
"agent:shift_enter":
  keys: shift-enter
  send_bytes: \e[13;2u
"agent:hello":
  keys: ctrl-alt-h
  send_text: "hi\n"
"#;
    let map: std::collections::HashMap<String, PersistedEntry> =
        serde_yaml::from_str(source).unwrap();
    assert_eq!(
        map["editor:delete_all_left"],
        PersistedEntry::Trigger(PersistedTrigger("cmd-shift-A".to_string()))
    );
    let PersistedEntry::Send(send) = &map["agent:shift_enter"] else {
        panic!("expected a send binding");
    };
    assert_eq!(send.keys, "shift-enter");
    assert_eq!(send.bytes().unwrap(), b"\x1b[13;2u");
    let PersistedEntry::Send(hello) = &map["agent:hello"] else {
        panic!("expected a send binding");
    };
    assert_eq!(hello.bytes().unwrap(), b"hi\n");
}
