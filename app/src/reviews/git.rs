//! Every operation is a `git` or `gh` child process plus string splitting.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use base64::Engine as _;
use command::Stdio;
use command::r#async::Command;
use serde::Deserialize;
use warpui::r#async::FutureExt as _;

use super::{Commit, PrFile, PrRef, kind_of};

// ponytail: one ceiling for every git call, sized for a first clone of a big repo.
const GIT_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const GH_TIMEOUT: Duration = Duration::from_secs(30);

/// How to reach `gh` and GitHub: the user's shell `PATH` and the token from `gh auth token`.
#[derive(Debug, Clone, Default)]
pub struct Auth {
    pub path_env: Option<String>,
    pub token: String,
}

impl Auth {
    /// The token travels to git through config variables, never argv or the URL.
    fn env(&self) -> Vec<(String, String)> {
        let mut env = vec![("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())];
        if let Some(path) = &self.path_env {
            env.push(("PATH".to_string(), path.clone()));
        }
        if !self.token.is_empty() {
            let basic = base64::engine::general_purpose::STANDARD
                .encode(format!("x-access-token:{}", self.token));
            env.extend([
                ("GIT_CONFIG_COUNT".to_string(), "1".to_string()),
                (
                    "GIT_CONFIG_KEY_0".to_string(),
                    "http.https://github.com/.extraheader".to_string(),
                ),
                (
                    "GIT_CONFIG_VALUE_0".to_string(),
                    format!("AUTHORIZATION: basic {basic}"),
                ),
            ]);
        }
        env
    }

    pub async fn load(path_env: Option<String>) -> Self {
        let token = match gh(&["auth", "token"], path_env.as_deref()).await {
            Ok(token) => token.trim().to_string(),
            Err(_) => std::env::var("GITHUB_TOKEN")
                .or_else(|_| std::env::var("GH_TOKEN"))
                .unwrap_or_default(),
        };
        Self { path_env, token }
    }
}

async fn run(mut cmd: Command, timeout: Duration, what: &str) -> Result<String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = cmd
        .output()
        .with_timeout(timeout)
        .await
        .map_err(|_| anyhow!("{what} timed out"))?
        .with_context(|| format!("running {what}"))?;
    if !output.status.success() {
        bail!(
            "{what} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

async fn gh(args: &[&str], path_env: Option<&str>) -> Result<String> {
    let mut cmd = Command::new("gh");
    cmd.args(args).env("HOMEBREW_NO_AUTO_UPDATE", "1");
    if let Some(path) = path_env {
        cmd.env("PATH", path);
    }
    run(cmd, GH_TIMEOUT, "gh").await
}

pub async fn git(dir: &Path, args: &[&str], auth: &Auth) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .arg("--literal-pathspecs")
        .args(args)
        .envs(auth.env());
    let what = format!("git {}", args.first().copied().unwrap_or_default());
    run(cmd, GIT_TIMEOUT, &what).await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrMeta {
    pub title: String,
    pub author: String,
    pub base_ref: String,
    /// The base commit GitHub compares against; the only usable base once the PR is merged.
    pub base_sha: String,
    pub head_sha: String,
    pub clone_url: String,
    pub body: String,
}

pub async fn pr_meta(pr: &PrRef, auth: &Auth) -> Result<PrMeta> {
    let jq = "{title, author: .user.login, baseRef: .base.ref, baseSha: .base.sha, headSha: .head.sha, cloneUrl: .base.repo.clone_url, body: (.body // \"\")}";
    let api = format!("repos/{}/{}/pulls/{}", pr.owner, pr.repo, pr.number);
    let out = gh(&["api", &api, "--jq", jq], auth.path_env.as_deref()).await?;
    Ok(serde_json::from_str(&out)?)
}

pub struct Checkout {
    pub dir: PathBuf,
    pub base_sha: String,
}

fn ref_ns(pr: &PrRef) -> String {
    format!("refs/coconut/review/{}", pr.key())
}

/// Puts the PR head, detached, at `pr.checkout_dir()`: a worktree of `local_clone` when the user
/// has the repo, else a blob-filtered clone of its own. The user's branches are never touched.
/// The previous head stays reachable for interdiffs.
pub async fn checkout(
    pr: &PrRef,
    meta: &PrMeta,
    local_clone: Option<&Path>,
    auth: &Auth,
) -> Result<Checkout> {
    let dir = pr
        .checkout_dir()
        .ok_or_else(|| anyhow!("no home directory"))?;
    let root = dir.parent().unwrap_or(&dir);
    std::fs::create_dir_all(root)?;
    let present = dir.join(".git").exists();
    let repo = match local_clone {
        _ if present => dir.clone(),
        Some(clone) => clone.to_path_buf(),
        None => {
            let mut cmd = Command::new("git");
            cmd.args(["clone", "--quiet", "--filter=blob:none", "--no-checkout"])
                .arg(&meta.clone_url)
                .arg(&dir)
                .envs(auth.env());
            run(cmd, GIT_TIMEOUT, "git clone").await?;
            dir.clone()
        }
    };

    let ns = ref_ns(pr);
    let head_ref = format!("{ns}/head");
    if let Ok(prev) = git(&repo, &["rev-parse", "--verify", "--quiet", &head_ref], auth).await {
        let prev = prev.trim();
        if !prev.is_empty() && prev != meta.head_sha {
            git(&repo, &["update-ref", &format!("{ns}/prev"), prev], auth).await?;
        }
    }
    // '+' so a force-pushed head or a rewritten base still fetches.
    let head_spec = format!("+refs/pull/{}/head:{head_ref}", pr.number);
    let base_spec = format!("+{}:{ns}/base", meta.base_ref);
    git(
        &repo,
        &["fetch", "--quiet", &meta.clone_url, &head_spec, &base_spec],
        auth,
    )
    .await?;

    if local_clone.is_some() && !present {
        git(&repo, &["worktree", "prune"], auth).await?;
        let target = dir.to_string_lossy();
        git(
            &repo,
            &["worktree", "add", "--quiet", "--detach", &target, &meta.head_sha],
            auth,
        )
        .await?;
    } else {
        git(&dir, &["checkout", "--quiet", "--detach", &meta.head_sha], auth).await?;
    }

    let base_ref = format!("{ns}/base");
    let mut base_sha = git(&dir, &["merge-base", "HEAD", &base_ref], auth)
        .await?
        .trim()
        .to_string();
    // A merged PR is an ancestor of its base branch, so the merge-base is the head itself; GitHub's
    // base.sha recovers the PR's own diff.
    if base_sha == meta.head_sha
        && let Ok(sha) = git(&dir, &["merge-base", "HEAD", &meta.base_sha], auth).await
    {
        base_sha = sha.trim().to_string();
    }
    Ok(Checkout { dir, base_sha })
}

/// Removes a checkout: the worktree from its repository, or the review's own clone.
pub async fn remove_checkout(dir: &Path) -> Result<()> {
    let auth = Auth::default();
    if dir.join(".git").is_file() {
        let common = git(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"], &auth)
            .await?;
        let target = dir.to_string_lossy();
        git(
            Path::new(common.trim()),
            &["worktree", "remove", "--force", &target],
            &auth,
        )
        .await?;
        return Ok(());
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}

/// The previous head of the review, when a sync moved it and the object is still there.
pub fn prev_head_ref(pr: &PrRef) -> String {
    format!("{}/prev", ref_ns(pr))
}

pub async fn commits(dir: &Path, base: &str, head: &str, auth: &Auth) -> Result<Vec<Commit>> {
    let range = format!("{base}..{head}");
    let out = git(
        dir,
        &[
            "log",
            "--reverse",
            "--topo-order",
            "--format=%H%x1f%s%x1f%an%x1f%P%x1e",
            &range,
        ],
        auth,
    )
    .await?;
    Ok(parse_commits(&out))
}

pub fn parse_commits(out: &str) -> Vec<Commit> {
    out.split('\x1e')
        .map(str::trim)
        .filter(|record| !record.is_empty())
        .filter_map(|record| {
            let mut fields = record.split('\x1f');
            Some(Commit {
                sha: fields.next()?.to_string(),
                subject: fields.next().unwrap_or_default().to_string(),
                author: fields.next().unwrap_or_default().to_string(),
                parents: fields
                    .next()
                    .unwrap_or_default()
                    .split_whitespace()
                    .map(str::to_string)
                    .collect(),
            })
        })
        .collect()
}

/// A merge commit shows only its conflict resolutions; any other commit what it changed against
/// its parent.
fn commit_args<'a>(commit: &'a Commit, extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = if commit.is_merge() {
        vec!["show", "--remerge-diff", "--format="]
    } else {
        vec!["diff-tree", "--no-commit-id", "-r", "--root"]
    };
    args.extend_from_slice(extra);
    args.push(&commit.sha);
    args
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub status: String,
    pub adds: u32,
    pub dels: u32,
}

/// `--numstat -z`: "adds\tdels\tpath\0", or for a rename "adds\tdels\t\0old\0new\0".
pub fn parse_numstat(out: &str) -> HashMap<String, (u32, u32)> {
    let mut counts = HashMap::new();
    let mut parts = out.split('\0');
    while let Some(record) = parts.next() {
        if record.is_empty() {
            continue;
        }
        let mut fields = record.splitn(3, '\t');
        let adds = fields.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let dels = fields.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let path = match fields.next() {
            Some("") => {
                parts.next();
                parts.next()
            }
            other => other,
        };
        if let Some(path) = path.filter(|path| !path.is_empty()) {
            counts.insert(path.to_string(), (adds, dels));
        }
    }
    counts
}

/// `--name-status -z` plus counts: renames and copies carry two paths.
pub fn parse_name_status(names: &str, counts: &HashMap<String, (u32, u32)>) -> Vec<ChangedFile> {
    let mut files = Vec::new();
    let mut parts = names.split('\0').filter(|part| !part.is_empty());
    while let Some(status) = parts.next() {
        let path = if status.starts_with(['R', 'C']) {
            parts.next();
            parts.next()
        } else {
            parts.next()
        };
        let Some(path) = path else {
            continue;
        };
        let (adds, dels) = counts.get(path).copied().unwrap_or_default();
        files.push(ChangedFile {
            path: path.to_string(),
            status: status[..1].to_string(),
            adds,
            dels,
        });
    }
    files
}

pub async fn commit_files(dir: &Path, commit: &Commit, auth: &Auth) -> Result<Vec<ChangedFile>> {
    let names = git(dir, &commit_args(commit, &["--name-status", "-z"]), auth).await?;
    let counts = git(dir, &commit_args(commit, &["--numstat", "-z"]), auth).await?;
    Ok(parse_name_status(&names, &parse_numstat(&counts)))
}

/// `--raw -z`: ":oldmode newmode oldblob newblob status\0path\0", two paths for renames.
pub fn parse_pr_files(
    raw: &str,
    counts: &HashMap<String, (u32, u32)>,
    ws_counts: &HashMap<String, (u32, u32)>,
) -> Vec<PrFile> {
    let mut files = Vec::new();
    let mut parts = raw.split('\0');
    while let Some(record) = parts.next() {
        let Some(record) = record.strip_prefix(':') else {
            continue;
        };
        let fields: Vec<&str> = record.split(' ').collect();
        let [_, _, old_blob, new_blob, status] = fields[..] else {
            continue;
        };
        let status = status[..1].to_string();
        let (old_path, path) = if status == "R" || status == "C" {
            (parts.next().map(str::to_string), parts.next())
        } else {
            (None, parts.next())
        };
        let Some(path) = path.filter(|path| !path.is_empty()) else {
            continue;
        };
        let (adds, dels) = counts.get(path).copied().unwrap_or_default();
        let ws_only = adds + dels > 0 && ws_counts.get(path).is_none_or(|(a, d)| a + d == 0);
        files.push(PrFile {
            path: path.to_string(),
            old_path,
            status,
            adds,
            dels,
            old_blob: old_blob.to_string(),
            new_blob: new_blob.to_string(),
            kind: kind_of(path),
            ws_only,
        });
    }
    files
}

pub async fn pr_files(dir: &Path, base: &str, head: &str, auth: &Auth) -> Result<Vec<PrFile>> {
    let raw = git(dir, &["diff-tree", "-r", "-z", "--raw", "-M", base, head], auth).await?;
    let counts = git(dir, &["diff-tree", "-r", "-z", "--numstat", "-M", base, head], auth).await?;
    let ws = git(
        dir,
        &["diff-tree", "-r", "-z", "--numstat", "-w", "-M", base, head],
        auth,
    )
    .await?;
    Ok(parse_pr_files(&raw, &parse_numstat(&counts), &parse_numstat(&ws)))
}

/// `rev` when the object is there, else `fallback`: the previous head can be collected.
pub async fn rev_or(dir: &Path, rev: &str, fallback: &str, auth: &Auth) -> String {
    let spec = format!("{rev}^{{commit}}");
    match git(dir, &["rev-parse", "--verify", "--quiet", &spec], auth).await {
        Ok(out) if !out.trim().is_empty() => rev.to_string(),
        _ => fallback.to_string(),
    }
}

pub async fn pr_for_commit(pr: &PrRef, sha: &str, auth: &Auth) -> Result<Option<u64>> {
    let api = format!("repos/{}/{}/commits/{sha}/pulls", pr.owner, pr.repo);
    let out = gh(&["api", &api, "--jq", ".[0].number // empty"], auth.path_env.as_deref()).await?;
    Ok(out.trim().parse().ok())
}

pub async fn pr_diff(dir: &Path, base: &str, head: &str, auth: &Auth) -> Result<String> {
    git(dir, &["diff", "--no-color", "--no-ext-diff", base, head], auth).await
}

/// Every path in the tree at `rev`; trees are present even in a blob-filtered clone.
pub async fn ls_tree(dir: &Path, rev: &str, auth: &Auth) -> Result<Vec<String>> {
    let out = git(dir, &["ls-tree", "-r", "-z", "--name-only", rev], auth).await?;
    Ok(out
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect())
}

/// The file at `rev`, or empty when it is absent on that side. Fetches the blob when the clone is
/// blob-filtered, which needs the token.
pub async fn file_at(dir: &Path, rev: &str, path: &str, auth: &Auth) -> String {
    let spec = format!("{rev}:{path}");
    git(dir, &["show", &spec], auth).await.unwrap_or_default()
}
