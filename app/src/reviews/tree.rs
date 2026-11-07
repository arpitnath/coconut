//! The file tree: nested directories, single-child directories collapsed into one row, folders
//! collapsible. In repo mode only the directories holding changes start open.

use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default)]
struct Dir {
    dirs: BTreeMap<String, Dir>,
    files: Vec<String>,
}

fn build(paths: &[String]) -> Dir {
    let mut root = Dir::default();
    for path in paths {
        let mut dir = &mut root;
        let mut segments: Vec<&str> = path.split('/').collect();
        segments.pop();
        for segment in segments {
            dir = dir.dirs.entry(segment.to_string()).or_default();
        }
        dir.files.push(path.clone());
    }
    root
}

/// a/b/c with nothing else inside a or b renders as one row.
fn compress(dir: Dir) -> Dir {
    let dirs = dir
        .dirs
        .into_iter()
        .map(|(mut name, sub)| {
            let mut node = compress(sub);
            while node.files.is_empty() && node.dirs.len() == 1 {
                let (only_name, only) = node.dirs.pop_first().expect("one directory");
                name = format!("{name}/{only_name}");
                node = only;
            }
            (name, node)
        })
        .collect();
    Dir {
        dirs,
        files: dir.files,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowKind {
    Dir {
        name: String,
        open: bool,
        /// Changed files under it, and how many of those are read.
        changed: usize,
        read: usize,
    },
    File {
        path: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// A directory's key ends with '/'; a file's is its path.
    pub key: String,
    pub depth: usize,
    pub kind: RowKind,
}

pub struct Tree {
    root: Dir,
    repo: bool,
    /// Keys of directories holding a changed file.
    changed_dirs: HashSet<String>,
}

impl Tree {
    pub fn new(paths: &[String], changed: &HashSet<&str>, repo: bool) -> Self {
        let root = compress(build(paths));
        let mut changed_dirs = HashSet::new();
        fn walk(dir: &Dir, prefix: &str, changed: &HashSet<&str>, keys: &mut HashSet<String>) -> bool {
            let mut hit = dir.files.iter().any(|file| changed.contains(file.as_str()));
            for (name, sub) in &dir.dirs {
                if walk(sub, &format!("{prefix}{name}/"), changed, keys) {
                    hit = true;
                }
            }
            if hit && !prefix.is_empty() {
                keys.insert(prefix.to_string());
            }
            hit
        }
        walk(&root, "", changed, &mut changed_dirs);
        Self {
            root,
            repo,
            changed_dirs,
        }
    }

    /// The visible rows. `toggled` holds directories flipped from their starting state;
    /// `read` maps a changed file to whether it is read.
    pub fn rows(&self, toggled: &HashSet<String>, read: &HashMap<&str, bool>) -> Vec<Row> {
        let mut rows = Vec::new();
        self.render(&self.root, "", 0, toggled, read, &mut rows);
        rows
    }

    fn render(
        &self,
        dir: &Dir,
        prefix: &str,
        depth: usize,
        toggled: &HashSet<String>,
        read: &HashMap<&str, bool>,
        rows: &mut Vec<Row>,
    ) {
        for (name, sub) in &dir.dirs {
            let key = format!("{prefix}{name}/");
            let starts_open = !self.repo || self.changed_dirs.contains(&key);
            let open = starts_open != toggled.contains(&key);
            let (changed, done) = counts(sub, read);
            rows.push(Row {
                key: key.clone(),
                depth,
                kind: RowKind::Dir {
                    name: name.clone(),
                    open,
                    changed,
                    read: done,
                },
            });
            if open {
                self.render(sub, &key, depth + 1, toggled, read, rows);
            }
        }
        let mut files = dir.files.clone();
        files.sort();
        for path in files {
            rows.push(Row {
                key: path.clone(),
                depth,
                kind: RowKind::File { path },
            });
        }
    }
}

fn counts(dir: &Dir, read: &HashMap<&str, bool>) -> (usize, usize) {
    let mut changed = 0;
    let mut done = 0;
    for file in &dir.files {
        if let Some(is_read) = read.get(file.as_str()) {
            changed += 1;
            done += usize::from(*is_read);
        }
    }
    for sub in dir.dirs.values() {
        let (c, d) = counts(sub, read);
        changed += c;
        done += d;
    }
    (changed, done)
}

/// Subsequence match with a bonus at path boundaries; shorter paths win.
pub fn fuzzy<'a>(query: &str, paths: &'a [String], limit: usize) -> Vec<&'a str> {
    let query: Vec<char> = query
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if query.is_empty() {
        return Vec::new();
    }
    let needle: String = query.iter().collect();
    let mut scored: Vec<(f32, &str)> = Vec::new();
    for path in paths {
        let lower: Vec<char> = path.to_lowercase().chars().collect();
        let mut matched = 0;
        let mut score = 0.;
        let mut last: Option<usize> = None;
        for (i, c) in lower.iter().enumerate() {
            if matched == query.len() {
                break;
            }
            if *c != query[matched] {
                continue;
            }
            let boundary = i == 0 || "/._-".contains(lower[i - 1]);
            score += if boundary {
                3.
            } else if last.is_some_and(|last| last + 1 == i) {
                2.
            } else {
                1.
            };
            last = Some(i);
            matched += 1;
        }
        if matched < query.len() {
            continue;
        }
        let lower: String = lower.into_iter().collect();
        if lower.rsplit('/').next().is_some_and(|base| base.contains(&needle)) {
            score += 5.;
        }
        scored.push((score - path.len() as f32 / 100., path));
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().take(limit).map(|(_, path)| path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapses_single_child_directories_and_folds_repo_mode() {
        let paths: Vec<String> = ["a/b/c/x.rs", "a/b/c/y.rs", "d/z.rs", "top.rs"]
            .iter()
            .map(|p| p.to_string())
            .collect();
        let changed: HashSet<&str> = ["a/b/c/x.rs"].into_iter().collect();
        let read: HashMap<&str, bool> = [("a/b/c/x.rs", true)].into_iter().collect();

        let keys = |rows: Vec<Row>| rows.into_iter().map(|r| r.key).collect::<Vec<_>>();
        let tree = Tree::new(&paths, &changed, false);
        assert_eq!(
            keys(tree.rows(&HashSet::new(), &read)),
            ["a/b/c/", "a/b/c/x.rs", "a/b/c/y.rs", "d/", "d/z.rs", "top.rs"]
        );
        let repo = Tree::new(&paths, &changed, true);
        let rows = repo.rows(&HashSet::new(), &read);
        assert_eq!(
            rows[0].kind,
            RowKind::Dir {
                name: "a/b/c".to_string(),
                open: true,
                changed: 1,
                read: 1
            }
        );
        assert_eq!(keys(rows), ["a/b/c/", "a/b/c/x.rs", "a/b/c/y.rs", "d/", "top.rs"]);
        let toggled: HashSet<String> = ["a/b/c/".to_string()].into_iter().collect();
        assert_eq!(keys(repo.rows(&toggled, &read)), ["a/b/c/", "d/", "top.rs"]);
    }

    #[test]
    fn fuzzy_prefers_file_names() {
        let paths: Vec<String> = ["src/view.rs", "src/reviews/tree.rs", "docs/overview.md"]
            .iter()
            .map(|p| p.to_string())
            .collect();
        assert_eq!(fuzzy("tree", &paths, 5), ["src/reviews/tree.rs"]);
        assert_eq!(fuzzy("view", &paths, 5)[0], "src/view.rs");
    }
}
