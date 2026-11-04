//! Runs a project's external formatters over a document and turns the result into editor edits.
//!
//! Resolution comes from [`coconut_tools`]; this module adds the parts that need the app: finding
//! the project root, running child processes off the UI thread, and diffing the output back into
//! buffer edits so cursor position and undo history survive a reformat.
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use coconut_tools::{Invocation, OutputFormat, ResolvedTool, ToolSet, ToolsSettings};
use command::r#async::Command;
use futures::future::{BoxFuture, Either, select};
use futures::{AsyncWriteExt, FutureExt};
use repo_metadata::repositories::DetectedRepositories;
use similar::{DiffOp, TextDiff};
use string_offset::CharOffset;
use warp_editor::content::text_index;
use warp_editor::multiline::{LF, MultilineString};
use warp_util::local_or_remote_path::LocalOrRemotePath;
use warpui::r#async::Timer;
use warpui::{AppContext, SingletonEntity};

use crate::code::lsp_workspace::PersistedWorkspace;
use crate::projects::{ProjectsModel, root_for_path};
use crate::terminal::local_shell::LocalShellState;

/// Generous enough for ESLint's cold start on a large project; anything slower is treated as a
/// failure so a save is never held hostage.
const TOOL_TIMEOUT: Duration = Duration::from_secs(15);

/// The root a file's project tools are resolved from: the deepest project root containing the
/// file, else its repository root, else the persisted workspace root, else its own directory.
/// Tool configs live at the repository root in a monorepo, so a package-level workspace must
/// never cut the lookup short.
pub fn project_root_for(path: &Path, ctx: &AppContext) -> Option<PathBuf> {
    project_root_in_workspace(path, PersistedWorkspace::as_ref(ctx), ctx)
}

/// [`project_root_for`] with the persisted workspace passed in, for when it can't be looked up
/// because it's the model being updated.
pub fn project_root_in_workspace(
    path: &Path,
    workspace: &PersistedWorkspace,
    ctx: &AppContext,
) -> Option<PathBuf> {
    let project_roots: Vec<PathBuf> = ProjectsModel::as_ref(ctx)
        .projects_by_last_opened()
        .into_iter()
        .flat_map(|(_, config)| config.canonical_roots().iter().cloned())
        .collect();
    if let Some(index) = root_for_path(&project_roots, path) {
        return Some(project_roots[index].clone());
    }
    DetectedRepositories::as_ref(ctx)
        .get_root_for_path(&LocalOrRemotePath::Local(path.to_path_buf()))
        .and_then(|root| PathBuf::try_from(root).ok())
        .or_else(|| workspace.root_for_workspace(path).map(Path::to_path_buf))
        .or_else(|| path.parent().map(Path::to_path_buf))
}

/// Root a language server for `path` runs in; the same resolution as [`project_root_for`].
pub fn lsp_root_for(path: &Path, ctx: &AppContext) -> Option<PathBuf> {
    project_root_for(path, ctx)
}

/// A file's tools, with the project root and PATH they were resolved against.
pub struct FileTools {
    pub root: PathBuf,
    pub path_env: String,
    pub set: ToolSet,
}

impl FileTools {
    /// Invocations for `tools` over `file`. The child gets the resolution PATH unless the tool's
    /// own `env` sets one.
    pub fn invocations(&self, tools: &[ResolvedTool], file: &Path) -> Vec<Invocation> {
        tools
            .iter()
            .map(|tool| {
                let mut invocation = tool.invocation(file, &self.root);
                invocation
                    .env
                    .entry("PATH".to_string())
                    .or_insert_with(|| self.path_env.clone());
                invocation
            })
            .collect()
    }
}

/// Resolves the tools that apply to `path` under `settings` once the interactive shell's PATH is
/// known, so tools installed through nvm, cargo and the like are found even when the app was not
/// launched from a terminal. Falls back to the app's own PATH when the shell cannot report one.
pub fn tools_for(
    path: &Path,
    settings: ToolsSettings,
    ctx: &mut AppContext,
) -> Option<BoxFuture<'static, FileTools>> {
    let root = project_root_for(path, ctx)?;
    let path_future = LocalShellState::handle(ctx).update(ctx, |shell_state, ctx| {
        shell_state.get_interactive_path_env_var(ctx)
    });
    let path = path.to_path_buf();
    Some(
        async move {
            let path_env = match path_future.await {
                Some(path_env) => path_env,
                None => std::env::var("PATH").unwrap_or_default(),
            };
            let set = coconut_tools::resolve(&path, &root, &settings, &path_env);
            FileTools {
                root,
                path_env,
                set,
            }
        }
        .boxed(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatOutcome {
    Unchanged,
    Formatted {
        text: String,
        /// Names of the tools whose output differed from their input, in run order.
        tools: Vec<String>,
    },
    Failed {
        tool: String,
        message: String,
    },
}

/// Runs each formatter over the previous one's output. Stops at the first failure so a broken
/// tool never half-applies.
pub async fn run_formatters(invocations: Vec<Invocation>, text: String) -> FormatOutcome {
    let mut current = text.clone();
    let mut tools = Vec::new();
    for invocation in invocations {
        match run_one(&invocation, &current).await {
            Ok(Some(output)) => {
                if output != current {
                    tools.push(invocation.tool_name);
                    current = output;
                }
            }
            Ok(None) => {}
            Err(message) => {
                return FormatOutcome::Failed {
                    tool: invocation.tool_name,
                    message,
                };
            }
        }
    }
    if current == text {
        FormatOutcome::Unchanged
    } else {
        FormatOutcome::Formatted {
            text: current,
            tools,
        }
    }
}

/// `Ok(None)` means the tool ran but reported no change.
async fn run_one(invocation: &Invocation, input: &str) -> Result<Option<String>, String> {
    let stdout = run_tool(invocation, input).await?;
    match invocation.output {
        OutputFormat::Text => Ok(Some(stdout)),
        OutputFormat::EslintJson => {
            coconut_tools::eslint::parse_fixed_output(&stdout).map_err(|error| error.to_string())
        }
    }
}

/// Spawns the tool with `input` on stdin and returns its stdout, failing on timeout or an
/// unexpected exit code (with stderr in the message).
pub(crate) async fn run_tool(invocation: &Invocation, input: &str) -> Result<String, String> {
    let mut command = Command::new(&invocation.program);
    command
        .args(&invocation.args)
        .current_dir(&invocation.cwd)
        .stdin(if invocation.stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .envs(&invocation.env)
        .kill_on_drop(true);

    let mut child = command
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", invocation.program.display()))?;

    if invocation.stdin {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "stdin was not piped".to_string())?;
        stdin
            .write_all(input.as_bytes())
            .await
            .map_err(|error| format!("could not write to stdin: {error}"))?;
        // Dropping stdin closes the pipe so the tool sees end of input.
    }

    let output = match select(child.output().boxed(), Timer::after(TOOL_TIMEOUT)).await {
        Either::Left((output, _)) => {
            output.map_err(|error| format!("could not read output: {error}"))?
        }
        Either::Right(_) => {
            return Err(format!("timed out after {}s", TOOL_TIMEOUT.as_secs()));
        }
    };

    let code = output.status.code().unwrap_or(-1);
    if !invocation.ok_exit_codes.contains(&code) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("exited with status {code}")
        } else {
            format!("exited with status {code}: {detail}")
        });
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Line-granular edits that turn `old` into `new`, as char-offset ranges into `old`, ordered
/// last-to-first so applying them in sequence never shifts a pending range. Both sides are
/// compared with `\n` line endings, the way buffers store text, so the ranges fit a buffer
/// whatever line endings its file uses.
pub fn edits_between(old: &str, new: &str) -> Vec<(String, Range<usize>)> {
    let old = MultilineString::<LF>::apply(old);
    let new = MultilineString::<LF>::apply(new);
    let diff = TextDiff::from_lines(old.as_str(), new.as_str());
    let old_lines = diff.old_slices();
    let new_lines = diff.new_slices();

    // Char offset at which each old line starts, plus the end of the text.
    let mut line_starts = Vec::with_capacity(old_lines.len() + 1);
    let mut offset = 0;
    for line in old_lines {
        line_starts.push(offset);
        offset += line.chars().count();
    }
    line_starts.push(offset);

    let mut edits: Vec<(String, Range<usize>)> = Vec::new();
    for op in diff.ops() {
        let (old_index, old_len, new_index, new_len) = match *op {
            DiffOp::Equal { .. } => continue,
            DiffOp::Delete {
                old_index, old_len, ..
            } => (old_index, old_len, 0, 0),
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => (old_index, 0, new_index, new_len),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => (old_index, old_len, new_index, new_len),
        };
        let start = line_starts[old_index];
        let end = line_starts[old_index + old_len];
        let text = new_lines[new_index..new_index + new_len].concat();
        edits.push((text, start..end));
    }
    edits.sort_by(|a, b| b.1.start.cmp(&a.1.start));
    edits
}

/// Moves edits from char ranges into a buffer's plain text to buffer offsets.
pub fn into_buffer_offsets(edits: Vec<(String, Range<usize>)>) -> Vec<(String, Range<CharOffset>)> {
    edits
        .into_iter()
        .map(|(text, range)| (text, text_index::range_to_offsets(range)))
        .collect()
}

#[cfg(test)]
#[path = "format_service_tests.rs"]
mod tests;
