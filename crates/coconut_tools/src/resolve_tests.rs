use std::fs;
use std::path::Path;

use tempfile::TempDir;

use super::resolve;
use crate::settings::{LanguageTools, ToolSpec, ToolsSettings};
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

fn names(tools: &[super::ResolvedTool]) -> Vec<&str> {
    tools.iter().map(|tool| tool.name.as_str()).collect()
}

#[test]
fn prettier_only_project() {
    let root = project(&[".prettierrc"], &["prettier"]);
    let set = resolve(
        Path::new("src/a.ts"),
        root.path(),
        &ToolsSettings::default(),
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
    );
    assert_eq!(names(&set.formatters), ["prettier"]);
    assert!(set.linters.is_empty());
}

#[test]
fn unknown_language_gets_nothing() {
    let root = project(&[".prettierrc"], &["prettier"]);
    let set = resolve(Path::new("main.rs"), root.path(), &ToolsSettings::default());
    assert!(set.is_empty());
}

#[test]
fn configured_but_missing_binary_is_a_warning() {
    let root = project(&[".prettierrc"], &[]);
    // Only meaningful when no global prettier is on PATH.
    if crate::detect::find_on_path("prettier").is_none() {
        let set = resolve(Path::new("a.ts"), root.path(), &ToolsSettings::default());
        assert!(set.formatters.is_empty());
        assert_eq!(set.warnings.len(), 1);
        assert!(set.warnings[0].contains("prettier"));
    }
}

#[test]
fn settings_replace_detection_for_that_language() {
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
    let set = resolve(Path::new("a.ts"), root.path(), &settings);
    assert_eq!(names(&set.formatters), ["eslint-fix"]);
    assert!(set.linters.is_empty(), "empty list disables linting");

    // Other languages still use detection.
    let js = resolve(Path::new("a.js"), root.path(), &settings);
    assert_eq!(names(&js.formatters), ["prettier", "eslint-fix"]);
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
    let set = resolve(Path::new("a.js"), root.path(), &settings);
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
    let set = resolve(Path::new("data.json"), root.path(), &settings);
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
                env: std::collections::BTreeMap::from([("LINT_ALL".to_string(), "1".to_string())]),
            }],
            linters: vec![],
        },
    );
    let set = resolve(Path::new("a.ts"), root.path(), &settings);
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
    let set = resolve(Path::new("a.js"), root.path(), &ToolsSettings::default());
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
