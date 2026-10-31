//! User override of the detected tools, keyed by [`crate::Language::id`].
//!
//! When a language has an entry, its lists replace detection for that language entirely, so an
//! empty list disables formatting or linting for it.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::tool::OutputFormat;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ToolsSettings {
    pub languages: BTreeMap<String, LanguageTools>,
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
