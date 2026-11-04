use std::path::PathBuf;

use coconut_tools::{Invocation, OutputFormat};

use super::{FormatOutcome, edits_between, run_formatters};

fn apply(old: &str, edits: &[(String, std::ops::Range<usize>)]) -> String {
    let mut chars: Vec<char> = old.chars().collect();
    for (text, range) in edits {
        chars.splice(range.clone(), text.chars());
    }
    chars.into_iter().collect()
}

#[test]
fn edits_reproduce_the_new_text() {
    let cases = [
        ("a\nb\nc\n", "a\nB\nc\n"),
        ("a\nb\n", "a\nb\nc\n"),
        ("a\nb\nc\n", "a\nc\n"),
        ("", "x\n"),
        ("x\n", ""),
        ("héllo\nwörld\n", "héllo\nwörld!\n"),
        ("one\ntwo\nthree\nfour\n", "zero\none\nthree\nfour\nfive\n"),
        ("no newline", "no newline\n"),
    ];
    for (old, new) in cases {
        let edits = edits_between(old, new);
        assert_eq!(apply(old, &edits), new, "old={old:?} new={new:?}");
    }
}

#[test]
fn windows_line_endings_are_compared_as_the_buffer_stores_them() {
    let edits = edits_between("a\r\nb\r\nc\r\n", "a\r\nB\r\nc\r\n");
    assert_eq!(edits, vec![("B\n".to_string(), 2..4)]);
    assert_eq!(apply("a\nb\nc\n", &edits), "a\nB\nc\n");
}

#[test]
fn identical_text_yields_no_edits() {
    assert!(edits_between("a\nb\n", "a\nb\n").is_empty());
}

#[test]
fn edits_are_ordered_last_to_first() {
    let edits = edits_between("a\nb\nc\nd\n", "A\nb\nC\nd\n");
    assert_eq!(edits.len(), 2);
    assert!(edits[0].1.start > edits[1].1.start);
}

fn shell(script: &str, output: OutputFormat, ok_exit_codes: &[i32]) -> Invocation {
    Invocation {
        tool_name: script.to_string(),
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".to_string(), script.to_string()],
        cwd: std::env::temp_dir(),
        stdin: true,
        output,
        ok_exit_codes: ok_exit_codes.to_vec(),
        env: Default::default(),
    }
}

#[test]
fn formatters_chain_and_report_which_changed_text() {
    let outcome = futures::executor::block_on(run_formatters(
        vec![
            shell("cat", OutputFormat::Text, &[0]),
            shell("tr a-z A-Z", OutputFormat::Text, &[0]),
        ],
        "hello\n".to_string(),
    ));
    assert_eq!(
        outcome,
        FormatOutcome::Formatted {
            text: "HELLO\n".to_string(),
            tools: vec!["tr a-z A-Z".to_string()],
        }
    );
}

#[test]
fn unchanged_output_is_reported_as_unchanged() {
    let outcome = futures::executor::block_on(run_formatters(
        vec![shell("cat", OutputFormat::Text, &[0])],
        "same\n".to_string(),
    ));
    assert_eq!(outcome, FormatOutcome::Unchanged);
}

#[test]
fn unexpected_exit_code_fails_with_stderr() {
    let outcome = futures::executor::block_on(run_formatters(
        vec![shell("echo boom >&2; exit 3", OutputFormat::Text, &[0])],
        "x\n".to_string(),
    ));
    match outcome {
        FormatOutcome::Failed { message, .. } => {
            assert!(message.contains("status 3"), "{message}");
            assert!(message.contains("boom"), "{message}");
        }
        other => panic!("expected failure, got {other:?}"),
    }
}

#[test]
fn accepted_nonzero_exit_code_is_not_a_failure() {
    let outcome = futures::executor::block_on(run_formatters(
        vec![shell("cat; exit 1", OutputFormat::Text, &[0, 1])],
        "x\n".to_string(),
    ));
    assert_eq!(outcome, FormatOutcome::Unchanged);
}

#[test]
fn eslint_json_without_output_means_no_change() {
    let outcome = futures::executor::block_on(run_formatters(
        vec![shell(
            r#"echo '[{"filePath":"a.js","messages":[]}]'"#,
            OutputFormat::EslintJson,
            &[0],
        )],
        "x\n".to_string(),
    ));
    assert_eq!(outcome, FormatOutcome::Unchanged);
}
