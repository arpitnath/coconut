use std::collections::BTreeMap;

use super::{LanguageTools, ToolSpec, ToolsSettings};
use crate::tool::OutputFormat;

#[test]
fn parses_names_builtins_with_env_and_commands() {
    let json = r#"{
        "languages": {
            "typescript": {
                "formatters": [
                    "prettier",
                    {"tool": "eslint-fix", "env": {"LINT_ALL": "1"}},
                    {"command": "biome", "args": ["format", "--stdin-file-path", "{file}"]}
                ],
                "linters": []
            }
        }
    }"#;
    let settings: ToolsSettings = serde_json::from_str(json).unwrap();
    let ts = &settings.languages["typescript"];
    assert_eq!(ts.formatters.len(), 3);
    assert_eq!(ts.formatters[0], ToolSpec::Name("prettier".to_string()));
    assert_eq!(
        ts.formatters[1],
        ToolSpec::Builtin {
            tool: "eslint-fix".to_string(),
            env: BTreeMap::from([("LINT_ALL".to_string(), "1".to_string())]),
        }
    );
    match &ts.formatters[2] {
        ToolSpec::Command {
            command,
            args,
            stdin,
            output,
            env,
        } => {
            assert_eq!(command, "biome");
            assert_eq!(args.len(), 3);
            assert!(*stdin, "stdin defaults to true");
            assert_eq!(*output, OutputFormat::Text, "output defaults to text");
            assert!(env.is_empty());
        }
        other => panic!("expected command, got {other:?}"),
    }
    assert!(ts.linters.is_empty());
}

#[test]
fn missing_fields_default_to_empty() {
    let settings: ToolsSettings = serde_json::from_str("{}").unwrap();
    assert!(settings.languages.is_empty());
    let lang: LanguageTools = serde_json::from_str("{}").unwrap();
    assert!(lang.formatters.is_empty() && lang.linters.is_empty());
}

#[test]
fn round_trips() {
    let mut settings = ToolsSettings::default();
    settings.languages.insert(
        "json".to_string(),
        LanguageTools {
            formatters: vec![
                ToolSpec::Name("prettier".to_string()),
                ToolSpec::Builtin {
                    tool: "eslint-fix".to_string(),
                    env: BTreeMap::from([("LINT_ALL".to_string(), "1".to_string())]),
                },
            ],
            linters: vec![],
        },
    );
    let json = serde_json::to_string(&settings).unwrap();
    let back: ToolsSettings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, settings);
}
