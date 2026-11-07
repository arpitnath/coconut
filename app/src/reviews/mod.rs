//! Pull request reviews: a PR checked out under `~/.coconut/reviews`, read file by file.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::PathBuf;

pub mod git;

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

/// A GitHub pull request.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PrRef {
    pub owner: String,
    pub repo: String,
    pub number: u64,
}

impl PrRef {
    pub fn parse(url: &str) -> Option<Self> {
        let rest = url.split("github.com/").nth(1)?;
        let mut segments = rest.split('/');
        let owner = segments.next().filter(|s| !s.is_empty())?;
        let repo = segments.next().filter(|s| !s.is_empty())?;
        if segments.next()? != "pull" {
            return None;
        }
        let digits: String = segments
            .next()?
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        Some(Self {
            owner: owner.to_string(),
            repo: repo.trim_end_matches(".git").to_string(),
            number: digits.parse().ok()?,
        })
    }

    /// `owner-repo-number`: the checkout folder's name and the review's key in the store.
    pub fn key(&self) -> String {
        format!("{}-{}-{}", self.owner, self.repo, self.number)
    }

    pub fn url(&self) -> String {
        format!("https://github.com/{}/{}/pull/{}", self.owner, self.repo, self.number)
    }

    pub fn checkout_dir(&self) -> Option<PathBuf> {
        Some(reviews_root()?.join(self.key()))
    }
}

pub fn reviews_root() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join(".coconut/reviews"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    None,
    Understood,
    Doubt,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::None => "none",
            Verdict::Understood => "understood",
            Verdict::Doubt => "doubt",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text {
            "understood" => Verdict::Understood,
            "doubt" => Verdict::Doubt,
            _ => Verdict::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
    pub author: String,
    pub parents: Vec<String>,
}

impl Commit {
    pub fn is_merge(&self) -> bool {
        self.parents.len() > 1
    }
}

/// One commit's change to one file. Chunk verdicts are the truth that read marks derive from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub sha: String,
    pub path: String,
    pub status: String,
    pub adds: u32,
    pub dels: u32,
    pub verdict: Verdict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileKind {
    Src,
    Test,
    Docs,
    Config,
    Snapshot,
    Generated,
    Lock,
}

impl FileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FileKind::Src => "src",
            FileKind::Test => "test",
            FileKind::Docs => "docs",
            FileKind::Config => "config",
            FileKind::Snapshot => "snapshot",
            FileKind::Generated => "generated",
            FileKind::Lock => "lock",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text {
            "test" => FileKind::Test,
            "docs" => FileKind::Docs,
            "config" => FileKind::Config,
            "snapshot" => FileKind::Snapshot,
            "generated" => FileKind::Generated,
            "lock" => FileKind::Lock,
            _ => FileKind::Src,
        }
    }

    /// The tree's badge; source files get none.
    pub fn badge(self) -> Option<&'static str> {
        match self {
            FileKind::Src => None,
            FileKind::Test => Some("test"),
            FileKind::Docs => Some("docs"),
            FileKind::Config => Some("cfg"),
            FileKind::Snapshot => Some("snap"),
            FileKind::Generated => Some("gen"),
            FileKind::Lock => Some("lock"),
        }
    }
}

// ponytail: path heuristics, no AST. Good enough to park what no human needs to read first.
pub fn kind_of(path: &str) -> FileKind {
    let p = path.to_lowercase();
    let base = p.rsplit('/').next().unwrap_or(&p);
    let segment = |names: &[&str]| {
        p.split('/')
            .rev()
            .skip(1)
            .any(|dir| names.contains(&dir))
    };
    const LOCKS: [&str; 10] = [
        "package-lock.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "bun.lock",
        "bun.lockb",
        "cargo.lock",
        "go.sum",
        "poetry.lock",
        "gemfile.lock",
        "composer.lock",
    ];
    if LOCKS.contains(&base) {
        return FileKind::Lock;
    }
    if p.ends_with(".snap") || p.contains("__snapshots__/") {
        return FileKind::Snapshot;
    }
    if segment(&["dist", "build", "out", ".next", "coverage", "vendor"])
        || p.ends_with(".min.js")
        || p.ends_with(".min.css")
        || p.contains(".generated.")
        || p.ends_with(".pb.go")
        || p.ends_with("_pb2.py")
        || p.ends_with(".d.ts")
    {
        return FileKind::Generated;
    }
    if [".md", ".mdx", ".rst", ".txt"].iter().any(|ext| p.ends_with(ext))
        || segment(&[".changeset", "doc", "docs"])
    {
        return FileKind::Docs;
    }
    let script_test = ["spec", "test"].iter().any(|marker| {
        let Some((stem, ext)) = base.rsplit_once('.') else {
            return false;
        };
        let ext = ext
            .strip_prefix(['c', 'm'])
            .unwrap_or(ext);
        ["js", "jsx", "ts", "tsx"].contains(&ext) && stem.ends_with(&format!(".{marker}"))
    });
    if script_test || segment(&["test", "tests", "__tests__", "e2e", "spec", "fixture", "fixtures"])
    {
        return FileKind::Test;
    }
    let config_ext = ["json", "yml", "yaml", "toml", "ini", "env", "cfg", "conf"]
        .iter()
        .any(|ext| p.ends_with(&format!(".{ext}")));
    if config_ext
        || (base.starts_with('.') && base.len() > 1)
        || segment(&["config", ".github", ".vscode"])
    {
        return FileKind::Config;
    }
    FileKind::Src
}

/// A file the PR changes, against the merge-base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrFile {
    pub path: String,
    pub old_path: Option<String>,
    pub status: String,
    pub adds: u32,
    pub dels: u32,
    pub old_blob: String,
    pub new_blob: String,
    pub kind: FileKind,
    /// The change disappears when whitespace is ignored.
    pub ws_only: bool,
}

impl PrFile {
    pub fn blob_pair(&self) -> String {
        format!("{}:{}", self.old_blob, self.new_blob)
    }
}

/// What no human needs to read first.
pub fn is_noise(file: &PrFile) -> bool {
    file.ws_only
        || matches!(
            file.kind,
            FileKind::Lock | FileKind::Generated | FileKind::Snapshot
        )
}

/// Source, tests, docs, config, snapshots, generated, lockfiles; whitespace-only files after the
/// rest of their kind; by path inside each.
pub fn reading_order(files: &[PrFile]) -> Vec<&PrFile> {
    let mut ordered: Vec<&PrFile> = files.iter().collect();
    ordered.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then(a.ws_only.cmp(&b.ws_only))
            .then_with(|| a.path.cmp(&b.path))
    });
    ordered
}

/// A fact about a changed file, never a score.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signal {
    pub kind: String,
    pub note: String,
}

/// Everything known about one pull request under review.
#[derive(Debug, Clone, PartialEq)]
pub struct Review {
    pub pr: PrRef,
    pub title: String,
    pub author: String,
    pub body: String,
    pub base_ref: String,
    pub head_sha: String,
    pub base_sha: String,
    pub prev_head_sha: Option<String>,
    pub dir: PathBuf,
    pub commits: Vec<Commit>,
    pub chunks: Vec<Chunk>,
    pub files: Vec<PrFile>,
    /// Path to the blob pair it had when every chunk of it was read.
    pub read_files: HashMap<String, String>,
    /// Files whose content changed at the last sync that moved the head.
    pub changed_since: HashSet<String>,
    pub signals: HashMap<String, Vec<Signal>>,
}

impl Review {
    pub fn is_read(&self, path: &str) -> bool {
        self.read_files.contains_key(path)
    }

    pub fn file(&self, path: &str) -> Option<&PrFile> {
        self.files.iter().find(|file| file.path == path)
    }

    pub fn commit(&self, sha: &str) -> Option<&Commit> {
        self.commits.iter().find(|commit| commit.sha == sha)
    }

    /// Recomputes `read_files` from the chunk verdicts: a file is read when every chunk of it is.
    pub fn recompute_read(&mut self) {
        let mut by_path: HashMap<&str, Vec<Verdict>> = HashMap::new();
        for chunk in &self.chunks {
            by_path.entry(&chunk.path).or_default().push(chunk.verdict);
        }
        self.read_files = self
            .files
            .iter()
            .filter(|file| {
                by_path.get(file.path.as_str()).is_some_and(|verdicts| {
                    verdicts.iter().all(|verdict| *verdict != Verdict::None)
                })
            })
            .map(|file| (file.path.clone(), file.blob_pair()))
            .collect();
    }

    /// After a push: a file read before whose blob pair did not change stays read.
    pub fn carry_over(&mut self, prev_read: &HashMap<String, String>) {
        let kept: HashSet<&str> = self
            .files
            .iter()
            .filter(|file| prev_read.get(&file.path) == Some(&file.blob_pair()))
            .map(|file| file.path.as_str())
            .collect();
        for chunk in &mut self.chunks {
            if chunk.verdict == Verdict::None && kept.contains(chunk.path.as_str()) {
                chunk.verdict = Verdict::Understood;
            }
        }
        self.recompute_read();
    }

    /// Sets `verdict` on the chosen chunks; returns how many there were.
    pub fn set_verdict(&mut self, target: impl Fn(&Chunk) -> bool, verdict: Verdict) -> usize {
        let mut count = 0;
        for chunk in self.chunks.iter_mut().filter(|chunk| target(chunk)) {
            chunk.verdict = verdict;
            count += 1;
        }
        self.recompute_read();
        count
    }
}

/// Appends one line to `~/.coconut/events.jsonl`, so reading can be measured later. Never read
/// by the app.
pub fn log_event(kind: &str, pr: &PrRef, fields: serde_json::Value) {
    let Some(path) = dirs::home_dir().map(|home| home.join(".coconut/events.jsonl")) else {
        return;
    };
    let mut line = serde_json::json!({
        "at": chrono::Utc::now().timestamp_millis(),
        "type": kind,
        "pr": pr.key(),
    });
    if let (Some(line), serde_json::Value::Object(fields)) = (line.as_object_mut(), fields) {
        line.extend(fields);
    }
    let written = std::fs::create_dir_all(path.parent().unwrap_or(&path)).and_then(|_| {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        writeln!(file, "{line}")
    });
    if let Err(err) = written {
        log::debug!("Failed to log a review event: {err}");
    }
}
