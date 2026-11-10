use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, RwLock, RwLockReadGuard};

use itertools::Itertools;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{LanguageId, LanguageServerCandidate};

const BUILT_IN_MANIFESTS: &[(&str, &str)] = &[
    (
        "rust-analyzer.toml",
        include_str!("../manifests/rust-analyzer.toml"),
    ),
    ("gopls.toml", include_str!("../manifests/gopls.toml")),
    ("pyright.toml", include_str!("../manifests/pyright.toml")),
    (
        "typescript-language-server.toml",
        include_str!("../manifests/typescript-language-server.toml"),
    ),
    ("clangd.toml", include_str!("../manifests/clangd.toml")),
    (
        "vscode-json-language-server.toml",
        include_str!("../manifests/vscode-json-language-server.toml"),
    ),
    (
        "vscode-css-language-server.toml",
        include_str!("../manifests/vscode-css-language-server.toml"),
    ),
    (
        "vscode-html-language-server.toml",
        include_str!("../manifests/vscode-html-language-server.toml"),
    ),
    (
        "yaml-language-server.toml",
        include_str!("../manifests/yaml-language-server.toml"),
    ),
    ("ruff.toml", include_str!("../manifests/ruff.toml")),
    (
        "lua-language-server.toml",
        include_str!("../manifests/lua-language-server.toml"),
    ),
    (
        "bash-language-server.toml",
        include_str!("../manifests/bash-language-server.toml"),
    ),
];

/// Describes one language server: what it handles, how to run it and how to install it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerManifest {
    /// Stable identifier, used as the persistence key, the settings key and the data-dir name.
    pub id: String,
    pub name: String,
    #[serde(deserialize_with = "deserialize_languages")]
    pub languages: Vec<LanguageId>,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Argument that makes `command` print something and exit, used to probe the PATH install.
    #[serde(default = "default_version_arg")]
    pub version_arg: String,
    #[serde(default)]
    pub install: Install,
    #[serde(default)]
    pub initialization_options: Option<serde_json::Value>,
    /// Default `workspace/configuration` settings, under the user's `code.lsp.<id>` table.
    #[serde(default)]
    pub settings: Option<serde_json::Value>,
    /// Key under `code.lsp` holding this server's settings; the id when unset.
    #[serde(default)]
    pub settings_section: Option<String>,
    /// Files whose presence at a repo root suggest this server; `*.ext` matches any root file
    /// with that extension.
    #[serde(default)]
    pub root_markers: Vec<String>,
    /// Higher wins when several servers handle a language.
    #[serde(default)]
    pub priority: u8,
    /// Whether the server's `textDocument/formatting` may be used when a project has no
    /// formatter of its own; off for servers whose formatter ignores project config.
    #[serde(default = "default_true")]
    pub formatting: bool,
    #[serde(skip)]
    pub origin: Origin,
}

fn default_true() -> bool {
    true
}

/// How a server is installed into the data directory.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Install {
    /// `npm install` into `data_dir/<id>`; the first package is pinned to the latest version.
    Npm { packages: Vec<String> },
    /// A release asset from GitHub, extracted into `data_dir/<id>/<tag>`.
    GithubRelease {
        /// `owner/name`.
        repo: String,
        /// Asset name per `<os>-<arch>` (Rust `std::env::consts` names); `{tag}` is replaced
        /// by the release tag.
        assets: BTreeMap<String, String>,
        /// Path of the binary inside the archive, matched as a suffix.
        binary: String,
    },
    /// `go install <package>@latest`.
    GoInstall { package: String },
    /// Not installable; the server must be on PATH.
    PathOnly {
        #[serde(default)]
        hint: Option<String>,
    },
}

impl Default for Install {
    fn default() -> Self {
        Self::PathOnly { hint: None }
    }
}

/// Where a manifest came from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Origin {
    #[default]
    BuiltIn,
    User(PathBuf),
}

fn merge_json(base: &mut serde_json::Value, overlay: serde_json::Value) {
    match (base, overlay) {
        (_, serde_json::Value::Null) => {}
        (serde_json::Value::Object(base), serde_json::Value::Object(overlay)) => {
            for (key, value) in overlay {
                merge_json(base.entry(key).or_insert(serde_json::Value::Null), value);
            }
        }
        (base, overlay) => *base = overlay,
    }
}

fn default_version_arg() -> String {
    "--version".to_string()
}

fn deserialize_languages<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<LanguageId>, D::Error> {
    Vec::<String>::deserialize(deserializer)?
        .into_iter()
        .map(|id| {
            LanguageId::from_id(&id)
                .ok_or_else(|| serde::de::Error::custom(format!("unknown language `{id}`")))
        })
        .collect()
}

impl ServerManifest {
    /// Parses a manifest from TOML.
    pub fn parse(source: &str, origin: Origin) -> anyhow::Result<Self> {
        let mut manifest: Self = toml::from_str(source)?;
        anyhow::ensure!(!manifest.id.is_empty(), "`id` is empty");
        anyhow::ensure!(!manifest.command.is_empty(), "`command` is empty");
        manifest.origin = origin;
        Ok(manifest)
    }

    fn path_only(id: &str) -> Self {
        Self {
            id: id.to_string(),
            name: id.to_string(),
            languages: Vec::new(),
            command: id.to_string(),
            args: Vec::new(),
            version_arg: default_version_arg(),
            install: Install::default(),
            initialization_options: None,
            settings: None,
            settings_section: None,
            root_markers: Vec::new(),
            priority: 0,
            formatting: true,
            origin: Origin::BuiltIn,
        }
    }

    /// The user's settings merged over the manifest defaults.
    pub fn settings_with(&self, user: serde_json::Value) -> serde_json::Value {
        let mut merged = self.settings.clone().unwrap_or(serde_json::Value::Null);
        merge_json(&mut merged, user);
        merged
    }

    /// The key under `code.lsp` for this server's settings.
    pub fn settings_key(&self) -> &str {
        self.settings_section.as_deref().unwrap_or(&self.id)
    }
}

/// The set of known language servers: built-ins overridden by user manifests with the same id.
#[derive(Debug, Clone, Default)]
pub struct ServerRegistry {
    servers: Vec<ServerManifest>,
}

impl ServerRegistry {
    /// The manifests embedded in the crate.
    pub fn built_in() -> Self {
        let mut registry = Self::default();
        for (file, source) in BUILT_IN_MANIFESTS {
            match ServerManifest::parse(source, Origin::BuiltIn) {
                Ok(manifest) => registry.insert(manifest),
                Err(e) => log::error!("Invalid built-in language server manifest {file}: {e:#}"),
            }
        }
        registry
    }

    /// Built-ins plus every `*.toml` in `user_dir`; invalid files are logged and skipped.
    pub fn load(user_dir: Option<&Path>) -> Self {
        let mut registry = Self::built_in();
        let Some(dir) = user_dir else {
            return registry;
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return registry;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        paths.sort();
        for path in paths {
            let parsed = std::fs::read_to_string(&path)
                .map_err(anyhow::Error::from)
                .and_then(|source| ServerManifest::parse(&source, Origin::User(path.clone())));
            match parsed {
                Ok(manifest) => registry.insert(manifest),
                Err(e) => log::warn!(
                    "Skipping invalid language server manifest {}: {e:#}",
                    path.display()
                ),
            }
        }
        registry
    }

    fn insert(&mut self, manifest: ServerManifest) {
        match self.servers.iter_mut().find(|s| s.id == manifest.id) {
            Some(existing) => *existing = manifest,
            None => self.servers.push(manifest),
        }
    }

    /// Every server, in load order.
    pub fn servers(&self) -> &[ServerManifest] {
        &self.servers
    }

    pub fn get(&self, id: &str) -> Option<&ServerManifest> {
        self.servers.iter().find(|s| s.id == id)
    }

    /// The servers handling `language`, highest priority first.
    pub fn servers_for(&self, language: LanguageId) -> Vec<&ServerManifest> {
        let mut servers: Vec<_> = self
            .servers
            .iter()
            .filter(|s| s.languages.contains(&language))
            .collect();
        servers.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
        servers
    }
}

/// `~/.coconut/lsp`, where user manifests live.
pub fn user_manifest_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".coconut").join("lsp"))
}

static REGISTRY: LazyLock<RwLock<ServerRegistry>> =
    LazyLock::new(|| RwLock::new(ServerRegistry::load(user_manifest_dir().as_deref())));

/// The process-wide registry.
pub fn registry() -> RwLockReadGuard<'static, ServerRegistry> {
    REGISTRY.read().unwrap_or_else(|e| e.into_inner())
}

/// Re-reads user manifests; call when `~/.coconut/lsp` changes.
pub fn reload_registry() {
    let registry = ServerRegistry::load(user_manifest_dir().as_deref());
    *REGISTRY.write().unwrap_or_else(|e| e.into_inner()) = registry;
}

/// The highest-priority server for `language`, if any.
pub fn server_for(language: LanguageId) -> Option<ServerId> {
    registry()
        .servers_for(language)
        .first()
        .map(|manifest| ServerId::new(&manifest.id))
}

/// Identifies a language server by its manifest id. Interned, so it is `Copy`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ServerId(&'static str);

/// Enum names persisted before servers were data-driven, mapped to their manifest ids.
const LEGACY_NAMES: &[(&str, &str)] = &[
    ("RustAnalyzer", "rust-analyzer"),
    ("GoPls", "gopls"),
    ("Pyright", "pyright"),
    ("TypeScriptLanguageServer", "typescript-language-server"),
    ("Clangd", "clangd"),
];

static INTERNED: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Default::default);

impl ServerId {
    pub fn new(id: &str) -> Self {
        let mut interned = INTERNED.lock().unwrap_or_else(|e| e.into_inner());
        // ponytail: leaks one string per distinct id ever seen; ids are a handful of manifests.
        let id = match interned.get(id) {
            Some(id) => *id,
            None => {
                let leaked: &'static str = Box::leak(id.to_string().into_boxed_str());
                interned.insert(leaked);
                leaked
            }
        };
        Self(id)
    }

    /// Resolves an id or a legacy enum name.
    pub fn from_persisted(name: &str) -> Self {
        let id = LEGACY_NAMES
            .iter()
            .find(|(legacy, _)| *legacy == name)
            .map_or(name, |(_, id)| id);
        Self::new(id)
    }

    /// The enum name this id was persisted under before ids, if it is a former built-in.
    pub fn legacy_name(self) -> Option<&'static str> {
        LEGACY_NAMES
            .iter()
            .find(|(_, id)| *id == self.0)
            .map(|(legacy, _)| *legacy)
    }

    pub fn as_str(self) -> &'static str {
        self.0
    }

    /// Every registered server.
    pub fn all() -> Vec<ServerId> {
        registry()
            .servers()
            .iter()
            .map(|manifest| ServerId::new(&manifest.id))
            .collect()
    }

    /// The registered manifest, or a PATH-only manifest with no languages for an id that is no
    /// longer registered.
    pub fn manifest(self) -> ServerManifest {
        registry()
            .get(self.0)
            .cloned()
            .unwrap_or_else(|| ServerManifest::path_only(self.0))
    }

    pub fn languages(self) -> Vec<LanguageId> {
        self.manifest().languages
    }

    /// The languages as display names joined with `/`, e.g. "TypeScript/JavaScript".
    pub fn language_name(self) -> String {
        self.languages()
            .into_iter()
            .map(LanguageId::display_name)
            .unique()
            .join("/")
    }

    pub fn candidate(self, client: Arc<http_client::Client>) -> Box<dyn LanguageServerCandidate> {
        Box::new(crate::ManifestCandidate::new(self.manifest(), client))
    }
}

impl fmt::Debug for ServerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl fmt::Display for ServerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl Serialize for ServerId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for ServerId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::from_persisted(&String::deserialize(deserializer)?))
    }
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
