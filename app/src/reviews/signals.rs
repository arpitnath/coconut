use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::{Chunk, Signal};

const DEFAULT_SENSITIVE: [&str; 15] = [
    "auth", "secur", "permission", "billing", "payment", "licen", "migrat", "secret", "token",
    "crypt", "password", ".github/workflows", "dockerfile", "infra", "deploy",
];

const WINDOW: usize = 5;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static pattern")
}

static TEST_RE: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(it|test|describe|expect|assert[A-Za-z]*)\s*\("));
static MANIFEST_RE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)(^|/)(package\.json|pyproject\.toml|requirements[^/]*\.txt|go\.mod|cargo\.toml|gemfile|composer\.json)$")
});
static DEP_RES: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    [
        re(r#"^\s*"[@\w./-]+":\s*"[^"]+""#),
        re(r"^\s*[\w.-]+\s*(==|>=|~=|\^|@)"),
        re(r"^\s+[\w./-]+\s+v?\d"),
    ]
});
static TODO_RE: LazyLock<Regex> = LazyLock::new(|| re(r"\b(TODO|FIXME|XXX|HACK)\b"));
static DIFF_HEAD: LazyLock<Regex> = LazyLock::new(|| re(r"^diff --git a/(.+?) b/(.+)$"));

pub struct Owner {
    re: Regex,
    owners: Vec<String>,
}

/// Default terms plus the review project's `[review] sensitive`.
pub fn sensitive_terms(extra: &[String]) -> Vec<String> {
    DEFAULT_SENSITIVE
        .iter()
        .map(|term| term.to_string())
        .chain(extra.iter().cloned())
        .collect()
}

pub fn parse_codeowners(source: &str) -> Vec<Owner> {
    let mut rules = Vec::new();
    for raw in source.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(pattern) = parts.next() else {
            continue;
        };
        let owners: Vec<String> = parts.map(str::to_string).collect();
        if owners.is_empty() {
            continue;
        }
        let anchored = pattern.starts_with('/');
        let pattern = pattern.strip_prefix('/').unwrap_or(pattern);
        let dir_only = pattern.ends_with('/');
        let pattern = pattern.strip_suffix('/').unwrap_or(pattern);
        let body = pattern
            .split("**")
            .map(|seg| {
                seg.split('*')
                    .map(|part| {
                        part.chars().fold(String::new(), |mut out, c| {
                            if ".+?^${}()|[]\\".contains(c) {
                                out.push('\\');
                            }
                            out.push(c);
                            out
                        })
                    })
                    .collect::<Vec<_>>()
                    .join("[^/]*")
            })
            .collect::<Vec<_>>()
            .join(".*");
        let source = format!(
            "{}{}{}",
            if anchored { "^" } else { "(^|/)" },
            body,
            if dir_only { "/" } else { "(/|$)" }
        );
        if let Ok(re) = Regex::new(&source) {
            rules.push(Owner { re, owners });
        }
    }
    rules
}

pub fn read_codeowners(dir: &Path) -> Vec<Owner> {
    ["CODEOWNERS", ".github/CODEOWNERS", "docs/CODEOWNERS"]
        .iter()
        .find_map(|name| std::fs::read_to_string(dir.join(name)).ok())
        .map(|source| parse_codeowners(&source))
        .unwrap_or_default()
}

/// Per-file lines of a unified diff, in diff order.
fn split_diff(diff: &str) -> Vec<(String, Vec<&str>)> {
    let mut out: Vec<(String, Vec<&str>)> = Vec::new();
    for line in diff.split('\n') {
        if let Some(caps) = DIFF_HEAD.captures(line) {
            out.push((caps[2].to_string(), Vec::new()));
        } else if let Some((_, lines)) = out.last_mut() {
            lines.push(line);
        }
    }
    out
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

pub fn compute(
    diff: &str,
    chunks: &[Chunk],
    sensitive: &[String],
    owners: &[Owner],
) -> HashMap<String, Vec<Signal>> {
    let mut out: HashMap<String, Vec<Signal>> = HashMap::new();
    let mut add = |path: &str, kind: &str, note: String| {
        out.entry(path.to_string()).or_default().push(Signal {
            kind: kind.to_string(),
            note,
        });
    };

    let mut commits_per: HashMap<&str, HashSet<&str>> = HashMap::new();
    let mut first_seen: Vec<&str> = Vec::new();
    for chunk in chunks {
        let shas = commits_per.entry(&chunk.path).or_default();
        if shas.is_empty() {
            first_seen.push(&chunk.path);
        }
        shas.insert(&chunk.sha);
    }
    for path in first_seen {
        let count = commits_per[path].len();
        if count > 1 {
            add(path, "rewritten", format!("touched by {count} commits in this PR"));
        }
    }

    let mut windows: Vec<(String, Vec<String>)> = Vec::new();
    let mut window_index: HashMap<String, usize> = HashMap::new();
    for (path, lines) in split_diff(diff) {
        let added: Vec<&str> = lines
            .iter()
            .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
            .map(|l| &l[1..])
            .collect();
        let removed: Vec<&str> = lines
            .iter()
            .filter(|l| l.starts_with('-') && !l.starts_with("---"))
            .map(|l| &l[1..])
            .collect();
        let lower = path.to_lowercase();

        let count = |lines: &[&str]| lines.iter().filter(|l| TEST_RE.is_match(l)).count();
        let lost = count(&removed) as i64 - count(&added) as i64;
        if lost > 0 {
            add(
                &path,
                "tests",
                format!("{lost} test or assertion line{} removed", plural(lost as usize)),
            );
        }

        if MANIFEST_RE.is_match(&lower) {
            let deps = added
                .iter()
                .filter(|l| DEP_RES.iter().any(|re| re.is_match(l)))
                .count();
            if deps > 0 {
                add(&path, "deps", format!("{deps} dependency line{} added", plural(deps)));
            }
        }

        let todos = added.iter().filter(|l| TODO_RE.is_match(l)).count();
        if todos > 0 {
            add(&path, "todo", format!("{todos} TODO or FIXME added"));
        }

        let norm: Vec<String> = added
            .iter()
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|l| l.chars().count() > 12)
            .collect();
        for window in norm.windows(WINDOW) {
            let key = window.join("\n");
            let index = *window_index.entry(key.clone()).or_insert_with(|| {
                windows.push((key, Vec::new()));
                windows.len() - 1
            });
            if !windows[index].1.contains(&path) {
                windows[index].1.push(path.clone());
            }
        }

        if let Some(hit) = sensitive.iter().find(|t| lower.contains(&t.to_lowercase())) {
            add(&path, "sensitive", format!("path matches \"{hit}\""));
        }

        if let Some(rule) = owners.iter().rev().find(|rule| rule.re.is_match(&path)) {
            add(&path, "owners", rule.owners.join(" "));
        }
    }

    let mut dup_paths: Vec<(String, Vec<String>)> = Vec::new();
    for (_, paths) in &windows {
        if paths.len() < 2 {
            continue;
        }
        for path in paths {
            let at = match dup_paths.iter().position(|(p, _)| p == path) {
                Some(at) => at,
                None => {
                    dup_paths.push((path.clone(), Vec::new()));
                    dup_paths.len() - 1
                }
            };
            for other in paths.iter().filter(|other| *other != path) {
                if !dup_paths[at].1.contains(other) {
                    dup_paths[at].1.push(other.clone());
                }
            }
        }
    }
    for (path, others) in dup_paths {
        let shown: Vec<&str> = others.iter().take(3).map(String::as_str).collect();
        add(&path, "dup", format!("same block also added in {}", shown.join(", ")));
    }
    out
}

/// The tree's badge for a signal; owners get none there.
pub fn glyph(kind: &str) -> Option<&'static str> {
    match kind {
        "rewritten" => Some("\u{21bb}"),
        "tests" => Some("\u{2212}t"),
        "deps" => Some("+dep"),
        "todo" => Some("todo"),
        "dup" => Some("="),
        "sensitive" => Some("!"),
        _ => None,
    }
}

/// The signals line's text for one signal; owners shrink to two names and a count.
pub fn line_note(signal: &Signal) -> String {
    if signal.kind != "owners" {
        return signal.note.clone();
    }
    let names: Vec<&str> = signal.note.split(' ').collect();
    let mut note = names.iter().take(2).copied().collect::<Vec<_>>().join(" ");
    if names.len() > 2 {
        note.push_str(&format!(" +{}", names.len() - 2));
    }
    note
}

#[cfg(test)]
#[path = "signals_tests.rs"]
mod tests;
