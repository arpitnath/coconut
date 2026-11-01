use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use tempfile::TempDir;

use super::{ResolvedTool, resolve};
use crate::settings::{LanguageTools, PROJECT_FILE, ToolSpec, ToolsSettings};
use crate::tool::OutputFormat;

/// A project with the given config files and the given fake binaries in node_modules/.bin.
fn project(configs: &[&str], binaries: &[&str]) -> TempDir {
    let root = tempfile::tempdir().expect("tempdir");
    for config in configs {
        fs::write(root.path().join(config), "{}").unwrap();
    }
    let bin = root.path().join("node_modules").join(".bin");
    fs::create_dir_all(&bin).unwrap();
    for binary in binaries {
        fs::write(bin.join(binary), "#!/bin/sh\n").unwrap();
    }
    root
}

/// A PATH with no directories, so only `node_modules/.bin` can supply a binary.
const NO_PATH: &str = "";

fn names(tools: &[ResolvedTool]) -> Vec<&str> {
    tools.iter().map(|tool| tool.name.as_str()).collect()
}

fn env(key: &str, value: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(key.to_string(), value.to_string())])
}

#[test]
fn prettier_only_project() {
    let root = project(&[".prettierrc"], &["prettier"]);
    let set = resolve(
        Path::new("src/a.ts"),
        root.path(),
        &ToolsSettings::default(),
        NO_PATH,
    );
    assert_eq!(names(&set.formatters), ["prettier"]);
    assert!(set.linters.is_empty());
    assert!(set.warnings.is_empty());
}

#[test]
fn eslint_only_project_formats_with_eslint_fix() {
    let root = project(&["eslint.config.js"], &["eslint"]);
    let set = resolve(
        Path::new("src/a.js"),
        root.path(),
        &ToolsSettings::default(),
        NO_PATH,
    );
    assert_eq!(names(&set.formatters), ["eslint-fix"]);
    assert_eq!(names(&set.linters), ["eslint"]);
}

#[test]
fn both_configs_run_prettier_then_eslint_fix() {
    let root = project(&[".prettierrc", ".eslintrc.json"], &["prettier", "eslint"]);
    let set = resolve(
        Path::new("src/a.tsx"),
        root.path(),
        &ToolsSettings::default(),
        NO_PATH,
    );
    assert_eq!(names(&set.formatters), ["prettier", "eslint-fix"]);
    assert_eq!(names(&set.linters), ["eslint"]);
}

#[test]
fn eslint_does_not_apply_to_markdown() {
    let root = project(&[".prettierrc", ".eslintrc.json"], &["prettier", "eslint"]);
    let set = resolve(
        Path::new("README.md"),
        root.path(),
        &ToolsSettings::default(),
        NO_PATH,
    );
    assert_eq!(names(&set.formatters), ["prettier"]);
    assert!(set.linters.is_empty());
}

#[test]
fn unknown_language_gets_nothing() {
    let root = project(&[".prettierrc"], &["prettier"]);
    let set = resolve(
        Path::new("main.rs"),
        root.path(),
        &ToolsSettings::default(),
        NO_PATH,
    );
    assert!(set.is_empty());
}

#[test]
fn config_in_a_subpackage_is_found_for_files_under_it() {
    let root = project(&[], &["eslint"]);
    let package = root.path().join("packages").join("web");
    fs::create_dir_all(package.join("src")).unwrap();
    fs::write(package.join("eslint.config.mjs"), "export default [];").unwrap();

    let inside = resolve(
        &package.join("src").join("a.ts"),
        root.path(),
        &ToolsSettings::default(),
        NO_PATH,
    );
    assert_eq!(names(&inside.linters), ["eslint"]);

    let outside = resolve(
        Path::new("scripts/b.ts"),
        root.path(),
        &ToolsSettings::default(),
        NO_PATH,
    );
    assert!(
        outside.is_empty(),
        "the subpackage config does not apply elsewhere"
    );
}

#[test]
fn configured_but_missing_binary_is_a_warning() {
    let root = project(&[".prettierrc"], &[]);
    let set = resolve(
        Path::new("a.ts"),
        root.path(),
        &ToolsSettings::default(),
        NO_PATH,
    );
    assert!(set.formatters.is_empty());
    assert_eq!(set.warnings.len(), 1);
    assert!(set.warnings[0].contains("prettier"));
}

#[test]
fn binary_is_found_on_the_given_path_only() {
    let root = project(&[".prettierrc"], &[]);
    let bin = tempfile::tempdir().expect("tempdir");
    let empty = tempfile::tempdir().expect("tempdir");
    fs::write(bin.path().join("prettier"), "#!/bin/sh\n").unwrap();
    let with_bin = std::env::join_paths([empty.path(), bin.path()]).unwrap();

    let found = resolve(
        Path::new("a.ts"),
        root.path(),
        &ToolsSettings::default(),
        with_bin.to_str().unwrap(),
    );
    assert_eq!(found.formatters[0].program, bin.path().join("prettier"));

    let missing = resolve(
        Path::new("a.ts"),
        root.path(),
        &ToolsSettings::default(),
        empty.path().to_str().unwrap(),
    );
    assert!(missing.formatters.is_empty());
    assert_eq!(missing.warnings.len(), 1);
}

#[test]
fn node_modules_binary_wins_over_path() {
    let root = project(&[".prettierrc"], &["prettier"]);
    let bin = tempfile::tempdir().expect("tempdir");
    fs::write(bin.path().join("prettier"), "#!/bin/sh\n").unwrap();
    let set = resolve(
        Path::new("a.ts"),
        root.path(),
        &ToolsSettings::default(),
        bin.path().to_str().unwrap(),
    );
    assert_eq!(
        set.formatters[0].program,
        root.path()
            .join("node_modules")
            .join(".bin")
            .join("prettier")
    );
}

#[test]
fn user_settings_replace_detection_for_that_language() {
    let root = project(
        &[".prettierrc", "eslint.config.js"],
        &["prettier", "eslint"],
    );
    let mut settings = ToolsSettings::default();
    settings.languages.insert(
        "typescript".to_string(),
        LanguageTools {
            formatters: vec![ToolSpec::Name("eslint-fix".to_string())],
            linters: vec![],
        },
    );
    let set = resolve(Path::new("a.ts"), root.path(), &settings, NO_PATH);
    assert_eq!(names(&set.formatters), ["eslint-fix"]);
    assert!(set.linters.is_empty(), "empty list disables linting");

    // Other languages still use detection.
    let js = resolve(Path::new("a.js"), root.path(), &settings, NO_PATH);
    assert_eq!(names(&js.formatters), ["prettier", "eslint-fix"]);
}

#[test]
fn project_file_wins_over_user_settings() {
    let root = project(&[".prettierrc"], &["prettier", "eslint"]);
    fs::create_dir_all(root.path().join(".coconut")).unwrap();
    fs::write(
        root.path().join(PROJECT_FILE),
        r#"
[typescript]
formatters = [{ tool = "eslint-fix", env = { LINT_ALL = "1" } }]
linters = ["eslint"]
"#,
    )
    .unwrap();
    let mut user = ToolsSettings::default();
    user.languages.insert(
        "typescript".to_string(),
        LanguageTools {
            formatters: vec![ToolSpec::Name("prettier".to_string())],
            linters: vec![],
        },
    );

    let set = resolve(Path::new("a.ts"), root.path(), &user, NO_PATH);
    assert_eq!(names(&set.formatters), ["eslint-fix"]);
    assert_eq!(set.formatters[0].env, env("LINT_ALL", "1"));
    assert_eq!(names(&set.linters), ["eslint"]);
    assert!(set.warnings.is_empty());

    // Languages the project file does not mention fall through to user settings, then detection.
    let md = resolve(Path::new("README.md"), root.path(), &user, NO_PATH);
    assert_eq!(names(&md.formatters), ["prettier"]);
}

#[test]
fn malformed_project_file_is_a_warning_and_falls_back() {
    let root = project(&[".prettierrc"], &["prettier"]);
    fs::create_dir_all(root.path().join(".coconut")).unwrap();
    fs::write(root.path().join(PROJECT_FILE), "this = [is not valid").unwrap();
    let set = resolve(
        Path::new("a.ts"),
        root.path(),
        &ToolsSettings::default(),
        NO_PATH,
    );
    assert_eq!(names(&set.formatters), ["prettier"]);
    assert_eq!(set.warnings.len(), 1);
    assert!(set.warnings[0].contains("tools.toml"));
}

#[test]
fn unknown_builtin_in_settings_is_a_warning() {
    let root = project(&[], &[]);
    let mut settings = ToolsSettings::default();
    settings.languages.insert(
        "javascript".to_string(),
        LanguageTools {
            formatters: vec![ToolSpec::Name("biome".to_string())],
            linters: vec![],
        },
    );
    let set = resolve(Path::new("a.js"), root.path(), &settings, NO_PATH);
    assert!(set.formatters.is_empty());
    assert_eq!(set.warnings.len(), 1);
}

#[test]
fn custom_command_with_explicit_path() {
    let root = project(&[], &[]);
    let script = root.path().join("fmt.sh");
    fs::write(&script, "#!/bin/sh\ncat\n").unwrap();
    let mut settings = ToolsSettings::default();
    settings.languages.insert(
        "json".to_string(),
        LanguageTools {
            formatters: vec![ToolSpec::Command {
                command: script.to_string_lossy().into_owned(),
                args: vec!["--path".to_string(), "{file}".to_string()],
                stdin: true,
                output: OutputFormat::Text,
                env: Default::default(),
            }],
            linters: vec![],
        },
    );
    let set = resolve(Path::new("data.json"), root.path(), &settings, NO_PATH);
    assert_eq!(set.formatters.len(), 1);
    let invocation = set.formatters[0].invocation(Path::new("/p/data.json"), root.path());
    assert_eq!(invocation.program, script);
    assert_eq!(invocation.args, ["--path", "/p/data.json"]);
    assert!(invocation.stdin);
    assert_eq!(invocation.cwd, root.path());
}

#[test]
fn builtin_with_env_reaches_the_invocation() {
    let root = project(&["eslint.config.js"], &["eslint"]);
    let mut settings = ToolsSettings::default();
    settings.languages.insert(
        "typescript".to_string(),
        LanguageTools {
            formatters: vec![ToolSpec::Builtin {
                tool: "eslint-fix".to_string(),
                env: env("LINT_ALL", "1"),
            }],
            linters: vec![],
        },
    );
    let set = resolve(Path::new("a.ts"), root.path(), &settings, NO_PATH);
    let invocation = set.formatters[0].invocation(Path::new("/repo/a.ts"), root.path());
    assert_eq!(invocation.tool_name, "eslint-fix");
    assert_eq!(
        invocation.env.get("LINT_ALL").map(String::as_str),
        Some("1")
    );
    assert!(invocation.args.contains(&"--fix-dry-run".to_string()));
}

#[test]
fn invocation_substitutes_file_and_keeps_exit_codes() {
    let root = project(&["eslint.config.js"], &["eslint"]);
    let set = resolve(
        Path::new("a.js"),
        root.path(),
        &ToolsSettings::default(),
        NO_PATH,
    );
    let lint = set.linters[0].invocation(Path::new("/repo/a.js"), root.path());
    assert_eq!(lint.tool_name, "eslint");
    assert_eq!(
        lint.args,
        [
            "--format",
            "json",
            "--stdin",
            "--stdin-filename",
            "/repo/a.js"
        ]
    );
    assert_eq!(lint.ok_exit_codes, [0, 1]);
    assert_eq!(lint.output, OutputFormat::EslintJson);
}
