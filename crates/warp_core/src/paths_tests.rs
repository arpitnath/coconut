use dirs::home_dir;

use super::*;

#[test]
fn test_data_dir_path() {
    let home_dir = home_dir().expect("Should be able to compute home directory");
    // ChannelState, by default, is configured for Channel::Coconut.
    cfg_if::cfg_if! {
        if #[cfg(target_os = "macos")] {
            assert_eq!(data_dir(), home_dir.join(".coconut"));
        } else if #[cfg(any(target_os = "linux", target_os = "freebsd"))] {
            assert_eq!(data_dir(), home_dir.join(".local/share/coconut"));
        } else if #[cfg(windows)] {
            assert_eq!(data_dir(), home_dir.join("AppData\\Roaming\\coconut\\Coconut\\data"));
        } else {
            unimplemented!("Need to update tests for current platform!");
        }
    }
}

#[test]
fn test_config_local_dir_path() {
    let home_dir = home_dir().expect("Should be able to compute home directory");
    // ChannelState, by default, is configured for Channel::Coconut.
    cfg_if::cfg_if! {
        if #[cfg(target_os = "macos")] {
            assert_eq!(config_local_dir(), home_dir.join(".coconut"));
        } else if #[cfg(any(target_os = "linux", target_os = "freebsd"))] {
            assert_eq!(config_local_dir(), home_dir.join(".config/coconut"));
        } else if #[cfg(windows)] {
            assert_eq!(config_local_dir(), home_dir.join("AppData\\Local\\coconut\\Coconut\\config"));
        } else {
            unimplemented!("Need to update tests for current platform!");
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn test_macos_config_dir_name_scopes_to_data_profile() {
    assert_eq!(
        macos_config_dir_name_for(Channel::Coconut, None),
        ".coconut"
    );
    assert_eq!(
        macos_config_dir_name_for(Channel::Integration, None),
        ".coconut-integration"
    );

    // Each development profile must get its own directory so shared config
    // (notably settings.toml) cannot leak between profiles.
    assert_eq!(
        macos_config_dir_name_for(Channel::Coconut, Some("myprofile")),
        ".coconut-myprofile"
    );
}

#[test]
fn test_gui_app_id_maps_tui_to_gui() {
    let gui_app_id =
        gui_app_id_for_channel(Channel::Coconut, AppId::new("dev", "coconut", "CoconutTui"));

    assert_eq!(gui_app_id.to_string(), "dev.coconut.Coconut");
}

#[test]
fn test_gui_config_and_mcp_paths_resolve_explicit_sources() {
    let home_dir = home_dir().expect("Should be able to compute home directory");
    let gui_config_dir = gui_config_local_dir().expect("GUI config path should resolve");

    cfg_if::cfg_if! {
        if #[cfg(target_os = "macos")] {
            assert_eq!(gui_config_dir, home_dir.join(".coconut"));
        } else if #[cfg(any(target_os = "linux", target_os = "freebsd"))] {
            assert_eq!(gui_config_dir, home_dir.join(".config/coconut"));
        } else if #[cfg(windows)] {
            assert_eq!(
                gui_config_dir,
                home_dir.join("AppData\\Local\\coconut\\Coconut\\config")
            );
        } else {
            unimplemented!("Need to update tests for current platform!");
        }
    }

    assert_eq!(gui_mcp_config_file_path(), warp_home_mcp_config_file_path());
}
#[test]
fn test_warp_home_config_dir_path() {
    let home_dir = home_dir().expect("Should be able to compute home directory");
    let expected_dir_name = match ChannelState::data_profile() {
        Some(data_profile) => format!(".coconut-{data_profile}"),
        None => ".coconut".to_string(),
    };

    assert_eq!(
        warp_home_config_dir(),
        Some(home_dir.join(expected_dir_name))
    );
}

#[test]
fn test_warp_home_skills_and_mcp_paths() {
    let Some(config_dir) = warp_home_config_dir() else {
        panic!("Should be able to compute Warp home config directory");
    };

    assert_eq!(warp_home_skills_dir(), Some(config_dir.join("skills")));
    assert_eq!(
        warp_home_mcp_config_file_path(),
        Some(config_dir.join(".mcp.json"))
    );
}

#[test]
fn test_tui_mcp_config_path_is_separate_from_gui() {
    let tui_mcp_path = tui_mcp_config_file_path();

    assert_eq!(tui_mcp_path, tui_config_local_dir().join(".mcp.json"));
    assert_ne!(
        Some(tui_mcp_path),
        warp_home_mcp_config_file_path(),
        "GUI and TUI MCP configuration must remain isolated"
    );
}
#[test]
fn test_cache_dir_path() {
    let home_dir = home_dir().expect("Should be able to compute home directory");
    // ChannelState, by default, is configured for Channel::Coconut.
    cfg_if::cfg_if! {
        if #[cfg(target_os = "macos")] {
            assert_eq!(cache_dir(), home_dir.join("Library/Application Support/dev.coconut.Coconut"));
        } else if #[cfg(any(target_os = "linux", target_os = "freebsd"))] {
            assert_eq!(cache_dir(), home_dir.join(".cache/coconut"));
        } else if #[cfg(windows)] {
            assert_eq!(cache_dir(), home_dir.join("AppData\\Local\\coconut\\Coconut\\cache"));
        } else {
            unimplemented!("Need to update tests for current platform!");
        }
    }
}

#[test]
fn test_state_dir_path() {
    let home_dir = home_dir().expect("Should be able to compute home directory");
    cfg_if::cfg_if! {
        // ChannelState, by default, is configured for Channel::Coconut.
        if #[cfg(target_os = "macos")] {
            assert_eq!(state_dir(), home_dir.join("Library/Application Support/dev.coconut.Coconut"));
        } else if #[cfg(any(target_os = "linux", target_os = "freebsd"))] {
            assert_eq!(state_dir(), home_dir.join(".local/state/coconut"));
        } else if #[cfg(windows)] {
            assert_eq!(state_dir(), home_dir.join("AppData\\Local\\coconut\\Coconut\\data"));
        } else {
            unimplemented!("Need to update tests for current platform!");
        }
    }
}

#[test]
fn test_tui_state_dir_is_tui_subdir_of_gui_state_base() {
    let tui_dir = tui_state_dir();
    assert_eq!(tui_dir.file_name(), Some(std::ffi::OsStr::new("tui")));

    // The TUI state dir must be a direct `tui` child of the same base
    // directory that holds the GUI's SQLite database, so the two front-ends
    // keep sibling — never shared — databases.
    assert_eq!(tui_dir.parent(), Some(state_dir().as_path()));
}

#[test]
fn test_project_path_for_coconut_app_id() {
    let project_dirs = project_dirs_for_app_id(AppId::new("dev", "coconut", "Coconut"), None)
        .expect("should be able to compute project dirs");
    cfg_if::cfg_if! {
        if #[cfg(target_os = "macos")] {
            assert_eq!(project_dirs.project_path(), "dev.coconut.Coconut");
        } else if #[cfg(any(target_os = "linux", target_os = "freebsd"))] {
            assert_eq!(project_dirs.project_path(), "coconut");
        } else if #[cfg(windows)] {
            assert_eq!(project_dirs.project_path(), "coconut\\Coconut");
        } else {
            unimplemented!("Need to update tests for current platform!");
        }
    }
}

#[test]
fn test_migrate_dir_copies_once_and_keeps_source() {
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join(".warp-oss");
    let new = root.path().join(".coconut");
    std::fs::create_dir_all(old.join("projects")).unwrap();
    std::fs::write(old.join("settings.toml"), "a = 1").unwrap();
    std::fs::write(old.join("projects/p.json"), "{}").unwrap();

    migrate_dir(&old, &new).unwrap();
    assert_eq!(
        std::fs::read_to_string(new.join("settings.toml")).unwrap(),
        "a = 1"
    );
    assert!(new.join("projects/p.json").exists());
    assert!(old.join("settings.toml").exists());

    std::fs::write(old.join("settings.toml"), "a = 2").unwrap();
    migrate_dir(&old, &new).unwrap();
    assert_eq!(
        std::fs::read_to_string(new.join("settings.toml")).unwrap(),
        "a = 1"
    );
}

#[test]
fn test_migrate_entries_fills_an_existing_target_and_keeps_its_entries() {
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join("group");
    let new = root.path().join("state");
    std::fs::create_dir_all(old.join("lsp/rust")).unwrap();
    std::fs::write(old.join("warp.sqlite"), "old db").unwrap();
    std::fs::write(old.join("warp.sqlite-wal"), "old wal").unwrap();
    std::fs::write(old.join("lsp/rust/a.log"), "log").unwrap();
    std::fs::write(old.join("coconut.log"), "old log").unwrap();
    std::fs::create_dir_all(&new).unwrap();
    std::fs::write(new.join("coconut.log"), "new log").unwrap();

    migrate_entries(&old, &new).unwrap();

    assert_eq!(
        std::fs::read_to_string(new.join("warp.sqlite")).unwrap(),
        "old db"
    );
    assert_eq!(
        std::fs::read_to_string(new.join("warp.sqlite-wal")).unwrap(),
        "old wal"
    );
    assert!(new.join("lsp/rust/a.log").exists());
    assert_eq!(
        std::fs::read_to_string(new.join("coconut.log")).unwrap(),
        "new log"
    );
    assert!(old.join("warp.sqlite").exists());
    let leftovers = std::fs::read_dir(&new)
        .unwrap()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".migrating"))
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn test_migrate_entries_skips_sqlite_companions_of_a_database_already_in_the_target() {
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join("group");
    let new = root.path().join("state");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(&new).unwrap();
    std::fs::write(old.join("warp.sqlite"), "old db").unwrap();
    std::fs::write(old.join("warp.sqlite-wal"), "old wal").unwrap();
    std::fs::write(old.join("warp.sqlite-shm"), "old shm").unwrap();
    std::fs::write(new.join("warp.sqlite"), "new db").unwrap();

    migrate_entries(&old, &new).unwrap();

    assert_eq!(
        std::fs::read_to_string(new.join("warp.sqlite")).unwrap(),
        "new db"
    );
    assert!(!new.join("warp.sqlite-wal").exists());
    assert!(!new.join("warp.sqlite-shm").exists());
}

#[test]
fn test_migrate_entries_without_a_source_creates_nothing() {
    let root = tempfile::tempdir().unwrap();
    let new = root.path().join("state");

    migrate_entries(&root.path().join("missing"), &new).unwrap();

    assert!(!new.exists());
}
