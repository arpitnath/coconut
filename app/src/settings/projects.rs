use settings::macros::define_settings_group;
use settings::{SupportedPlatforms, SyncToCloud};

define_settings_group!(ProjectsSettings, settings: [
    config_dir: ProjectsConfigDir {
        type: String,
        default: "~/.coconut/projects".to_string(),
        supported_platforms: SupportedPlatforms::DESKTOP,
        sync_to_cloud: SyncToCloud::Never,
        surface: settings::SettingSurfaces::GUI,
        private: false,
        toml_path: "projects.config_dir",
        description: "Directory holding project config files.",
    },
]);
