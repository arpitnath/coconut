use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Languages the registry knows how to route. Settings refer to them by [`Language::id`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    JavaScript,
    JavaScriptReact,
    TypeScript,
    TypeScriptReact,
    Json,
    Css,
    Markdown,
    Yaml,
}

impl Language {
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        match extension {
            "js" | "mjs" | "cjs" => Some(Self::JavaScript),
            "jsx" => Some(Self::JavaScriptReact),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::TypeScriptReact),
            "json" => Some(Self::Json),
            "css" => Some(Self::Css),
            "md" | "markdown" => Some(Self::Markdown),
            "yml" | "yaml" => Some(Self::Yaml),
            _ => None,
        }
    }

    /// Stable key used in settings.
    pub fn id(self) -> &'static str {
        match self {
            Self::JavaScript => "javascript",
            Self::JavaScriptReact => "javascriptreact",
            Self::TypeScript => "typescript",
            Self::TypeScriptReact => "typescriptreact",
            Self::Json => "json",
            Self::Css => "css",
            Self::Markdown => "markdown",
            Self::Yaml => "yaml",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolKind {
    Formatter,
    Linter,
}

/// How a tool reports its result on stdout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    /// Stdout is the whole formatted document.
    #[default]
    Text,
    /// ESLint's `--format json`: the fixed document in `output`, lint messages as diagnostics.
    EslintJson,
}

/// A built-in external tool. The document is always piped on stdin; `{file}` in `args` is
/// replaced with the document path so the tool can apply path-based configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub name: &'static str,
    pub kind: ToolKind,
    pub languages: &'static [Language],
    pub binary: &'static str,
    /// When set, the binary is looked up in the project's `node_modules/.bin` before PATH.
    pub node_package: Option<&'static str>,
    pub args: &'static [&'static str],
    pub output: OutputFormat,
    /// Exit codes that still carry a usable result; ESLint exits 1 when it merely found problems.
    pub ok_exit_codes: &'static [i32],
    /// Files in the project root whose presence means the project uses this tool. An entry of
    /// the form `package.json:key` means that key is present in `package.json`.
    pub config_markers: &'static [&'static str],
}

const JS_FAMILY: &[Language] = &[
    Language::JavaScript,
    Language::JavaScriptReact,
    Language::TypeScript,
    Language::TypeScriptReact,
];

const PRETTIER_LANGUAGES: &[Language] = &[
    Language::JavaScript,
    Language::JavaScriptReact,
    Language::TypeScript,
    Language::TypeScriptReact,
    Language::Json,
    Language::Css,
    Language::Markdown,
    Language::Yaml,
];

const PRETTIER_MARKERS: &[&str] = &[
    ".prettierrc",
    ".prettierrc.json",
    ".prettierrc.yaml",
    ".prettierrc.yml",
    ".prettierrc.toml",
    ".prettierrc.js",
    ".prettierrc.cjs",
    ".prettierrc.mjs",
    "prettier.config.js",
    "prettier.config.cjs",
    "prettier.config.mjs",
    "package.json:prettier",
];

const ESLINT_MARKERS: &[&str] = &[
    "eslint.config.js",
    "eslint.config.mjs",
    "eslint.config.cjs",
    "eslint.config.ts",
    "eslint.config.mts",
    "eslint.config.cts",
    ".eslintrc",
    ".eslintrc.js",
    ".eslintrc.cjs",
    ".eslintrc.json",
    ".eslintrc.yaml",
    ".eslintrc.yml",
    "package.json:eslintConfig",
];

pub const PRETTIER: Tool = Tool {
    name: "prettier",
    kind: ToolKind::Formatter,
    languages: PRETTIER_LANGUAGES,
    binary: "prettier",
    node_package: Some("prettier"),
    args: &["--stdin-filepath", "{file}"],
    output: OutputFormat::Text,
    ok_exit_codes: &[0],
    config_markers: PRETTIER_MARKERS,
};

pub const ESLINT_LINT: Tool = Tool {
    name: "eslint",
    kind: ToolKind::Linter,
    languages: JS_FAMILY,
    binary: "eslint",
    node_package: Some("eslint"),
    args: &["--format", "json", "--stdin", "--stdin-filename", "{file}"],
    output: OutputFormat::EslintJson,
    ok_exit_codes: &[0, 1],
    config_markers: ESLINT_MARKERS,
};

pub const ESLINT_FIX: Tool = Tool {
    name: "eslint-fix",
    kind: ToolKind::Formatter,
    languages: JS_FAMILY,
    binary: "eslint",
    node_package: Some("eslint"),
    args: &[
        "--fix-dry-run",
        "--format",
        "json",
        "--stdin",
        "--stdin-filename",
        "{file}",
    ],
    output: OutputFormat::EslintJson,
    ok_exit_codes: &[0, 1],
    config_markers: ESLINT_MARKERS,
};

pub fn builtins() -> &'static [Tool] {
    &[PRETTIER, ESLINT_FIX, ESLINT_LINT]
}

pub fn builtin(name: &str, kind: ToolKind) -> Option<&'static Tool> {
    builtins()
        .iter()
        .find(|tool| tool.name == name && tool.kind == kind)
}

/// A concrete command line for one tool on one document. The caller spawns `program` with `args`
/// in `cwd`, pipes the document on stdin when `stdin` is set, and reads stdout per `output`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    pub tool_name: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub stdin: bool,
    pub output: OutputFormat,
    pub ok_exit_codes: Vec<i32>,
    /// Extra environment for the child process, on top of the app's own.
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// A linter finding. Positions are 1-based, as linters report them; `end_*` is exclusive and
/// absent when the tool gave only a start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub source: String,
    pub rule: Option<String>,
    pub message: String,
    pub severity: Severity,
    pub line: u32,
    pub column: u32,
    pub end_line: Option<u32>,
    pub end_column: Option<u32>,
}

#[cfg(test)]
#[path = "tool_tests.rs"]
mod tests;
