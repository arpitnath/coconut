use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What a project is mainly used for; picks the default tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    #[default]
    Develop,
    Review,
    Terminal,
}

impl Role {
    /// The roles a new project can pick; review projects are made by opening a pull request.
    pub const PICKABLE: [Role; 2] = [Role::Develop, Role::Terminal];

    pub fn label(self) -> &'static str {
        match self {
            Role::Develop => "Develop",
            Role::Review => "Review",
            Role::Terminal => "Terminal",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Role::Develop => "Editor first",
            Role::Review => "Review first, no format on save",
            Role::Terminal => "Shells only",
        }
    }

    /// Tabs a project with this role opens when `[tabs] default` is not set.
    pub fn default_tabs(self) -> Vec<String> {
        let tabs: &[&str] = match self {
            Role::Develop => &["editor", "terminal"],
            Role::Review => &["review", "terminal"],
            Role::Terminal => &["terminal"],
        };
        tabs.iter().map(|tab| tab.to_string()).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitUser {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitSection {
    #[serde(default)]
    pub user: GitUser,
    /// `false` stops the Changes list's background refresh; unset polls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabsSection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewSection {
    /// Globs of paths that need extra care in review.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sensitive: Vec<String>,
    /// Files holding review rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<PathBuf>,
    /// The pull request a review project reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    /// That pull request's title, as last fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrailSection {
    /// Whether agent turns in the project are recorded.
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

/// A project file at `<config_dir>/<slug>.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectConfig {
    pub name: String,
    /// Repos the project spans; the first is the primary root.
    pub roots: Vec<PathBuf>,
    #[serde(default)]
    pub role: Role,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitSection>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub tabs: TabsSection,
    /// The retired `[agents]` table: accepted so older files still load, then dropped.
    #[serde(default, rename = "agents", skip_serializing)]
    legacy_agents: Option<serde::de::IgnoredAny>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trail: Option<TrailSection>,
    #[serde(skip)]
    canonical_roots: Vec<PathBuf>,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl ProjectConfig {
    pub fn new(name: String, roots: Vec<PathBuf>, role: Role) -> Self {
        Self {
            canonical_roots: roots.iter().map(|root| canonical_root(root)).collect(),
            name,
            roots,
            role,
            env: BTreeMap::new(),
            git: None,
            tabs: TabsSection {
                default: Some(role.default_tabs()),
            },
            legacy_agents: None,
            review: None,
            trail: None,
        }
    }

    /// A review project: one pull request, listed under Reviews rather than among projects.
    pub fn is_review(&self) -> bool {
        self.review.as_ref().is_some_and(|review| review.pr.is_some())
    }

    pub fn git_poll(&self) -> bool {
        self.git.as_ref().and_then(|git| git.poll) != Some(false)
    }

    pub fn trail_enabled(&self) -> bool {
        self.trail.as_ref().is_none_or(|trail| trail.enabled)
    }

    /// Parses a project file. `roots` keeps the written form; comparisons use
    /// [`Self::canonical_roots`].
    pub fn from_toml(source: &str) -> Result<Self, toml::de::Error> {
        let mut config: Self = toml::from_str(source)?;
        if config.legacy_agents.take().is_some() {
            log::warn!("Ignoring the [agents] table in project {:?}", config.name);
        }
        config.canonical_roots = config
            .roots
            .iter()
            .map(|root| canonical_root(root))
            .collect();
        Ok(config)
    }

    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    /// Roots with `~` expanded and symlinks resolved, in the order of `roots`.
    pub fn canonical_roots(&self) -> &[PathBuf] {
        &self.canonical_roots
    }

    pub fn primary_root(&self) -> Option<&Path> {
        self.canonical_roots.first().map(PathBuf::as_path)
    }

    /// Appends `root` unless a root already resolves to the same directory. Returns whether it
    /// was added.
    pub fn add_root(&mut self, root: PathBuf) -> bool {
        let canonical = canonical_root(&root);
        if self.canonical_roots.contains(&canonical) {
            return false;
        }
        self.roots.push(root);
        self.canonical_roots.push(canonical);
        true
    }

    /// Removes the root written as `root`. The primary root is never removed; make another root
    /// primary first. Returns whether a root was removed.
    pub fn remove_root(&mut self, root: &Path) -> bool {
        match self.roots.iter().position(|r| r == root) {
            Some(index) if index > 0 => {
                self.roots.remove(index);
                self.canonical_roots.remove(index);
                true
            }
            Some(_) | None => false,
        }
    }

    /// Moves the root written as `root` to the front, keeping the others in order. Returns whether
    /// the order changed.
    pub fn make_primary(&mut self, root: &Path) -> bool {
        match self.roots.iter().position(|r| r == root) {
            Some(index) if index > 0 => {
                self.roots[..=index].rotate_right(1);
                self.canonical_roots[..=index].rotate_right(1);
                true
            }
            Some(_) | None => false,
        }
    }

    pub fn default_tabs(&self) -> Vec<String> {
        self.tabs
            .default
            .clone()
            .unwrap_or_else(|| self.role.default_tabs())
    }

    /// Points a new terminal at the primary root (unless it already starts inside a root) and
    /// adds `[env]` plus `COCONUT_PROJECT`.
    pub fn apply_to_terminal(
        &self,
        slug: &str,
        initial_directory: &mut Option<PathBuf>,
        env_vars: &mut HashMap<OsString, OsString>,
    ) {
        let inside_root = initial_directory
            .as_deref()
            .is_some_and(|dir| root_for_path(&self.canonical_roots, dir).is_some());
        if !inside_root && let Some(primary) = self.primary_root() {
            *initial_directory = Some(primary.to_path_buf());
        }
        env_vars.extend(self.terminal_env(slug));
    }

    /// `[env]` plus `COCONUT_PROJECT=<slug>`.
    pub fn terminal_env(&self, slug: &str) -> HashMap<OsString, OsString> {
        self.env
            .iter()
            .map(|(key, value)| (key.into(), value.into()))
            .chain([("COCONUT_PROJECT".into(), slug.into())])
            .collect()
    }
}

/// Index of the root containing `path`, comparing canonical forms; the deepest root wins when
/// roots nest.
pub fn root_for_path(roots: &[PathBuf], path: &Path) -> Option<usize> {
    let canonical = |path: &Path| dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = canonical(path);
    roots
        .iter()
        .enumerate()
        .map(|(index, root)| (index, canonical(root)))
        .filter(|(_, root)| path.starts_with(root))
        .max_by_key(|(_, root)| root.components().count())
        .map(|(index, _)| index)
}

pub(super) fn expand_tilde(path: &Path) -> PathBuf {
    PathBuf::from(shellexpand::tilde(&path.to_string_lossy()).into_owned())
}

/// `root` with `~` expanded and symlinks resolved; the expanded path when it does not exist.
fn canonical_root(root: &Path) -> PathBuf {
    let expanded = expand_tilde(root);
    dunce::canonicalize(&expanded).unwrap_or(expanded)
}

/// File-name-safe id for a project name: lowercase ASCII alphanumerics joined by single dashes.
pub fn slugify(name: &str) -> String {
    let slug = name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        "project".to_string()
    } else {
        slug
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
