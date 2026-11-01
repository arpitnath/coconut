//! Overrides of the detected tools, keyed by [`crate::Language::as_str`].
//!
//! When a language has an entry, its lists replace detection for that language entirely, so an
//! empty list disables formatting or linting for it. A project can carry its own override in
//! [`PROJECT_FILE`], which takes precedence over the user's settings.
use std::collections::BTreeMap;
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::tool::OutputFormat;

/// Project-local override, relative to the project root. Its top-level tables are language ids:
///
/// ```toml
/// [typescript]
/// formatters = [{ tool = "eslint-fix", env = { LINT_ALL = "1" } }]
/// linters = ["eslint"]
/// ```
pub const PROJECT_FILE: &str = ".coconut/tools.toml";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ToolsSettings {
    pub languages: BTreeMap<String, LanguageTools>,
}

impl ToolsSettings {
    /// Reads the project-local override under `project_root`. `Ok(None)` when there is none.
    pub fn load_project(project_root: &Path) -> Result<Option<Self>, String> {
        let path = project_root.join(PROJECT_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("{}: {error}", path.display())),
        };
        let languages: BTreeMap<String, LanguageTools> =
            toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Some(Self { languages }))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct LanguageTools {
    pub formatters: Vec<ToolSpec>,
    pub linters: Vec<ToolSpec>,
}

/// A built-in tool by name, a built-in tool with extra environment, or an arbitrary command.
/// `{file}` in `args` is replaced with the document path; `env` is added to the child process.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ToolSpec {
    Name(String),
    Builtin {
        tool: String,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    Command {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default = "default_true")]
        stdin: bool,
        #[serde(default)]
        output: OutputFormat,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
}

fn default_true() -> bool {
    true
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
