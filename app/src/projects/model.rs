use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
#[cfg(not(target_family = "wasm"))]
use notify_debouncer_full::notify::{RecursiveMode, WatchFilter};
use settings::Setting as _;
#[cfg(not(target_family = "wasm"))]
use warpui::ModelHandle;
use warpui::{AppContext, Entity, ModelContext, SingletonEntity};
#[cfg(not(target_family = "wasm"))]
use watcher::{BulkFilesystemWatcher, BulkFilesystemWatcherEvent};

use super::config::{GitUser, ProjectConfig};
use super::state::{self, LastOpened};
use crate::settings::ProjectsSettings;

/// A project's id: the slug of its config file name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectId(pub String);

impl ProjectId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(not(target_family = "wasm"))]
const CONFIG_DIR_DEBOUNCE_MILLI_SECS: u64 = 300;

pub enum ProjectsModelEvent {
    /// A project file was added or its contents changed.
    Updated(ProjectId),
    /// The user deleted the project; its groups close.
    Deleted(ProjectId),
}

/// Project configs on disk, cached in memory and reloaded when the config dir changes.
pub struct ProjectsModel {
    projects: BTreeMap<ProjectId, ProjectConfig>,
    last_opened: LastOpened,
    #[cfg(not(target_family = "wasm"))]
    _watcher: ModelHandle<BulkFilesystemWatcher>,
}

impl Entity for ProjectsModel {
    type Event = ProjectsModelEvent;
}

impl SingletonEntity for ProjectsModel {}

impl ProjectsModel {
    pub fn new(ctx: &mut ModelContext<Self>) -> Self {
        let mut model = Self {
            projects: BTreeMap::new(),
            last_opened: LastOpened::new(),
            #[cfg(not(target_family = "wasm"))]
            _watcher: Self::watch_config_dir(ctx),
        };
        model.reload(ctx);
        model
    }

    #[cfg(not(target_family = "wasm"))]
    fn watch_config_dir(ctx: &mut ModelContext<Self>) -> ModelHandle<BulkFilesystemWatcher> {
        let watcher = ctx.add_model(|ctx| {
            BulkFilesystemWatcher::new(
                std::time::Duration::from_millis(CONFIG_DIR_DEBOUNCE_MILLI_SECS),
                ctx,
            )
        });
        ctx.subscribe_to_model(&watcher, |me, _, _: &BulkFilesystemWatcherEvent, ctx| {
            me.reload(ctx)
        });
        let dir = Self::config_dir(ctx);
        if let Err(err) = std::fs::create_dir_all(&dir) {
            log::warn!("Failed to create project config dir {dir:?}: {err}");
        }
        let registration = watcher.update(ctx, |watcher, _| {
            watcher.register_path(&dir, WatchFilter::accept_all(), RecursiveMode::NonRecursive)
        });
        ctx.spawn(registration, move |_, result, _| {
            if let Err(err) = result {
                log::warn!("Failed to watch project config dir {dir:?}: {err}");
            }
        });
        watcher
    }

    /// Directory holding `<slug>.toml` project files.
    pub fn config_dir(ctx: &AppContext) -> PathBuf {
        let raw = ProjectsSettings::as_ref(ctx).config_dir.value().clone();
        PathBuf::from(shellexpand::tilde(&raw).into_owned())
    }

    pub fn reload(&mut self, ctx: &mut ModelContext<Self>) {
        let dir = Self::config_dir(ctx);
        let last_opened = state::load(&dir);
        let projects = load_dir(&dir);
        if projects == self.projects && last_opened == self.last_opened {
            return;
        }
        self.last_opened = last_opened;
        let old = std::mem::replace(&mut self.projects, projects);
        for id in changed_projects(&old, &self.projects) {
            ctx.emit(ProjectsModelEvent::Updated(id));
        }
        ctx.notify();
    }

    /// Projects with the most recently opened first; never-opened ones last.
    pub fn projects_by_last_opened(&self) -> Vec<(&ProjectId, &ProjectConfig)> {
        let mut projects: Vec<_> = self.projects.iter().collect();
        state::sort_by_last_opened(&mut projects, &self.last_opened);
        projects
    }

    pub fn last_opened(&self, id: &ProjectId) -> Option<chrono::DateTime<chrono::Utc>> {
        self.last_opened.get(id.as_str()).copied()
    }

    /// Stamps the project as opened now in the state file next to the project files.
    pub fn record_opened(&mut self, id: &ProjectId, ctx: &mut ModelContext<Self>) {
        self.last_opened
            .insert(id.as_str().to_string(), chrono::Utc::now());
        if let Err(err) = state::save(&Self::config_dir(ctx), &self.last_opened) {
            log::warn!("Failed to save project state: {err:#}");
        }
        ctx.notify();
    }

    pub fn get(&self, id: &ProjectId) -> Option<&ProjectConfig> {
        self.projects.get(id)
    }

    /// Saves `config` under the slug of its name. Fails when that slug is taken.
    pub fn create(
        &mut self,
        config: ProjectConfig,
        ctx: &mut ModelContext<Self>,
    ) -> Result<ProjectId> {
        let slug = super::config::slugify(&config.name);
        let path = Self::config_dir(ctx).join(format!("{slug}.toml"));
        let id = ProjectId(slug);
        if self.projects.contains_key(&id) || path.exists() {
            anyhow::bail!("project {} already exists", id.as_str());
        }
        self.save(id.clone(), config, ctx)?;
        Ok(id)
    }

    /// Writes the project file and, when `[git]` is set, its per-root git identity.
    pub fn save(
        &mut self,
        id: ProjectId,
        config: ProjectConfig,
        ctx: &mut ModelContext<Self>,
    ) -> Result<()> {
        let dir = Self::config_dir(ctx);
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {dir:?}"))?;
        let path = dir.join(format!("{}.toml", id.as_str()));
        std::fs::write(&path, config.to_toml()?).with_context(|| format!("writing {path:?}"))?;
        self.projects.insert(id.clone(), config);
        self.sync_git_identity(&id, ctx)?;
        ctx.emit(ProjectsModelEvent::Updated(id));
        ctx.notify();
        Ok(())
    }

    /// Applies `change` to the project's config and saves it when `change` reports a change. Git
    /// identity includes for roots it drops are removed; the repositories are untouched.
    pub fn update_config(
        &mut self,
        id: &ProjectId,
        change: impl FnOnce(&mut ProjectConfig) -> bool,
        ctx: &mut ModelContext<Self>,
    ) -> Result<()> {
        let mut config = self
            .projects
            .get(id)
            .with_context(|| format!("unknown project {}", id.as_str()))?
            .clone();
        let old_roots = config.canonical_roots().to_vec();
        if !change(&mut config) {
            return Ok(());
        }
        let dropped: Vec<PathBuf> = old_roots
            .into_iter()
            .filter(|root| !config.canonical_roots().contains(root))
            .collect();
        if config.git.is_some() && !dropped.is_empty() {
            unset_git_includes(id.as_str(), &dropped, ctx);
        }
        self.save(id.clone(), config, ctx)
    }

    /// Removes the project file, its git identity file and the global `includeIf` entries
    /// pointing at it. The repositories are untouched.
    pub fn delete(&mut self, id: &ProjectId, ctx: &mut ModelContext<Self>) -> Result<()> {
        let path = Self::config_dir(ctx).join(format!("{}.toml", id.as_str()));
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err).with_context(|| format!("removing {path:?}")),
        }
        if self.last_opened.remove(id.as_str()).is_some()
            && let Err(err) = state::save(&Self::config_dir(ctx), &self.last_opened)
        {
            log::warn!("Failed to save project state: {err:#}");
        }
        if let Some(config) = self.projects.remove(id) {
            let mut roots = config.canonical_roots().to_vec();
            roots.extend(
                config
                    .roots
                    .iter()
                    .map(|root| super::config::expand_tilde(root)),
            );
            roots.sort();
            roots.dedup();
            remove_git_identity(id.as_str(), &roots, ctx);
        }
        ctx.emit(ProjectsModelEvent::Deleted(id.clone()));
        ctx.notify();
        Ok(())
    }

    /// Ensures the global git config includes the project's `[git]` identity for each root.
    /// Idempotent; does nothing when `[git]` is unset.
    pub fn sync_git_identity(&self, id: &ProjectId, ctx: &mut ModelContext<Self>) -> Result<()> {
        let Some(config) = self.projects.get(id) else {
            return Ok(());
        };
        let Some(git) = &config.git else {
            return Ok(());
        };
        write_git_identity(id.as_str(), &git.user, config.canonical_roots(), ctx)
    }
}

/// Projects in `new` that are missing from `old` or differ from it.
pub(super) fn changed_projects(
    old: &BTreeMap<ProjectId, ProjectConfig>,
    new: &BTreeMap<ProjectId, ProjectConfig>,
) -> Vec<ProjectId> {
    new.iter()
        .filter(|(id, config)| old.get(*id) != Some(*config))
        .map(|(id, _)| id.clone())
        .collect()
}

fn load_dir(dir: &Path) -> BTreeMap<ProjectId, ProjectConfig> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return BTreeMap::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .filter_map(|path| {
            let slug = path.file_stem()?.to_str()?.to_string();
            let source = std::fs::read_to_string(&path).ok()?;
            match ProjectConfig::from_toml(&source) {
                Ok(config) => Some((ProjectId(slug), config)),
                Err(err) => {
                    log::warn!("Skipping invalid project file {path:?}: {err}");
                    None
                }
            }
        })
        .collect()
}

/// Value for `includeIf.gitdir:<root>/.path`, relative to home so git expands it.
pub(super) fn git_include_path(slug: &str) -> String {
    format!("~/.coconut/git/{slug}.gitconfig")
}

/// Global git config key that includes a project's identity for repos under `root`.
pub(super) fn git_include_key(root: &Path) -> String {
    let root = root.to_string_lossy();
    let root = root.trim_end_matches('/');
    format!("includeIf.gitdir:{root}/.path")
}

pub(super) fn git_identity_contents(user: &GitUser) -> String {
    let quote = |value: &str| value.replace('\\', "\\\\").replace('"', "\\\"");
    let mut contents = "[user]\n".to_string();
    if let Some(name) = &user.name {
        contents.push_str(&format!("\tname = \"{}\"\n", quote(name)));
    }
    if let Some(email) = &user.email {
        contents.push_str(&format!("\temail = \"{}\"\n", quote(email)));
    }
    contents
}

fn remove_git_identity(slug: &str, roots: &[PathBuf], ctx: &mut ModelContext<ProjectsModel>) {
    let Some(home) = dirs::home_dir() else {
        return;
    };
    let _ = std::fs::remove_file(home.join(format!(".coconut/git/{slug}.gitconfig")));
    unset_git_includes(slug, roots, ctx);
}

/// Drops the global `includeIf` entries pointing at the project's identity for `roots`.
fn unset_git_includes(slug: &str, roots: &[PathBuf], ctx: &mut ModelContext<ProjectsModel>) {
    let Some(home) = dirs::home_dir() else {
        return;
    };
    let include_path = git_include_path(slug);
    let includes: Vec<String> = roots.iter().map(|root| git_include_key(root)).collect();
    ctx.spawn(
        async move {
            for key in includes {
                let args = [
                    "config",
                    "--global",
                    "--fixed-value",
                    "--unset-all",
                    key.as_str(),
                    include_path.as_str(),
                ];
                if let Err(err) = warp_util::git::run_git_command(&home, &args).await {
                    log::debug!("No {key} entry to remove from global git config: {err}");
                }
            }
        },
        |_, _, _| {},
    );
}

fn write_git_identity(
    slug: &str,
    user: &GitUser,
    roots: &[PathBuf],
    ctx: &mut ModelContext<ProjectsModel>,
) -> Result<()> {
    let home = dirs::home_dir().context("no home directory")?;
    let git_dir = home.join(".coconut/git");
    std::fs::create_dir_all(&git_dir).with_context(|| format!("creating {git_dir:?}"))?;
    std::fs::write(
        git_dir.join(format!("{slug}.gitconfig")),
        git_identity_contents(user),
    )?;

    let include_path = git_include_path(slug);
    let includes: Vec<String> = roots.iter().map(|root| git_include_key(root)).collect();
    ctx.spawn(
        async move {
            for key in includes {
                let existing = warp_util::git::run_git_command(
                    &home,
                    &["config", "--global", "--get-all", &key],
                )
                .await
                .unwrap_or_default();
                if existing.lines().any(|line| line.trim() == include_path) {
                    continue;
                }
                if let Err(err) = warp_util::git::run_git_command(
                    &home,
                    &["config", "--global", "--add", &key, &include_path],
                )
                .await
                {
                    log::warn!("Failed to add {key} to global git config: {err}");
                }
            }
        },
        |_, _, _| {},
    );
    Ok(())
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
