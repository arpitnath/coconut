//! Parses ESLint's `--format json` output.
use serde::Deserialize;

use crate::tool::{Diagnostic, Severity};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("eslint output is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("eslint reported no files")]
    NoFiles,
}

#[derive(Deserialize)]
struct FileResult {
    #[serde(default)]
    messages: Vec<Message>,
    /// Present only when `--fix` or `--fix-dry-run` changed the text.
    output: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(rename = "ruleId")]
    rule_id: Option<String>,
    severity: u8,
    message: String,
    line: Option<u32>,
    column: Option<u32>,
    #[serde(rename = "endLine")]
    end_line: Option<u32>,
    #[serde(rename = "endColumn")]
    end_column: Option<u32>,
}

/// The fixed document from a `--fix-dry-run` run, or `None` when ESLint changed nothing.
pub fn parse_fixed_output(json: &str) -> Result<Option<String>, Error> {
    let file = first_file(json)?;
    Ok(file.output)
}

pub fn parse_diagnostics(json: &str) -> Result<Vec<Diagnostic>, Error> {
    let file = first_file(json)?;
    Ok(file
        .messages
        .into_iter()
        .map(|message| Diagnostic {
            source: "eslint".to_string(),
            rule: message.rule_id,
            message: message.message,
            severity: if message.severity >= 2 {
                Severity::Error
            } else {
                Severity::Warning
            },
            // Parse errors carry no position; ESLint means "the whole file".
            line: message.line.unwrap_or(1),
            column: message.column.unwrap_or(1),
            end_line: message.end_line,
            end_column: message.end_column,
        })
        .collect())
}

/// Stdin runs report exactly one file.
fn first_file(json: &str) -> Result<FileResult, Error> {
    let mut files: Vec<FileResult> = serde_json::from_str(json)?;
    if files.is_empty() {
        return Err(Error::NoFiles);
    }
    Ok(files.swap_remove(0))
}

#[cfg(test)]
#[path = "eslint_tests.rs"]
mod tests;
