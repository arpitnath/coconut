//! User override of the detected tools, keyed by [`crate::Language::id`].
//!
//! When a language has an entry, its lists replace detection for that language entirely, so an
//! empty list disables formatting or linting for it.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::tool::OutputFormat;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolsSettings {
    pub languages: BTreeMap<String, LanguageTools>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LanguageTools {
    pub formatters: Vec<ToolSpec>,
    pub linters: Vec<ToolSpec>,
}

/// Either the name of a built-in tool, or an arbitrary command. `{file}` in `args` is replaced
/// with the document path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ToolSpec {
    Builtin(String),
    Command {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default = "default_true")]
        stdin: bool,
        #[serde(default)]
        output: OutputFormat,
    },
}

fn default_true() -> bool {
    true
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
