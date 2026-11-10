use std::collections::BTreeMap;

use coconut_tools::{LanguageTools, ToolsSettings};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use settings::macros::define_settings_group;
use settings::{RespectUserSyncSetting, SupportedPlatforms, SyncToCloud};

/// Per-language override of the formatters and linters detected from a project, keyed by
/// language id (`typescript`, `javascript`, `json`, ...). A language listed here uses exactly
/// these tools; languages not listed keep detection.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct ToolsOverride(pub BTreeMap<String, LanguageTools>);

impl settings_value::SettingsValue for ToolsOverride {}

impl ToolsOverride {
    pub fn to_tools_settings(&self) -> ToolsSettings {
        ToolsSettings {
            languages: self.0.clone(),
        }
    }
}

/// Settings sent to each language server, keyed by manifest id (`rust-analyzer`,
/// `typescript-language-server`, ...). Served through `workspace/configuration` and
/// `workspace/didChangeConfiguration`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct LspSettings(pub BTreeMap<String, serde_json::Value>);

impl settings_value::SettingsValue for LspSettings {}

/// Which editors wrap long lines at the window edge.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    JsonSchema,
    settings_value::SettingsValue,
)]
#[serde(rename_all = "snake_case")]
pub enum SoftWrap {
    #[default]
    Markdown,
    On,
    Off,
}

impl SoftWrap {
    pub fn wraps(self, is_markdown: bool) -> bool {
        match self {
            SoftWrap::Markdown => is_markdown,
            SoftWrap::On => true,
            SoftWrap::Off => false,
        }
    }
}

define_settings_group!(CodeSettings, settings: [
    code_as_default_editor: CodeAsDefaultEditor {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Never,
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.use_warp_as_default_editor",
        description: "Whether Coconut is used as the default code editor.",
    }
    // Whether or not the user has manually dismissed the code toolbelt new feature popup.
    dismissed_code_toolbelt_new_feature_popup: DismissedCodeToolbeltNewFeaturePopup {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: true,
    },
    // Controls whether the project explorer / file tree appears in the tools panel.
    show_project_explorer: ShowProjectExplorer {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.show_project_explorer",
        description: "Whether the project explorer is shown in the tools panel.",
    },
    // Controls whether global file search appears in the tools panel.
    show_global_search: ShowGlobalSearch {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.show_global_search",
        description: "Whether global file search is shown in the tools panel.",
    },
    // Controls whether hidden files (dotfiles) are shown in the project explorer.
    show_hidden_files: ShowHiddenFiles {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.show_hidden_files",
        description: "Whether hidden files (dotfiles) are shown in the project explorer.",
    },
    // Controls whether the file is reformatted on an explicit save, by the project's own
    // formatters when it has any, otherwise by the language server.
    format_on_save: FormatOnSave {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.format_on_save",
        description: "Whether saving with Cmd+S formats the file first, using the project's own formatters (such as Prettier or ESLint) when configured, otherwise the language server. Auto-save never formats.",
    },
    // Draws a faint line at each indentation level, brighter for the block around the cursor.
    show_indent_guides: ShowIndentGuides {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.show_indent_guides",
        description: "Whether the code editor draws a faint line at each indentation level, with the one around the cursor brighter.",
    },
    // Highlights the bracket next to the cursor and its partner.
    highlight_matching_brackets: HighlightMatchingBrackets {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.highlight_matching_brackets",
        description: "Whether the code editor highlights the bracket next to the cursor and its matching bracket.",
    },
    // Highlights the other places the word under the cursor appears.
    highlight_occurrences: HighlightOccurrences {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.highlight_occurrences",
        description: "Whether the code editor highlights every other occurrence of the word under the cursor.",
    },
    // Marks spaces and tabs at the ends of lines faintly.
    show_trailing_whitespace: ShowTrailingWhitespace {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.show_trailing_whitespace",
        description: "Whether the code editor marks spaces and tabs at the ends of lines with faint dots and lines.",
    },
    // Pins the first line of the functions and classes you're scrolled inside.
    sticky_scroll: StickyScroll {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.sticky_scroll",
        description: "Whether the code editor pins the first line of the functions, classes and similar blocks you're scrolled inside to the top.",
    },
    // Removes spaces and tabs at the ends of lines on an explicit save. Markdown files are left
    // alone because two trailing spaces there mean a line break.
    trim_trailing_whitespace_on_save: TrimTrailingWhitespaceOnSave {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.trim_trailing_whitespace_on_save",
        description: "Whether saving with Cmd+S removes spaces and tabs at the ends of lines. Markdown files and auto-save are left alone.",
    },
    // Controls whether the Warp text editor automatically saves file changes as the
    // user types (debounced) and when the editor loses focus. Only applies to the
    // Warp text editor, not the command line or AI input.
    auto_save: AutoSave {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.auto_save",
        description: "Whether the Coconut text editor automatically saves changes as you type and when the editor loses focus.",
    },
    // Starts a language server for a file's project when the file opens, if the server is
    // installed and the user has not disabled it for that project.
    auto_start_language_servers: AutoStartLanguageServers {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.auto_start_language_servers",
        description: "Whether opening a file starts an installed language server for its project automatically. Servers you have disabled for a project stay disabled.",
    },
    // Loads the committed version of a file opened in the editor as its diff base, so changed
    // lines are marked in the gutter.
    git_gutter: GitGutter {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.git_gutter",
        description: "Whether the code editor marks lines changed since the last commit in the gutter.",
    },
    side_by_side_diff: SideBySideDiff {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.side_by_side_diff",
        description: "Whether diff tabs show the old and new file side by side instead of inline.",
    },
    soft_wrap: SoftWrapSetting {
        type: SoftWrap,
        default: SoftWrap::Markdown,
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.soft_wrap",
        description: "Which editors wrap long lines: \"markdown\" (Markdown files only), \"on\" or \"off\". Side by side diffs never wrap so their rows stay aligned.",
    },
    follow_agent_worktree: FollowAgentWorktree {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.follow_agent_worktree",
        description: "Whether an Editor view's file tree and Changes follow a Claude session working in a worktree or subdirectory of the project while the session runs.",
    },
    show_blame_gutter: ShowBlameGutter {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.show_blame_gutter",
        description: "Whether the code editor shows who last changed each line in a column of the gutter.",
    },
    skip_discard_confirm: SkipDiscardConfirm {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.skip_discard_confirm",
        description: "Whether discarding tracked changes from the Changes list skips the confirmation dialog.",
    },
    find_regex: FindRegex {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.find_regex",
        description: "Whether in-file find interprets the query as a regular expression.",
    },
    find_case_sensitive: FindCaseSensitive {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.find_case_sensitive",
        description: "Whether in-file find matches case.",
    },
    find_whole_word: FindWholeWord {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        sync_to_cloud: SyncToCloud::Globally(RespectUserSyncSetting::Yes),
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.editor.find_whole_word",
        description: "Whether in-file find only matches whole words.",
    },
    tools: Tools {
        type: ToolsOverride,
        default: ToolsOverride::default(),
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Never,
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.tools",
        max_table_depth: 2,
        description: "Formatters and linters per language, overriding what is detected from the project. Entries are built-in tool names (\"prettier\", \"eslint\", \"eslint-fix\"), a built-in with environment ({ tool = \"eslint-fix\", env = { LINT_ALL = \"1\" } }), or a command ({ command = \"rustfmt\", args = [\"--edition\", \"2024\"] }).",
    },
    lsp: LanguageServerSettings {
        type: LspSettings,
        default: LspSettings::default(),
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Never,
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "code.lsp",
        max_table_depth: 2,
        description: "Settings for each language server, keyed by server id (\"typescript-language-server\", \"rust-analyzer\", \"gopls\", \"pyright\", \"clangd\", or the id of any manifest in ~/.coconut/lsp). Sent to the server on start and returned when it asks for its configuration.",
    },
]);
