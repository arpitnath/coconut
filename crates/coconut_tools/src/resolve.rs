//! Answers "which tools apply to this file, and how are they invoked?"
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::detect::{config_dir, find_on_path, resolve_binary};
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
    pub env: BTreeMap<String, String>,
    /// Directory the tool runs in: where its config was found, since ESLint 9 and Prettier
    /// resolve config from the working directory, not from the file.
    pub cwd: Option<PathBuf>,
}

impl ResolvedTool {
    fn from_builtin(
        tool: &Tool,
        program: PathBuf,
        env: BTreeMap<String, String>,
        cwd: Option<PathBuf>,
    ) -> Self {
        Self {
            cwd,
            name: tool.name.to_string(),
            program,
            args: tool.args.iter().map(|arg| arg.to_string()).collect(),
            stdin: true,
            output: tool.output,
            ok_exit_codes: tool.ok_exit_codes.to_vec(),
            env,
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
            cwd: self.cwd.clone().unwrap_or_else(|| cwd.to_path_buf()),
            stdin: self.stdin,
            output: self.output,
            ok_exit_codes: self.ok_exit_codes.clone(),
            env: self.env.clone(),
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

/// Precedence per language: the project's `.coconut/tools.toml`, then `user_settings`, then
/// detection from the project's config files. Binaries not in `node_modules/.bin` are searched for
/// in `path`, a PATH-style list.
pub fn resolve(
    file: &Path,
    project_root: &Path,
    user_settings: &ToolsSettings,
    path: &str,
) -> ToolSet {
    let Some(language) = Language::from_path(file) else {
        return ToolSet::default();
    };
    let file_dir = file_dir(file, project_root);

    let mut warnings = Vec::new();
    let project_settings = match ToolsSettings::load_project(project_root) {
        Ok(settings) => settings,
        Err(warning) => {
            warnings.push(warning);
            None
        }
    };

    let configured = project_settings
        .as_ref()
        .and_then(|settings| settings.languages.get(language.as_str()))
        .or_else(|| user_settings.languages.get(language.as_str()));

    let mut set = match configured {
        Some(configured) => from_settings(configured, &file_dir, project_root, path),
        None => detected(language, &file_dir, project_root, path),
    };
    warnings.append(&mut set.warnings);
    set.warnings = warnings;
    set
}

/// The directory to start config and binary lookups from; relative files are taken as relative to
/// the project root.
fn file_dir(file: &Path, project_root: &Path) -> PathBuf {
    let absolute = if file.is_absolute() {
        file.to_path_buf()
    } else {
        project_root.join(file)
    };
    absolute
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| project_root.to_path_buf())
}

fn detected(language: Language, file_dir: &Path, project_root: &Path, path: &str) -> ToolSet {
    let mut set = ToolSet::default();
    for tool in tool::builtins() {
        if !tool.languages.contains(&language) {
            continue;
        }
        let Some(config_dir) = config_dir(tool, file_dir, project_root) else {
            continue;
        };
        match resolve_binary(tool, &config_dir, project_root, path) {
            Some(program) => {
                let resolved =
                    ResolvedTool::from_builtin(tool, program, BTreeMap::new(), Some(config_dir));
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

fn from_settings(
    configured: &LanguageTools,
    file_dir: &Path,
    project_root: &Path,
    path: &str,
) -> ToolSet {
    let mut set = ToolSet::default();
    for spec in &configured.formatters {
        match from_spec(spec, ToolKind::Formatter, file_dir, project_root, path) {
            Ok(resolved) => set.formatters.push(resolved),
            Err(warning) => set.warnings.push(warning),
        }
    }
    for spec in &configured.linters {
        match from_spec(spec, ToolKind::Linter, file_dir, project_root, path) {
            Ok(resolved) => set.linters.push(resolved),
            Err(warning) => set.warnings.push(warning),
        }
    }
    set
}

fn from_spec(
    spec: &ToolSpec,
    kind: ToolKind,
    file_dir: &Path,
    project_root: &Path,
    path: &str,
) -> Result<ResolvedTool, String> {
    match spec {
        ToolSpec::Name(name) => {
            builtin_with_env(name, kind, file_dir, project_root, path, BTreeMap::new())
        }
        ToolSpec::Builtin { tool, env } => {
            builtin_with_env(tool, kind, file_dir, project_root, path, env.clone())
        }
        ToolSpec::Command {
            command,
            args,
            stdin,
            output,
            env,
        } => {
            let program = if command.contains(std::path::MAIN_SEPARATOR) {
                PathBuf::from(command)
            } else {
                find_on_path(command, path)
                    .ok_or_else(|| format!("{command}: not found on PATH"))?
            };
            Ok(ResolvedTool {
                name: command.clone(),
                program,
                args: args.clone(),
                stdin: *stdin,
                output: *output,
                ok_exit_codes: vec![0],
                env: env.clone(),
                cwd: None,
            })
        }
    }
}

fn builtin_with_env(
    name: &str,
    kind: ToolKind,
    file_dir: &Path,
    project_root: &Path,
    path: &str,
    env: BTreeMap<String, String>,
) -> Result<ResolvedTool, String> {
    let kind_label = match kind {
        ToolKind::Formatter => "formatter",
        ToolKind::Linter => "linter",
    };
    let tool = tool::builtin(name, kind)
        .ok_or_else(|| format!("unknown built-in {kind_label}: {name}"))?;
    let program = resolve_binary(tool, file_dir, project_root, path)
        .ok_or_else(|| format!("{name}: binary not found in node_modules/.bin or PATH"))?;
    let cwd = config_dir(tool, file_dir, project_root);
    Ok(ResolvedTool::from_builtin(tool, program, env, cwd))
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;
