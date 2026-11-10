//! The one table from file extension to language. Every subsystem that needs to know what a
//! file is (the LSP client, the formatter and linter registry, syntax highlighting) reads it
//! here, so adding a language or an extension is one entry.
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageId {
    Rust,
    Go,
    Python,
    TypeScript,
    TypeScriptReact,
    JavaScript,
    JavaScriptReact,
    C,
    Cpp,
    Json,
    Css,
    Markdown,
    Yaml,
    Html,
    Shell,
    Lua,
}

impl LanguageId {
    pub fn from_path(path: &Path) -> Option<Self> {
        Self::from_extension(path.extension()?.to_str()?)
    }

    pub fn from_extension(extension: &str) -> Option<Self> {
        Some(match extension {
            "rs" => Self::Rust,
            "go" => Self::Go,
            "py" | "py3" | "pyw" | "pyi" => Self::Python,
            "ts" | "cts" | "mts" => Self::TypeScript,
            "tsx" => Self::TypeScriptReact,
            "js" | "mjs" | "cjs" => Self::JavaScript,
            "jsx" => Self::JavaScriptReact,
            "c" => Self::C,
            // `.h` is ambiguous; clangd defaults it to C++ and reads compile_commands.json for
            // the truth, so the language id sent for it does not matter.
            "cc" | "cpp" | "cxx" | "C" | "h" | "H" | "hh" | "hpp" | "hxx" | "h++" => Self::Cpp,
            "json" => Self::Json,
            "css" => Self::Css,
            "md" | "markdown" => Self::Markdown,
            "yml" | "yaml" => Self::Yaml,
            "html" | "htm" => Self::Html,
            "sh" | "bash" | "zsh" => Self::Shell,
            "lua" => Self::Lua,
            _ => return None,
        })
    }

    /// The LSP `languageId`, also the key used in settings.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Go => "go",
            Self::Python => "python",
            Self::TypeScript => "typescript",
            Self::TypeScriptReact => "typescriptreact",
            Self::JavaScript => "javascript",
            Self::JavaScriptReact => "javascriptreact",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::Json => "json",
            Self::Css => "css",
            Self::Markdown => "markdown",
            Self::Yaml => "yaml",
            Self::Html => "html",
            Self::Shell => "shellscript",
            Self::Lua => "lua",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|language| language.as_str() == id)
    }

    /// A human-readable name; JSX and TSX read as their base language.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Go => "Go",
            Self::Python => "Python",
            Self::TypeScript | Self::TypeScriptReact => "TypeScript",
            Self::JavaScript | Self::JavaScriptReact => "JavaScript",
            Self::C => "C",
            Self::Cpp => "C++",
            Self::Json => "JSON",
            Self::Css => "CSS",
            Self::Markdown => "Markdown",
            Self::Yaml => "YAML",
            Self::Html => "HTML",
            Self::Shell => "Shell",
            Self::Lua => "Lua",
        }
    }

    /// The name the syntax-highlighting grammar registry uses, where it differs from the LSP id.
    pub fn grammar_name(self) -> &'static str {
        match self {
            Self::Go => "golang",
            Self::TypeScriptReact => "tsx",
            Self::JavaScriptReact => "jsx",
            Self::Shell => "shell",
            other => other.as_str(),
        }
    }

    pub const ALL: [Self; 16] = [
        Self::Rust,
        Self::Go,
        Self::Python,
        Self::TypeScript,
        Self::TypeScriptReact,
        Self::JavaScript,
        Self::JavaScriptReact,
        Self::C,
        Self::Cpp,
        Self::Json,
        Self::Css,
        Self::Markdown,
        Self::Yaml,
        Self::Html,
        Self::Shell,
        Self::Lua,
    ];
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
