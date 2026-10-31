//! Runs a project's linters over a document and shapes their findings for the editor's
//! diagnostics. Resolution comes from [`coconut_tools`]; the child-process plumbing is shared with
//! [`super::format_service`].
use coconut_tools::{Diagnostic, Invocation, OutputFormat, Severity};
use lsp::types::Location;

use super::format_service::run_tool;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct LintOutcome {
    pub diagnostics: Vec<Diagnostic>,
    /// One message per linter that could not run or whose output could not be read.
    pub failures: Vec<String>,
}

/// Runs each linter independently over `text`; one failing linter does not hide the others.
pub async fn run_linters(invocations: Vec<Invocation>, text: String) -> LintOutcome {
    let mut outcome = LintOutcome::default();
    for invocation in invocations {
        let parsed = match invocation.output {
            OutputFormat::EslintJson => run_tool(&invocation, &text).await.and_then(|stdout| {
                coconut_tools::eslint::parse_diagnostics(&stdout).map_err(|error| error.to_string())
            }),
            OutputFormat::Text => Err("text output is not a diagnostics format".to_string()),
        };
        match parsed {
            Ok(diagnostics) => outcome.diagnostics.extend(diagnostics),
            Err(message) => outcome
                .failures
                .push(format!("{}: {message}", invocation.tool_name)),
        }
    }
    outcome
}

/// 0-based editor positions for a 1-based linter finding. A finding without an end spans one
/// character.
pub fn range_of(diagnostic: &Diagnostic) -> (Location, Location) {
    let start = Location {
        line: diagnostic.line.saturating_sub(1) as usize,
        column: diagnostic.column.saturating_sub(1) as usize,
    };
    let end = match (diagnostic.end_line, diagnostic.end_column) {
        (Some(line), Some(column)) => Location {
            line: line.saturating_sub(1) as usize,
            column: column.saturating_sub(1) as usize,
        },
        _ => Location {
            line: start.line,
            column: start.column + 1,
        },
    };
    (start, end)
}

pub fn severity_of(diagnostic: &Diagnostic) -> lsp_types::DiagnosticSeverity {
    match diagnostic.severity {
        Severity::Error => lsp_types::DiagnosticSeverity::ERROR,
        Severity::Warning => lsp_types::DiagnosticSeverity::WARNING,
        Severity::Info => lsp_types::DiagnosticSeverity::INFORMATION,
    }
}

/// The message as shown on hover, with the tool and rule so the reader knows where it came from.
pub fn message_of(diagnostic: &Diagnostic) -> String {
    match &diagnostic.rule {
        Some(rule) => format!("{} ({}/{rule})", diagnostic.message, diagnostic.source),
        None => format!("{} ({})", diagnostic.message, diagnostic.source),
    }
}

#[cfg(test)]
#[path = "lint_service_tests.rs"]
mod tests;
