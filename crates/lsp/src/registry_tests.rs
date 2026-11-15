use std::fs;

use super::*;

#[test]
fn every_built_in_manifest_parses() {
    for (file, source) in BUILT_IN_MANIFESTS {
        let manifest = ServerManifest::parse(source, Origin::BuiltIn)
            .unwrap_or_else(|e| panic!("{file}: {e:#}"));
        assert_eq!(format!("{}.toml", manifest.id), *file);
        assert!(!manifest.languages.is_empty(), "{file} has no languages");
    }
    assert_eq!(
        ServerRegistry::built_in().servers().len(),
        BUILT_IN_MANIFESTS.len()
    );
}

#[test]
fn built_ins_keep_todays_commands() {
    let registry = ServerRegistry::built_in();
    let pyright = registry.get("pyright").unwrap();
    assert_eq!(pyright.command, "pyright-langserver");
    assert_eq!(pyright.args, ["--stdio"]);
    assert_eq!(
        pyright.install,
        Install::Npm {
            packages: vec!["pyright@1.1.414".to_string()]
        }
    );
    let typescript = registry.get("typescript-language-server").unwrap();
    assert_eq!(
        typescript.languages,
        [
            LanguageId::TypeScript,
            LanguageId::TypeScriptReact,
            LanguageId::JavaScript,
            LanguageId::JavaScriptReact
        ]
    );
    assert!(matches!(
        registry.get("gopls").unwrap().install,
        Install::GoInstall { .. }
    ));
    assert!(matches!(
        registry.get("clangd").unwrap().install,
        Install::GithubRelease { .. }
    ));
    assert_eq!(
        registry.get("rust-analyzer").unwrap().args,
        Vec::<String>::new()
    );
}

#[test]
fn user_manifest_overrides_by_id() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("my-pyright.toml"),
        r#"
id = "pyright"
name = "Pyright (mine)"
languages = ["python"]
command = "pyright-langserver"
args = ["--stdio", "--verbose"]
"#,
    )
    .unwrap();

    let registry = ServerRegistry::load(Some(dir.path()));
    let pyright = registry.get("pyright").unwrap();
    assert_eq!(pyright.args, ["--stdio", "--verbose"]);
    assert_eq!(pyright.install, Install::PathOnly { hint: None });
    assert_eq!(
        pyright.origin,
        Origin::User(dir.path().join("my-pyright.toml"))
    );
    assert_eq!(
        registry.servers().len(),
        ServerRegistry::built_in().servers().len()
    );
}

#[test]
fn invalid_user_manifest_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("broken.toml"), "id = \"x\"\nlanguages = [").unwrap();
    fs::write(
        dir.path().join("unknown-language.toml"),
        "id = \"y\"\nname = \"y\"\nlanguages = [\"cobol\"]\ncommand = \"y\"\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("good.toml"),
        "id = \"z\"\nname = \"z\"\nlanguages = [\"go\"]\ncommand = \"z\"\npriority = 20\n",
    )
    .unwrap();

    let registry = ServerRegistry::load(Some(dir.path()));
    assert!(registry.get("x").is_none());
    assert!(registry.get("y").is_none());
    let go: Vec<_> = registry
        .servers_for(LanguageId::Go)
        .into_iter()
        .map(|s| s.id.as_str())
        .collect();
    assert_eq!(go, ["z", "gopls"]);
}

#[test]
fn legacy_enum_names_deserialize_to_ids() {
    for (legacy, id) in [
        ("RustAnalyzer", "rust-analyzer"),
        ("GoPls", "gopls"),
        ("Pyright", "pyright"),
        ("TypeScriptLanguageServer", "typescript-language-server"),
        ("Clangd", "clangd"),
    ] {
        let parsed: ServerId = serde_json::from_str(&format!("\"{legacy}\"")).unwrap();
        assert_eq!(parsed.as_str(), id);
        assert_eq!(parsed.legacy_name(), Some(legacy));
        assert_eq!(serde_json::to_string(&parsed).unwrap(), format!("\"{id}\""));
        let round_trip: ServerId = serde_json::from_str(&format!("\"{id}\"")).unwrap();
        assert_eq!(round_trip, parsed);
        assert!(ServerRegistry::built_in().get(id).is_some());
    }
    assert_eq!(ServerId::new("ruff").legacy_name(), None);
}

#[test]
fn language_names_dedupe_variants() {
    assert_eq!(
        ServerId::new("typescript-language-server").language_name(),
        "TypeScript/JavaScript"
    );
    assert_eq!(ServerId::new("clangd").language_name(), "C/C++");
    assert!(ServerId::new("no-such-server").languages().is_empty());
}

#[test]
fn user_settings_merge_over_manifest_defaults() {
    let registry = ServerRegistry::built_in();
    let css = registry.get("vscode-css-language-server").unwrap();
    assert_eq!(
        css.settings_with(serde_json::Value::Null),
        serde_json::json!({ "css": { "validate": true } })
    );
    assert_eq!(
        css.settings_with(serde_json::json!({ "css": { "lint": { "zeroUnits": "warning" } } })),
        serde_json::json!({ "css": { "validate": true, "lint": { "zeroUnits": "warning" } } })
    );
}

#[test]
fn new_languages_have_servers() {
    let registry = ServerRegistry::built_in();
    let first = |language| registry.servers_for(language).first().map(|s| s.id.clone());
    assert_eq!(
        first(LanguageId::Json).as_deref(),
        Some("vscode-json-language-server")
    );
    assert_eq!(
        first(LanguageId::Html).as_deref(),
        Some("vscode-html-language-server")
    );
    assert_eq!(
        first(LanguageId::Shell).as_deref(),
        Some("bash-language-server")
    );
    assert_eq!(
        first(LanguageId::Lua).as_deref(),
        Some("lua-language-server")
    );
    let python: Vec<_> = registry
        .servers_for(LanguageId::Python)
        .into_iter()
        .map(|s| s.id.as_str())
        .collect();
    assert_eq!(python, ["pyright", "ruff"]);
}
