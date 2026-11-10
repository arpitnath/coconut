use super::{Error, parse_diagnostics, parse_fixed_output};
use crate::tool::Severity;

const WITH_MESSAGES: &str = r#"[{
  "filePath": "/repo/a.js",
  "messages": [
    {"ruleId": "no-unused-vars", "severity": 2, "message": "'x' is assigned a value but never used.",
     "line": 1, "column": 7, "endLine": 1, "endColumn": 8},
    {"ruleId": "semi", "severity": 1, "message": "Missing semicolon.",
     "line": 2, "column": 14, "endLine": 3, "endColumn": 1},
    {"ruleId": null, "fatal": true, "severity": 2, "message": "Parsing error: Unexpected token"}
  ],
  "errorCount": 2, "warningCount": 1
}]"#;

#[test]
fn parses_diagnostics_with_severity_and_range() {
    let diagnostics = parse_diagnostics(WITH_MESSAGES).unwrap();
    assert_eq!(diagnostics.len(), 3);

    let unused = &diagnostics[0];
    assert_eq!(unused.source, "eslint");
    assert_eq!(unused.rule.as_deref(), Some("no-unused-vars"));
    assert_eq!(unused.severity, Severity::Error);
    assert_eq!((unused.line, unused.column), (1, 7));
    assert_eq!((unused.end_line, unused.end_column), (Some(1), Some(8)));

    let semi = &diagnostics[1];
    assert_eq!(semi.severity, Severity::Warning);
    assert_eq!((semi.end_line, semi.end_column), (Some(3), Some(1)));

    let fatal = &diagnostics[2];
    assert_eq!(fatal.rule, None);
    assert_eq!(
        (fatal.line, fatal.column),
        (1, 1),
        "positionless errors land on line 1"
    );
    assert_eq!(fatal.end_line, None);
}

#[test]
fn fixed_output_is_present_only_when_changed() {
    let changed = r#"[{"filePath":"/a.js","messages":[],"output":"const x = 1;\n"}]"#;
    assert_eq!(
        parse_fixed_output(changed).unwrap().as_deref(),
        Some("const x = 1;\n")
    );
    let unchanged = r#"[{"filePath":"/a.js","messages":[]}]"#;
    assert_eq!(parse_fixed_output(unchanged).unwrap(), None);
}

#[test]
fn rejects_bad_input() {
    assert!(matches!(parse_diagnostics("not json"), Err(Error::Json(_))));
    assert!(matches!(parse_diagnostics("[]"), Err(Error::NoFiles)));
}
