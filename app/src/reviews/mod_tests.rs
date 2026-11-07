use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use super::git::{parse_commits, parse_name_status, parse_numstat, parse_pr_files};
use super::*;

#[test]
fn parses_pr_urls() {
    let pr = PrRef::parse("https://github.com/usebruno/bruno/pull/9792/files").unwrap();
    assert_eq!(pr.key(), "usebruno-bruno-9792");
    assert_eq!(pr.url(), "https://github.com/usebruno/bruno/pull/9792");
    assert!(PrRef::parse("https://github.com/usebruno/bruno/issues/1").is_none());
    assert!(PrRef::parse("not a url").is_none());
}

#[test]
fn classifies_kinds() {
    assert_eq!(kind_of("package-lock.json"), FileKind::Lock);
    assert_eq!(kind_of("app/Cargo.lock"), FileKind::Lock);
    assert_eq!(kind_of("src/__snapshots__/a.js.snap"), FileKind::Snapshot);
    assert_eq!(kind_of("web/dist/app.js"), FileKind::Generated);
    assert_eq!(kind_of("types/index.d.ts"), FileKind::Generated);
    assert_eq!(kind_of("README.md"), FileKind::Docs);
    assert_eq!(kind_of("docs/guide/setup.html"), FileKind::Docs);
    assert_eq!(kind_of("src/a.test.ts"), FileKind::Test);
    assert_eq!(kind_of("src/a.spec.mjs"), FileKind::Test);
    assert_eq!(kind_of("tests/run.py"), FileKind::Test);
    assert_eq!(kind_of("package.json"), FileKind::Config);
    assert_eq!(kind_of(".github/workflows/ci.yml"), FileKind::Config);
    assert_eq!(kind_of(".husky/pre-commit"), FileKind::Src);
    assert_eq!(kind_of(".gitignore"), FileKind::Config);
    assert_eq!(kind_of("src/main.rs"), FileKind::Src);
}

fn file(path: &str, ws_only: bool) -> PrFile {
    PrFile {
        path: path.to_string(),
        old_path: None,
        status: "M".to_string(),
        adds: 1,
        dels: 1,
        old_blob: format!("old-{path}"),
        new_blob: format!("new-{path}"),
        kind: kind_of(path),
        ws_only,
    }
}

#[test]
fn orders_for_reading_and_finds_noise() {
    let files = vec![
        file("yarn.lock", false),
        file("src/b.ts", true),
        file("README.md", false),
        file("src/a.test.ts", false),
        file("src/c.ts", false),
    ];
    let order: Vec<&str> = reading_order(&files)
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(
        order,
        ["src/c.ts", "src/b.ts", "src/a.test.ts", "README.md", "yarn.lock"]
    );
    let noise: Vec<&str> = files
        .iter()
        .filter(|f| is_noise(f))
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(noise, ["yarn.lock", "src/b.ts"]);
}

fn chunk(sha: &str, path: &str) -> Chunk {
    Chunk {
        sha: sha.to_string(),
        path: path.to_string(),
        status: "M".to_string(),
        adds: 1,
        dels: 0,
        verdict: Verdict::None,
    }
}

fn review(files: Vec<PrFile>, chunks: Vec<Chunk>) -> Review {
    Review {
        pr: PrRef::parse("https://github.com/o/r/pull/1").unwrap(),
        title: String::new(),
        author: String::new(),
        body: String::new(),
        base_ref: "main".to_string(),
        head_sha: "h".to_string(),
        base_sha: "b".to_string(),
        prev_head_sha: None,
        dir: PathBuf::new(),
        commits: Vec::new(),
        chunks,
        files,
        read_files: HashMap::new(),
        changed_since: HashSet::new(),
        signals: HashMap::new(),
    }
}

#[test]
fn reads_files_when_every_chunk_is_read_and_carries_marks_over() {
    let mut r = review(
        vec![file("a.rs", false), file("b.rs", false)],
        vec![chunk("1", "a.rs"), chunk("2", "a.rs"), chunk("2", "b.rs")],
    );
    r.set_verdict(|c| c.sha == "1", Verdict::Understood);
    assert!(!r.is_read("a.rs"));
    r.set_verdict(|c| c.path == "a.rs" || c.path == "b.rs", Verdict::Understood);
    assert!(r.is_read("a.rs") && r.is_read("b.rs"));

    let prev = r.read_files.clone();
    let mut changed_b = file("b.rs", false);
    changed_b.new_blob = "newer".to_string();
    let mut next = review(
        vec![file("a.rs", false), changed_b],
        vec![chunk("3", "a.rs"), chunk("3", "b.rs")],
    );
    next.carry_over(&prev);
    assert!(next.is_read("a.rs"));
    assert!(!next.is_read("b.rs"));
}

#[test]
fn store_round_trips_and_keeps_verdicts() {
    let dir = tempfile::tempdir().unwrap();
    let store = store::ReviewStore::at(&dir.path().join("trail.sqlite")).unwrap();
    let mut r = review(
        vec![file("a.rs", false), file("b.rs", false)],
        vec![chunk("1", "a.rs"), chunk("1", "b.rs")],
    );
    r.commits = vec![Commit {
        sha: "1".to_string(),
        subject: "s".to_string(),
        author: "a".to_string(),
        parents: vec!["0".to_string()],
    }];
    r.changed_since.insert("b.rs".to_string());
    store.save(&r).unwrap();
    assert_eq!(store.load(&r.pr).unwrap(), r);

    r.set_verdict(|c| c.path == "a.rs", Verdict::Understood);
    store.save_verdicts(&r, |c| c.path == "a.rs").unwrap();
    let loaded = store.load(&r.pr).unwrap();
    assert!(loaded.is_read("a.rs") && !loaded.is_read("b.rs"));
    assert_eq!(loaded.chunks[0].verdict, Verdict::Understood);
    assert_eq!(store.checkouts().len(), 1);
}

#[test]
fn parses_git_output() {
    let commits = parse_commits("aaa\x1ffix it\x1fJo\x1fp1\x1e\nbbb\x1fmerge\x1fJo\x1fp1 p2\x1e\n");
    assert_eq!(commits.len(), 2);
    assert!(!commits[0].is_merge() && commits[1].is_merge());

    let counts = parse_numstat("3\t1\tsrc/a.rs\0-\t-\timg.png\x002\t0\t\0old.rs\0new.rs\0");
    assert_eq!(counts["src/a.rs"], (3, 1));
    assert_eq!(counts["img.png"], (0, 0));
    assert_eq!(counts["new.rs"], (2, 0));

    let names = parse_name_status("M\0src/a.rs\0R090\0old.rs\0new.rs\0", &counts);
    assert_eq!(names.len(), 2);
    assert_eq!((names[1].path.as_str(), names[1].status.as_str()), ("new.rs", "R"));

    let raw = ":100644 100644 o1 n1 M\0src/a.rs\0:100644 100644 o2 n2 R090\0old.rs\0new.rs\0";
    let ws = parse_numstat("0\t0\tsrc/a.rs\0");
    let files = parse_pr_files(raw, &counts, &ws);
    assert_eq!(files.len(), 2);
    assert!(files[0].ws_only);
    assert_eq!(files[1].old_path.as_deref(), Some("old.rs"));
    assert_eq!(files[1].blob_pair(), "o2:n2");
}
