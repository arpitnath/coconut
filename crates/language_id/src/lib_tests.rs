use std::path::Path;

use super::LanguageId;

#[test]
fn maps_extensions_including_variants() {
    assert_eq!(
        LanguageId::from_path(Path::new("a/b.ts")),
        Some(LanguageId::TypeScript)
    );
    assert_eq!(
        LanguageId::from_path(Path::new("x.mts")),
        Some(LanguageId::TypeScript)
    );
    assert_eq!(
        LanguageId::from_path(Path::new("x.cjs")),
        Some(LanguageId::JavaScript)
    );
    assert_eq!(
        LanguageId::from_path(Path::new("x.pyi")),
        Some(LanguageId::Python)
    );
    assert_eq!(
        LanguageId::from_path(Path::new("x.h++")),
        Some(LanguageId::Cpp)
    );
    assert_eq!(
        LanguageId::from_path(Path::new("x.h")),
        Some(LanguageId::Cpp)
    );
    assert_eq!(
        LanguageId::from_path(Path::new("README.md")),
        Some(LanguageId::Markdown)
    );
    assert_eq!(
        LanguageId::from_path(Path::new("index.htm")),
        Some(LanguageId::Html)
    );
    assert_eq!(
        LanguageId::from_path(Path::new("x.zsh")),
        Some(LanguageId::Shell)
    );
    assert_eq!(
        LanguageId::from_path(Path::new("init.lua")),
        Some(LanguageId::Lua)
    );
    assert_eq!(LanguageId::from_path(Path::new("Makefile")), None);
    assert_eq!(LanguageId::from_path(Path::new("x.unknown")), None);
}

#[test]
fn ids_round_trip_and_are_unique() {
    let mut seen = std::collections::HashSet::new();
    for language in LanguageId::ALL {
        assert_eq!(LanguageId::from_id(language.as_str()), Some(language));
        assert!(
            seen.insert(language.as_str()),
            "duplicate id {}",
            language.as_str()
        );
    }
    assert_eq!(LanguageId::from_id("brainfuck"), None);
}

#[test]
fn grammar_names_differ_only_where_the_registry_does() {
    assert_eq!(LanguageId::Go.grammar_name(), "golang");
    assert_eq!(LanguageId::TypeScriptReact.grammar_name(), "tsx");
    assert_eq!(LanguageId::JavaScriptReact.grammar_name(), "jsx");
    assert_eq!(LanguageId::Rust.grammar_name(), "rust");
    assert_eq!(LanguageId::Shell.grammar_name(), "shell");
}
