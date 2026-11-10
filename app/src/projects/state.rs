use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use chrono::{DateTime, Utc};

use super::ProjectId;

/// Slug to the time the project was last opened, kept outside the project files.
pub(super) type LastOpened = BTreeMap<String, DateTime<Utc>>;

pub(super) fn state_path(config_dir: &Path) -> PathBuf {
    config_dir.join(".state.json")
}

pub(super) fn load(config_dir: &Path) -> LastOpened {
    let path = state_path(config_dir);
    let Ok(source) = std::fs::read_to_string(&path) else {
        return LastOpened::new();
    };
    serde_json::from_str(&source).unwrap_or_else(|err| {
        log::warn!("Ignoring invalid project state {path:?}: {err}");
        LastOpened::new()
    })
}

pub(super) fn save(config_dir: &Path, last_opened: &LastOpened) -> Result<()> {
    std::fs::create_dir_all(config_dir).with_context(|| format!("creating {config_dir:?}"))?;
    let path = state_path(config_dir);
    std::fs::write(&path, serde_json::to_string_pretty(last_opened)?)
        .with_context(|| format!("writing {path:?}"))
}

/// Most recently opened first; never-opened projects last, in their original order.
pub(super) fn sort_by_last_opened<T>(items: &mut [(&ProjectId, T)], last_opened: &LastOpened) {
    items.sort_by_key(|(id, _)| std::cmp::Reverse(last_opened.get(id.as_str()).copied()));
}

/// "just now", "5 min ago", "2 h ago", "yesterday", "3 days ago", then the date.
pub fn format_last_opened(then: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let elapsed = now.signed_duration_since(then);
    match elapsed.num_minutes() {
        ..1 => "just now".to_string(),
        minutes @ 1..60 => format!("{minutes} min ago"),
        _ => match elapsed.num_hours() {
            hours @ ..24 => format!("{hours} h ago"),
            24..48 => "yesterday".to_string(),
            _ if elapsed.num_days() < 7 => format!("{} days ago", elapsed.num_days()),
            _ => then.format("%b %-d, %Y").to_string(),
        },
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
