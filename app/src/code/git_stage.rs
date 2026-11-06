//! Staging and unstaging one change of a file.
#![cfg_attr(target_family = "wasm", allow(dead_code))]

use std::io::Write;
use std::ops::Range;
use std::path::Path;

use anyhow::Result;
use warp_util::git::run_git_command;

/// Lines of unchanged text kept around the change so `git apply` can find where it goes.
const CONTEXT_LINES: usize = 3;

/// A patch that turns `base` into `base` with only one change applied: the lines `base_range` of
/// `base` replaced by the lines `current_range` of `current`. `path` is from the repo root.
pub fn change_patch(
    path: &str,
    base: &str,
    current: &str,
    base_range: Range<usize>,
    current_range: Range<usize>,
) -> String {
    let base_lines: Vec<&str> = base.split_inclusive('\n').collect();
    let current_lines: Vec<&str> = current.split_inclusive('\n').collect();
    let before = base_range.start.saturating_sub(CONTEXT_LINES)..base_range.start;
    let after = base_range.end..(base_range.end + CONTEXT_LINES).min(base_lines.len());
    let removed = &base_lines[base_range.clone()];
    let added = &current_lines[current_range];

    let old_count = before.len() + removed.len() + after.len();
    let new_count = before.len() + added.len() + after.len();
    let mut patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{},{old_count} +{},{new_count} @@\n",
        range_start(before.start, old_count),
        range_start(before.start, new_count),
    );
    let sections = [
        (' ', &base_lines[before]),
        ('-', removed),
        ('+', added),
        (' ', &base_lines[after]),
    ];
    for (prefix, lines) in sections {
        for line in lines {
            patch.push(prefix);
            patch.push_str(line);
            if !line.ends_with('\n') {
                patch.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    patch
}

/// The 1-based first line of a patch side, or the line before it when the side is empty.
fn range_start(first_line: usize, count: usize) -> usize {
    if count == 0 {
        first_line
    } else {
        first_line + 1
    }
}

/// Applies `patch` to the index of the repo at `repo_root`, or takes it back out when `reverse`.
pub async fn apply_to_index(repo_root: &Path, patch: &str, reverse: bool) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(patch.as_bytes())?;
    let patch_path = file.path().to_string_lossy().into_owned();
    let mut args = vec!["apply", "--cached", "--whitespace=nowarn"];
    if reverse {
        args.push("--reverse");
    }
    args.push(&patch_path);
    run_git_command(repo_root, &args).await?;
    Ok(())
}

/// Stages a whole file, or takes it out of the index when `unstage`. `dir` is any directory in the
/// repo and `file` an absolute path.
pub async fn stage_file(dir: &Path, file: &Path, unstage: bool) -> Result<()> {
    let file = file.to_string_lossy();
    let args: &[&str] = if unstage {
        &["restore", "--staged", "--", &file]
    } else {
        &["add", "--", &file]
    };
    run_git_command(dir, args).await?;
    Ok(())
}

/// What discarding a file throws away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discard {
    /// Unstaged edits, back to what's staged.
    WorkingTree,
    /// Staged and unstaged edits, back to the last commit.
    All,
    /// The whole file, which git doesn't track.
    Untracked,
}

/// Throws away a file's changes. `dir` is any directory in the repo and `file` an absolute path.
pub async fn discard_file(dir: &Path, file: &Path, discard: Discard) -> Result<()> {
    let file = file.to_string_lossy();
    let args: &[&str] = match discard {
        Discard::WorkingTree => &["restore", "--worktree", "--", &file],
        Discard::All => &["restore", "--staged", "--worktree", "--source=HEAD", "--", &file],
        Discard::Untracked => &["clean", "-f", "--", &file],
    };
    run_git_command(dir, args).await?;
    Ok(())
}

#[cfg(test)]
#[path = "git_stage_tests.rs"]
mod tests;
