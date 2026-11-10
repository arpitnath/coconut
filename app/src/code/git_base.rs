#![cfg_attr(target_family = "wasm", allow(dead_code))]

use std::path::{Path, PathBuf};

use warp_util::git::run_git_command;

use super::editor_management::{CommitSha, DiffKind};

#[cfg(test)]
#[path = "git_base_tests.rs"]
mod tests;

/// The content of `path` (repo-relative) at `HEAD`.
pub async fn content_at_head(repo_path: &Path, path: &str) -> Option<String> {
    log::debug!("[GIT OPERATION] git_base.rs content_at_head git show HEAD:{path}");
    run_git_command(repo_path, &["show", &format!("HEAD:{path}")])
        .await
        .ok()
}

/// The content of `path` (repo-relative) in the index, which is what a commit would take.
async fn content_in_index(repo_path: &Path, path: &str) -> Option<String> {
    run_git_command(repo_path, &["show", &format!(":{path}")])
        .await
        .ok()
}

/// A local file's committed version, used as the editor's diff base.
pub struct HeadBase {
    pub repo_root: PathBuf,
    /// The file's path from the repo root.
    pub path: String,
    pub text: String,
    /// The file's staged content. Only loaded when the file is committed, since only then can
    /// its changes be staged one at a time.
    pub index: Option<String>,
}

/// Whether a diff tab of `kind` has nothing left to show against `base`, the base loaded for that
/// kind. `saved` is the file as saved, `None` while the buffer holds unsaved edits, so typing back
/// to the base never counts.
pub fn diff_cleared(kind: DiffKind, saved: Option<&str>, base: &HeadBase) -> bool {
    match kind {
        DiffKind::WorkingTree => saved == Some(base.text.as_str()),
        DiffKind::Index => base.index.as_deref() == Some(base.text.as_str()),
        DiffKind::Commit(_) => false,
    }
}

/// Parses `git rev-parse --show-toplevel --show-prefix` run in the file's directory into the
/// repo root and the file's repo-relative path.
pub fn parse_repo_location(rev_parse_output: &str, file_name: &str) -> Option<(PathBuf, String)> {
    let mut lines = rev_parse_output.lines();
    let root = lines.next().filter(|root| !root.is_empty())?;
    let prefix = lines.next().unwrap_or_default();
    Some((PathBuf::from(root), format!("{prefix}{file_name}")))
}

/// The diff base of a file inside a repo: its `HEAD` content when committed, empty when git
/// knows the file but `HEAD` does not (untracked or newly added), none when git ignores it.
pub fn base_text(at_head: Option<String>, known_to_git: bool) -> Option<String> {
    at_head.or_else(|| known_to_git.then(String::new))
}

/// The diff base for a file's unstaged changes: its staged content when there is any, else what
/// `load_head_base` gives.
pub async fn load_unstaged_base(file: PathBuf) -> Option<HeadBase> {
    let mut base = load_head_base(file).await?;
    if let Some(index) = base.index.take() {
        base.text = index;
    }
    Some(base)
}

/// Loads the diff base for a local file. `None` when the file is outside a repo or ignored.
pub async fn load_head_base(file: PathBuf) -> Option<HeadBase> {
    let dir = file.parent()?;
    let file_name = file.file_name()?.to_str()?;
    let rev_parse = run_git_command(dir, &["rev-parse", "--show-toplevel", "--show-prefix"])
        .await
        .ok()?;
    let (repo_root, path) = parse_repo_location(&rev_parse, file_name)?;
    let at_head = content_at_head(&repo_root, &path).await;
    let index = match at_head {
        Some(_) => content_in_index(&repo_root, &path).await,
        None => None,
    };
    let known_to_git = at_head.is_none()
        && run_git_command(
            &repo_root,
            &[
                "ls-files",
                "--cached",
                "--others",
                "--exclude-standard",
                "--",
                &format!(":(literal){path}"),
            ],
        )
        .await
        .is_ok_and(|listed| !listed.trim().is_empty());
    let text = base_text(at_head, known_to_git)?;
    Some(HeadBase {
        repo_root,
        path,
        text,
        index,
    })
}

/// A file's content just before a commit and at it, for showing what that commit changed. The
/// earlier side is empty when the commit added the file.
pub async fn load_commit_versions(file: PathBuf, sha: CommitSha) -> Option<(String, String)> {
    let dir = file.parent()?;
    let file_name = file.file_name()?.to_str()?;
    let rev_parse = run_git_command(dir, &["rev-parse", "--show-toplevel", "--show-prefix"])
        .await
        .ok()?;
    let (repo_root, path) = parse_repo_location(&rev_parse, file_name)?;
    let sha = sha.to_hex();
    let at_commit = run_git_command(&repo_root, &["show", &format!("{sha}:{path}")])
        .await
        .ok()?;
    let before = run_git_command(&repo_root, &["show", &format!("{sha}^:{path}")])
        .await
        .unwrap_or_default();
    Some((before, at_commit))
}
