use super::custom_title;

#[test]
fn custom_title_takes_the_latest_rename() {
    let transcript = [
        r#"{"type":"user","message":{"content":"say custom-title"}}"#,
        r#"{"type":"custom-title","customTitle":"first","sessionId":"s"}"#,
        r#"{"type":"assistant","message":{"content":[]}}"#,
        r#"{"type":"custom-title","customTitle":" auth refactor ","sessionId":"s"}"#,
    ]
    .join("\n");
    assert_eq!(custom_title(&transcript).as_deref(), Some("auth refactor"));
}

#[test]
fn custom_title_is_none_without_a_rename() {
    assert_eq!(custom_title(r#"{"type":"summary","summary":"x"}"#), None);
    assert_eq!(
        custom_title(r#"{"type":"custom-title","customTitle":"  "}"#),
        None
    );
}
