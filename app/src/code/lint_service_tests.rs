use std::path::PathBuf;

use coconut_tools::{Diagnostic, Invocation, OutputFormat, Severity};
use lsp::types::Location;

use super::{message_of, range_of, run_linters, severity_of};

fn finding(line: u32, column: u32, end: Option<(u32, u32)>) -> Diagnostic {
    Diagnostic {
        source: "eslint".to_string(),
        rule: Some("semi".to_string()),
        message: "Missing semicolon.".to_string(),
        severity: Severity::Warning,
        line,
        column,
        end_line: end.map(|(line, _)| line),
        end_column: end.map(|(_, column)| column),
    }
}

#[test]
fn range_converts_one_based_to_zero_based() {
    let (start, end) = range_of(&finding(3, 7, Some((3, 12))));
    assert_eq!(start, Location { line: 2, column: 6 });
    assert_eq!(
        end,
        Location {
            line: 2,
            column: 11
        }
    );
}

#[test]
fn range_without_end_spans_one_character() {
    let (start, end) = range_of(&finding(1, 1, None));
    assert_eq!(start, Location { line: 0, column: 0 });
    assert_eq!(end, Location { line: 0, column: 1 });
}

#[test]
fn message_names_tool_and_rule() {
    assert_eq!(
        message_of(&finding(1, 1, None)),
        "Missing semicolon. (eslint/semi)"
    );
    let mut fatal = finding(1, 1, None);
    fatal.rule = None;
    fatal.message = "Parsing error".to_string();
    assert_eq!(message_of(&fatal), "Parsing error (eslint)");
}

#[test]
fn severity_maps_to_lsp() {
    let mut error = finding(1, 1, None);
    error.severity = Severity::Error;
    assert_eq!(severity_of(&error), lsp_types::DiagnosticSeverity::ERROR);
    assert_eq!(
        severity_of(&finding(1, 1, None)),
        lsp_types::DiagnosticSeverity::WARNING
    );
}

fn shell(script: &str, output: OutputFormat) -> Invocation {
    Invocation {
        tool_name: "fake-linter".to_string(),
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".to_string(), script.to_string()],
        cwd: std::env::temp_dir(),
        stdin: true,
        output,
        ok_exit_codes: vec![0, 1],
        env: Default::default(),
    }
}

#[test]
fn linters_run_independently_and_failures_do_not_hide_findings() {
    let json = r#"[{"filePath":"a.js","messages":[{"ruleId":"semi","severity":1,"message":"m","line":1,"column":1}]}]"#;
    let outcome = futures::executor::block_on(run_linters(
        vec![
            shell(
                &format!("cat >/dev/null; echo '{json}'"),
                OutputFormat::EslintJson,
            ),
            shell("exit 7", OutputFormat::EslintJson),
            shell("cat", OutputFormat::Text),
        ],
        "x\n".to_string(),
    ));
    assert_eq!(outcome.diagnostics.len(), 1);
    assert_eq!(outcome.diagnostics[0].rule.as_deref(), Some("semi"));
    assert_eq!(outcome.failures.len(), 2);
    assert!(
        outcome.failures[0].contains("status 7"),
        "{:?}",
        outcome.failures
    );
    assert!(
        outcome.failures[1].contains("not a diagnostics format"),
        "{:?}",
        outcome.failures
    );
}
