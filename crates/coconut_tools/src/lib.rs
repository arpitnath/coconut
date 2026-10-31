//! Registry of external formatters and linters.
//!
//! The editor asks one question: given a file in a project, which tools format it and which lint
//! it, and how is each one invoked? The answer comes from built-in tools whose presence is
//! detected from the project's own config files, overridden per language by user settings. This
//! crate knows nothing about the editor or about running processes; it describes invocations and
//! parses their output, and the caller executes them.

pub mod detect;
pub mod eslint;
pub mod resolve;
pub mod settings;
pub mod tool;

pub use resolve::{ResolvedTool, ToolSet, resolve};
pub use settings::{LanguageTools, ToolSpec, ToolsSettings};
pub use tool::{Diagnostic, Invocation, Language, OutputFormat, Severity, Tool, ToolKind};
