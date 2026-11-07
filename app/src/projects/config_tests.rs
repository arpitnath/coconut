use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::*;

#[test]
fn round_trips_a_full_config() {
    let source = r#"
name = "Coconut"
roots = ["/src/coconut", "/src/refs"]
role = "review"

[env]
RUST_LOG = "info"

[git.user]
name = "Ada"
email = "ada@example.com"

[tabs]
default = ["review", "terminal"]

[review]
sensitive = ["**/auth/**"]
rules = ["/src/coconut/REVIEW.md"]
"#;
    let config = ProjectConfig::from_toml(source).unwrap();
    assert_eq!(config.role, Role::Review);
    assert_eq!(config.roots[0], PathBuf::from("/src/coconut"));
    assert_eq!(
        config.git.as_ref().unwrap().user.email.as_deref(),
        Some("ada@example.com")
    );
    let reparsed = ProjectConfig::from_toml(&config.to_toml().unwrap()).unwrap();
    assert_eq!(reparsed, config);
}

#[test]
fn ignores_the_retired_agents_table() {
    let config =
        ProjectConfig::from_toml("name = \"x\"\nroots = []\n[agents]\nclaude = \"claude\"\n")
            .unwrap();
    assert!(!config.to_toml().unwrap().contains("agents"));
    assert_eq!(
        config,
        ProjectConfig::from_toml("name = \"x\"\nroots = []\n").unwrap()
    );
}

#[test]
fn rejects_unknown_fields() {
    assert!(ProjectConfig::from_toml("name = \"x\"\nroots = []\nbogus = 1\n").is_err());
    assert!(
        ProjectConfig::from_toml("name = \"x\"\nroots = []\n[git.user]\nnick = \"y\"\n").is_err()
    );
}

#[test]
fn defaults_role_and_tabs() {
    let config = ProjectConfig::from_toml("name = \"x\"\nroots = [\"/a\"]\n").unwrap();
    assert_eq!(config.role, Role::Develop);
    assert_eq!(config.default_tabs(), ["editor", "terminal"]);
    assert_eq!(Role::Review.default_tabs(), ["review", "terminal"]);
    assert_eq!(Role::Terminal.default_tabs(), ["terminal"]);
}

#[test]
fn expands_tilde_in_canonical_roots_only() {
    let config =
        ProjectConfig::from_toml("name = \"x\"\nroots = [\"~/no-such-coconut-repo\"]\n").unwrap();
    assert_eq!(config.roots[0], PathBuf::from("~/no-such-coconut-repo"));
    assert_eq!(
        config.primary_root(),
        Some(
            dirs::home_dir()
                .unwrap()
                .join("no-such-coconut-repo")
                .as_path()
        )
    );
    assert!(
        config
            .to_toml()
            .unwrap()
            .contains("\"~/no-such-coconut-repo\"")
    );
}

#[cfg(unix)]
#[test]
fn canonicalises_symlinked_roots() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let real = dunce::canonicalize(&real).unwrap();

    assert_eq!(canonical_root(&link), real);
    assert_eq!(canonical_root(&link.join("")), real);
    assert_eq!(
        canonical_root(Path::new("/no/such/root")),
        PathBuf::from("/no/such/root")
    );

    let config = ProjectConfig::new("x".into(), vec![link.clone()], Role::Develop);
    assert_eq!(config.roots, [link.clone()]);
    assert_eq!(config.canonical_roots(), [real.clone()]);

    let mut dir = Some(real.join("sub"));
    let mut env = HashMap::new();
    config.apply_to_terminal("x", &mut dir, &mut env);
    assert_eq!(dir, Some(real.join("sub")));
}

#[test]
fn slugifies_names() {
    assert_eq!(slugify("My Cool  Project!"), "my-cool-project");
    assert_eq!(slugify("coconut"), "coconut");
    assert_eq!(slugify("  ***  "), "project");
}

#[test]
fn applies_project_env_to_terminals() {
    let mut config = ProjectConfig::new("x".into(), vec!["/a".into(), "/b".into()], Role::Develop);
    config.env.insert("FOO".into(), "bar".into());

    let mut dir = None;
    let mut env = HashMap::new();
    config.apply_to_terminal("x", &mut dir, &mut env);
    assert_eq!(dir, Some(PathBuf::from("/a")));
    assert_eq!(
        env.get(&OsString::from("FOO")),
        Some(&OsString::from("bar"))
    );
    assert_eq!(
        env.get(&OsString::from("COCONUT_PROJECT")),
        Some(&OsString::from("x"))
    );

    let mut dir = Some(PathBuf::from("/b/sub"));
    config.apply_to_terminal("x", &mut dir, &mut env);
    assert_eq!(dir, Some(PathBuf::from("/b/sub")));

    let mut dir = Some(PathBuf::from("/elsewhere"));
    config.apply_to_terminal("x", &mut dir, &mut env);
    assert_eq!(dir, Some(PathBuf::from("/a")));
}

#[test]
fn root_for_path_picks_the_containing_root() {
    let roots = vec![PathBuf::from("/src/api"), PathBuf::from("/src/web")];
    assert_eq!(
        root_for_path(&roots, Path::new("/src/web/app/main.ts")),
        Some(1)
    );
    assert_eq!(root_for_path(&roots, Path::new("/src/api")), Some(0));
    assert_eq!(root_for_path(&roots, Path::new("/src/apiary/x")), None);
    assert_eq!(root_for_path(&roots, Path::new("/elsewhere")), None);
    assert_eq!(root_for_path(&[], Path::new("/src/api")), None);
}

#[test]
fn root_for_path_prefers_the_deepest_root() {
    let roots = vec![PathBuf::from("/src"), PathBuf::from("/src/api/vendor")];
    assert_eq!(
        root_for_path(&roots, Path::new("/src/api/vendor/lib.rs")),
        Some(1)
    );
    assert_eq!(
        root_for_path(&roots, Path::new("/src/api/main.rs")),
        Some(0)
    );
}

#[cfg(unix)]
#[test]
fn root_for_path_resolves_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let real = dunce::canonicalize(dir.path()).unwrap().join("real");
    std::fs::create_dir_all(real.join("sub")).unwrap();
    let link = real.with_file_name("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(root_for_path(&[real.clone()], &link.join("sub")), Some(0));
    assert_eq!(root_for_path(&[link], &real.join("sub")), Some(0));
}

#[test]
fn adds_roots_once() {
    let mut config = ProjectConfig::new("x".into(), vec![PathBuf::from("/no/a")], Role::Develop);
    assert!(config.add_root(PathBuf::from("/no/b")));
    assert!(!config.add_root(PathBuf::from("/no/b/")));
    assert!(!config.add_root(PathBuf::from("/no/a")));
    assert_eq!(
        config.roots,
        [PathBuf::from("/no/a"), PathBuf::from("/no/b")]
    );
    assert_eq!(config.canonical_roots().len(), 2);
}

#[test]
fn never_removes_the_primary_root() {
    let roots = ["/no/a", "/no/b", "/no/c"].map(PathBuf::from).to_vec();
    let mut config = ProjectConfig::new("x".into(), roots, Role::Develop);
    assert!(!config.remove_root(Path::new("/no/a")));
    assert!(!config.remove_root(Path::new("/no/z")));
    assert!(config.remove_root(Path::new("/no/b")));
    assert_eq!(config.roots, ["/no/a", "/no/c"].map(PathBuf::from));
    assert_eq!(
        config.canonical_roots(),
        ["/no/a", "/no/c"].map(PathBuf::from)
    );
}

#[test]
fn make_primary_moves_the_root_first_and_keeps_the_rest_in_order() {
    let roots = ["/no/a", "/no/b", "/no/c"].map(PathBuf::from).to_vec();
    let mut config = ProjectConfig::new("x".into(), roots, Role::Develop);
    assert!(config.make_primary(Path::new("/no/c")));
    assert_eq!(config.roots, ["/no/c", "/no/a", "/no/b"].map(PathBuf::from));
    assert_eq!(
        config.canonical_roots(),
        ["/no/c", "/no/a", "/no/b"].map(PathBuf::from)
    );
    assert_eq!(config.primary_root(), Some(Path::new("/no/c")));
    assert!(!config.make_primary(Path::new("/no/c")));
    assert!(!config.make_primary(Path::new("/no/z")));

    assert!(config.make_primary(Path::new("/no/a")));
    assert!(config.remove_root(Path::new("/no/c")));
    assert_eq!(config.roots, ["/no/a", "/no/b"].map(PathBuf::from));
}

#[test]
fn git_poll_is_on_unless_turned_off() {
    let base = "name = \"x\"\nroots = [\"/no/a\"]\n";
    assert!(ProjectConfig::from_toml(base).unwrap().git_poll());
    let named = format!("{base}[git.user]\nname = \"Ada\"\n");
    assert!(ProjectConfig::from_toml(&named).unwrap().git_poll());
    let off = format!("{base}[git]\npoll = false\n");
    let config = ProjectConfig::from_toml(&off).unwrap();
    assert!(!config.git_poll());
    assert!(config.to_toml().unwrap().contains("poll = false"));
}
