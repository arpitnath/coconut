use std::path::Path;

use super::{Language, ToolKind, builtin, builtins};

#[test]
fn language_from_extension() {
    assert_eq!(
        Language::from_path(Path::new("a/b.ts")),
        Some(Language::TypeScript)
    );
    assert_eq!(
        Language::from_path(Path::new("x.cjs")),
        Some(Language::JavaScript)
    );
    assert_eq!(
        Language::from_path(Path::new("x.tsx")),
        Some(Language::TypeScriptReact)
    );
    assert_eq!(
        Language::from_path(Path::new("README.md")),
        Some(Language::Markdown)
    );
    assert_eq!(
        Language::from_path(Path::new("main.rs")),
        Some(Language::Rust)
    );
    assert_eq!(Language::from_path(Path::new("Makefile")), None);
}

#[test]
fn builtin_names_are_unique_per_kind() {
    let mut seen = std::collections::HashSet::new();
    for tool in builtins() {
        assert!(
            seen.insert((tool.name, tool.kind)),
            "duplicate {}",
            tool.name
        );
    }
}

#[test]
fn builtin_lookup_is_by_name_and_kind() {
    assert!(builtin("prettier", ToolKind::Formatter).is_some());
    assert!(builtin("prettier", ToolKind::Linter).is_none());
    assert!(builtin("eslint", ToolKind::Linter).is_some());
    assert!(builtin("eslint-fix", ToolKind::Formatter).is_some());
    assert!(builtin("nope", ToolKind::Formatter).is_none());
}

#[test]
fn every_builtin_substitutes_the_file_path() {
    for tool in builtins() {
        assert!(
            tool.args.contains(&"{file}"),
            "{} has no {{file}} arg",
            tool.name
        );
    }
}
