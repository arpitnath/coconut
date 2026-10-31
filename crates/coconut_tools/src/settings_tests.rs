use super::{LanguageTools, ToolSpec, ToolsSettings};
use crate::tool::OutputFormat;

#[test]
fn parses_builtin_names_and_commands() {
    let json = r#"{
        "languages": {
            "typescript": {
                "formatters": ["prettier", {"command": "biome", "args": ["format", "--stdin-file-path", "{file}"]}],
                "linters": []
            }
        }
    }"#;
    let settings: ToolsSettings = serde_json::from_str(json).unwrap();
    let ts = &settings.languages["typescript"];
    assert_eq!(ts.formatters.len(), 2);
    assert_eq!(ts.formatters[0], ToolSpec::Builtin("prettier".to_string()));
    match &ts.formatters[1] {
        ToolSpec::Command {
            command,
            args,
            stdin,
            output,
        } => {
            assert_eq!(command, "biome");
            assert_eq!(args.len(), 3);
            assert!(*stdin, "stdin defaults to true");
            assert_eq!(*output, OutputFormat::Text, "output defaults to text");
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
            formatters: vec![ToolSpec::Builtin("prettier".to_string())],
            linters: vec![],
        },
    );
    let json = serde_json::to_string(&settings).unwrap();
    let back: ToolsSettings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, settings);
}
