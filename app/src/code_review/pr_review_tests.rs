use super::parse_reference;

#[test]
fn references_parse_a_line_or_a_range() {
    assert_eq!(
        parse_reference("@src/app.ts:55 why this padding?"),
        Some((
            "src/app.ts".to_string(),
            (55, 55),
            "why this padding?".to_string()
        ))
    );
    assert_eq!(
        parse_reference("  @./a/b.rs:10-12   is this needed "),
        Some(("a/b.rs".to_string(), (10, 12), "is this needed".to_string()))
    );
}

#[test]
fn references_without_a_place_or_a_body_are_rejected() {
    assert_eq!(parse_reference("src/app.ts:55 no at"), None);
    assert_eq!(parse_reference("@src/app.ts why"), None);
    assert_eq!(parse_reference("@src/app.ts:55"), None);
    assert_eq!(parse_reference("@src/app.ts:0 zero"), None);
    assert_eq!(parse_reference("@src/app.ts:12-10 backwards"), None);
}
