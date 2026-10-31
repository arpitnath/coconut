//! Answers "which tools apply to this file, and how are they invoked?"
use std::path::{Path, PathBuf};

use crate::detect::{detects, find_on_path, resolve_binary};
use crate::settings::{LanguageTools, ToolSpec, ToolsSettings};
use crate::tool::{self, Invocation, Language, OutputFormat, Tool, ToolKind};

/// A tool with its binary located, ready to be turned into an [`Invocation`] per document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTool {
    pub name: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub stdin: bool,
    pub output: OutputFormat,
    pub ok_exit_codes: Vec<i32>,
}

impl ResolvedTool {
    fn from_builtin(tool: &Tool, program: PathBuf) -> Self {
        Self {
            name: tool.name.to_string(),
            program,
            args: tool.args.iter().map(|arg| arg.to_string()).collect(),
            stdin: true,
            output: tool.output,
            ok_exit_codes: tool.ok_exit_codes.to_vec(),
        }
    }

    pub fn invocation(&self, file: &Path, cwd: &Path) -> Invocation {
        let file = file.to_string_lossy();
        Invocation {
            tool_name: self.name.clone(),
            program: self.program.clone(),
            args: self
                .args
                .iter()
                .map(|arg| arg.replace("{file}", &file))
                .collect(),
            cwd: cwd.to_path_buf(),
            stdin: self.stdin,
            output: self.output,
            ok_exit_codes: self.ok_exit_codes.clone(),
        }
    }
}

/// Formatters run in order, each over the previous one's output; linters run independently.
/// `warnings` names tools that were requested but could not be resolved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolSet {
    pub formatters: Vec<ResolvedTool>,
    pub linters: Vec<ResolvedTool>,
    pub warnings: Vec<String>,
}

impl ToolSet {
    pub fn is_empty(&self) -> bool {
        self.formatters.is_empty() && self.linters.is_empty()
    }
}

/// Settings for the file's language win outright; otherwise tools are detected from the project.
pub fn resolve(file: &Path, project_root: &Path, settings: &ToolsSettings) -> ToolSet {
    let Some(language) = Language::from_path(file) else {
        return ToolSet::default();
    };
    match settings.languages.get(language.id()) {
        Some(configured) => from_settings(configured, project_root),
        None => detected(language, project_root),
    }
}

fn detected(language: Language, project_root: &Path) -> ToolSet {
    let mut set = ToolSet::default();
    for tool in tool::builtins() {
        if !tool.languages.contains(&language) || !detects(tool, project_root) {
            continue;
        }
        match resolve_binary(tool, project_root) {
            Some(program) => {
                let resolved = ResolvedTool::from_builtin(tool, program);
                match tool.kind {
                    ToolKind::Formatter => set.formatters.push(resolved),
                    ToolKind::Linter => set.linters.push(resolved),
                }
            }
            None => set.warnings.push(format!(
                "{} is configured in this project but its binary was not found",
                tool.name
            )),
        }
    }
    set
}

fn from_settings(configured: &LanguageTools, project_root: &Path) -> ToolSet {
    let mut set = ToolSet::default();
    for spec in &configured.formatters {
        match from_spec(spec, ToolKind::Formatter, project_root) {
            Ok(resolved) => set.formatters.push(resolved),
            Err(warning) => set.warnings.push(warning),
        }
    }
    for spec in &configured.linters {
        match from_spec(spec, ToolKind::Linter, project_root) {
            Ok(resolved) => set.linters.push(resolved),
            Err(warning) => set.warnings.push(warning),
        }
    }
    set
}

fn from_spec(spec: &ToolSpec, kind: ToolKind, project_root: &Path) -> Result<ResolvedTool, String> {
    match spec {
        ToolSpec::Builtin(name) => {
            let tool = tool::builtin(name, kind)
                .ok_or_else(|| format!("unknown built-in {kind:?}: {name}").to_lowercase())?;
            let program = resolve_binary(tool, project_root)
                .ok_or_else(|| format!("{name}: binary not found in node_modules/.bin or PATH"))?;
            Ok(ResolvedTool::from_builtin(tool, program))
        }
        ToolSpec::Command {
            command,
            args,
            stdin,
            output,
        } => {
            let program = if command.contains(std::path::MAIN_SEPARATOR) {
                PathBuf::from(command)
            } else {
                find_on_path(command).ok_or_else(|| format!("{command}: not found on PATH"))?
            };
            Ok(ResolvedTool {
                name: command.clone(),
                program,
                args: args.clone(),
                stdin: *stdin,
                output: *output,
                ok_exit_codes: vec![0],
            })
        }
    }
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;
