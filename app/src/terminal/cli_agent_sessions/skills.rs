use std::path::PathBuf;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkillProvider {
    Warp,
    Agents,
    Claude,
    Codex,
    Cursor,
    Gemini,
    Copilot,
    Droid,
    Github,
    OpenCode,
    Kiro,
}

pub struct SkillProviderDefinition {
    pub provider: SkillProvider,
    pub skills_path: PathBuf,
}

pub static SKILL_PROVIDER_DEFINITIONS: LazyLock<Vec<SkillProviderDefinition>> =
    LazyLock::new(|| {
        [
            (SkillProvider::Agents, ".agents"),
            (SkillProvider::Warp, ".warp"),
            (SkillProvider::Claude, ".claude"),
            (SkillProvider::Codex, ".codex"),
            (SkillProvider::Cursor, ".cursor"),
            (SkillProvider::Gemini, ".gemini"),
            (SkillProvider::Copilot, ".copilot"),
            (SkillProvider::Droid, ".factory"),
            (SkillProvider::Github, ".github"),
            (SkillProvider::OpenCode, ".opencode"),
            (SkillProvider::Kiro, ".kiro"),
        ]
        .into_iter()
        .map(|(provider, dir)| SkillProviderDefinition {
            provider,
            skills_path: PathBuf::from(dir).join("skills"),
        })
        .collect()
    });
