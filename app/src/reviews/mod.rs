//! Pull request reviews: a PR checked out under `~/.coconut/reviews`, read file by file.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::PathBuf;

pub mod doubts;
pub mod git;
pub mod open_modal;
pub mod signals;
pub mod store;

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

    /// The review project's name, as the Reviews section shows it.
    pub fn project_name(&self) -> String {
        format!("{}/{} #{}", self.owner, self.repo, self.number)
    }

    pub fn project_id(&self) -> crate::projects::ProjectId {
        crate::projects::ProjectId(crate::projects::slugify(&self.project_name()))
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

/// A review ready to read, with how to reach GitHub for blobs.
pub struct Opened {
    pub review: Review,
    pub auth: git::Auth,
    /// The head moved since the stored review.
    pub head_changed: bool,
}

/// Fetches the PR, checks out its head and resumes the stored review, or rebuilds it for a new
/// head with read marks carried over.
pub async fn open(
    pr: PrRef,
    store: store::ReviewStore,
    local_clone: Option<PathBuf>,
    path_env: Option<String>,
    sensitive: Vec<String>,
) -> anyhow::Result<Opened> {
    let auth = git::Auth::load(path_env).await;
    let meta = git::pr_meta(&pr, &auth).await?;
    let checkout = git::checkout(&pr, &meta, local_clone.as_deref(), &auth).await?;
    let prev = store.load(&pr);
    let (mut review, head_changed) = match prev {
        Some(mut prev) if prev.head_sha == meta.head_sha => {
            prev.dir = checkout.dir;
            store.save(&prev)?;
            (prev, false)
        }
        prev => {
            let dir = checkout.dir;
            let commits = git::commits(&dir, &checkout.base_sha, &meta.head_sha, &auth).await?;
            let mut chunks = Vec::new();
            for commit in &commits {
                for file in git::commit_files(&dir, commit, &auth).await? {
                    chunks.push(Chunk {
                        sha: commit.sha.clone(),
                        path: file.path,
                        status: file.status,
                        adds: file.adds,
                        dels: file.dels,
                        verdict: Verdict::None,
                    });
                }
            }
            let files = git::pr_files(&dir, &checkout.base_sha, &meta.head_sha, &auth).await?;
            let changed_since = match &prev {
                Some(prev) => {
                    let pairs: HashMap<&str, String> = prev
                        .files
                        .iter()
                        .map(|file| (file.path.as_str(), file.blob_pair()))
                        .collect();
                    files
                        .iter()
                        .filter(|file| pairs.get(file.path.as_str()) != Some(&file.blob_pair()))
                        .map(|file| file.path.clone())
                        .collect()
                }
                None => HashSet::new(),
            };
            let mut review = Review {
                pr: pr.clone(),
                title: meta.title,
                author: meta.author,
                body: meta.body,
                base_ref: meta.base_ref,
                head_sha: meta.head_sha,
                base_sha: checkout.base_sha,
                prev_head_sha: prev.as_ref().map(|prev| prev.head_sha.clone()),
                dir,
                commits,
                chunks,
                files,
                read_files: HashMap::new(),
                changed_since,
                signals: HashMap::new(),
            };
            match &prev {
                Some(prev) => review.carry_over(&prev.read_files),
                None => review.recompute_read(),
            }
            store.save(&review)?;
            (review, prev.is_some())
        }
    };
    let diff = git::pr_diff(&review.dir, &review.base_sha, &review.head_sha, &auth)
        .await
        .unwrap_or_default();
    review.signals = signals::compute(
        &diff,
        &review.chunks,
        &signals::sensitive_terms(&sensitive),
        &signals::read_codeowners(&review.dir),
    );
    Ok(Opened {
        review,
        auth,
        head_changed,
    })
}

/// How long a checkout may sit unopened before the sweep removes it.
pub const IDLE_LIMIT: chrono::Duration = chrono::Duration::hours(6);

const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Sweeps idle review checkouts at startup and every hour.
pub struct ReviewSweeper;

impl warpui::Entity for ReviewSweeper {
    type Event = ();
}

impl warpui::SingletonEntity for ReviewSweeper {}

impl ReviewSweeper {
    pub fn new(ctx: &mut warpui::ModelContext<Self>) -> Self {
        Self::schedule(std::time::Duration::ZERO, ctx);
        Self
    }

    fn schedule(after: std::time::Duration, ctx: &mut warpui::ModelContext<Self>) {
        use warpui::SingletonEntity as _;

        let dir = crate::projects::ProjectsModel::config_dir(ctx);
        let dbs: Vec<PathBuf> = crate::projects::ProjectsModel::as_ref(ctx)
            .projects_by_last_opened()
            .into_iter()
            .filter(|(_, config)| config.is_review())
            .map(|(id, _)| dir.join(id.as_str()).join("trail.sqlite"))
            .collect();
        ctx.spawn(
            async move {
                warpui::r#async::Timer::after(after).await;
                let stores = dbs
                    .iter()
                    .filter(|db| db.exists())
                    .filter_map(|db| store::ReviewStore::at(db));
                sweep(stores.collect()).await;
            },
            |_, _, ctx| Self::schedule(SWEEP_EVERY, ctx),
        );
    }
}

/// Removes checkouts idle longer than [`IDLE_LIMIT`]; their reviews stay in the stores.
pub async fn sweep(stores: Vec<store::ReviewStore>) {
    let cutoff = chrono::Utc::now() - IDLE_LIMIT;
    for store in stores {
        for checkout in store.checkouts() {
            if checkout.last_active > cutoff || !checkout.worktree.exists() {
                continue;
            }
            match git::remove_checkout(&checkout.worktree).await {
                Ok(()) => log::info!("Removed the idle review checkout of {}", checkout.pr),
                Err(err) => log::warn!(
                    "Failed to remove {}: {err:#}",
                    checkout.worktree.display()
                ),
            }
        }
    }
}

/// The pull request whose review checkout is `dir`, from the review projects.
pub fn pr_for_checkout(dir: &std::path::Path, app: &warpui::AppContext) -> Option<PrRef> {
    use warpui::SingletonEntity as _;
    crate::projects::ProjectsModel::as_ref(app)
        .projects_by_last_opened()
        .into_iter()
        .filter_map(|(_, config)| config.review.as_ref()?.pr.as_deref().and_then(PrRef::parse))
        .find(|pr| pr.checkout_dir().as_deref() == Some(dir))
}

/// The review project's trail database, where its reviews and doubts live.
pub fn store_for(pr: &PrRef, app: &warpui::AppContext) -> Option<store::ReviewStore> {
    let db = crate::projects::ProjectsModel::config_dir(app)
        .join(pr.project_id().as_str())
        .join("trail.sqlite");
    store::ReviewStore::at(&db)
}

/// [`open`] with what it needs from the app: the review store, the user's own clone of the repo,
/// the project's sensitive terms and the login shell's PATH.
pub fn open_for<V: warpui::View>(
    pr: PrRef,
    ctx: &mut warpui::ViewContext<V>,
) -> impl std::future::Future<Output = anyhow::Result<Opened>> + Send + 'static {
    use warpui::SingletonEntity as _;
    let store = store_for(&pr, ctx);
    let projects = crate::projects::ProjectsModel::as_ref(ctx).projects_by_last_opened();
    let sensitive: Vec<String> = projects
        .iter()
        .filter_map(|(_, config)| config.review.as_ref())
        .filter(|review| review.pr.as_deref().and_then(PrRef::parse).as_ref() == Some(&pr))
        .flat_map(|review| review.sensitive.clone())
        .collect();
    let needles = [
        format!("github.com/{}/{}", pr.owner, pr.repo).to_lowercase(),
        format!("github.com:{}/{}", pr.owner, pr.repo).to_lowercase(),
    ];
    let local_clone = projects
        .iter()
        .filter(|(_, config)| !config.is_review())
        .flat_map(|(_, config)| config.canonical_roots().to_vec())
        .find(|root| {
            std::fs::read_to_string(root.join(".git/config")).is_ok_and(|config| {
                let config = config.to_lowercase();
                needles.iter().any(|needle| {
                    config.contains(&format!("{needle}.git"))
                        || config.contains(&format!("{needle}\n"))
                })
            })
        });
    #[cfg(feature = "local_tty")]
    let path_env = crate::terminal::local_shell::LocalShellState::handle(ctx)
        .update(ctx, |shell, ctx| shell.get_interactive_path_env_var(ctx));
    #[cfg(not(feature = "local_tty"))]
    let path_env = futures::future::ready(None);
    async move {
        let store = store.ok_or_else(|| anyhow::anyhow!("could not open the review's trail database"))?;
        open(pr, store, local_clone, path_env.await, sensitive).await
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
