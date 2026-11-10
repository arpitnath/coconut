use std::fs;
use std::path::{Path, PathBuf};

use super::*;

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("target")).unwrap();
    fs::write(root.join(".gitignore"), "target/\n").unwrap();
    fs::write(
        root.join("src/main.rs"),
        "fn main() {\n    let foo = Foo::new();\n    foobar();\n}\n",
    )
    .unwrap();
    fs::write(root.join("src/notes.txt"), "foo.bar and foo\n").unwrap();
    fs::write(root.join("target/out.rs"), "foo in build output\n").unwrap();
    dir
}

fn run(root: &Path, options: SearchOptions) -> Vec<Match> {
    run_with_overlay(root, options, &Overlay::new())
}

fn run_with_overlay(root: &Path, options: SearchOptions, overlay: &Overlay) -> Vec<Match> {
    let (tx, rx) = async_channel::unbounded();
    search_blocking(&options, &[root.to_path_buf()], overlay, &tx).unwrap();
    drop(tx);
    let mut matches: Vec<Match> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    matches.sort_by(|a, b| (&a.file_path, a.line_number).cmp(&(&b.file_path, b.line_number)));
    matches
}

fn pattern(pattern: &str) -> SearchOptions {
    SearchOptions {
        pattern: pattern.to_owned(),
        ..Default::default()
    }
}

fn locations(root: &Path, matches: &[Match]) -> Vec<(PathBuf, u32)> {
    matches
        .iter()
        .map(|m| {
            (
                m.file_path.strip_prefix(root).unwrap().to_path_buf(),
                m.line_number,
            )
        })
        .collect()
}

#[test]
fn literal_and_gitignore() {
    let dir = fixture();
    let matches = run(dir.path(), pattern("foo"));
    assert_eq!(
        locations(dir.path(), &matches),
        vec![
            ("src/main.rs".into(), 2),
            ("src/main.rs".into(), 3),
            ("src/notes.txt".into(), 1),
        ]
    );
    let notes = &matches[2];
    assert_eq!(notes.line_text, "foo.bar and foo");
    let spans: Vec<_> = notes
        .submatches
        .iter()
        .map(|s| (s.byte_start.as_usize(), s.byte_end.as_usize()))
        .collect();
    assert_eq!(spans, vec![(0, 3), (12, 15)]);
}

#[test]
fn literal_escapes_regex_syntax() {
    let dir = fixture();
    let matches = run(dir.path(), pattern("foo.bar"));
    assert_eq!(
        locations(dir.path(), &matches),
        vec![("src/notes.txt".into(), 1)]
    );
}

#[test]
fn regex() {
    let dir = fixture();
    let options = SearchOptions {
        regex: true,
        ..pattern("foo.?bar")
    };
    assert_eq!(
        locations(dir.path(), &run(dir.path(), options)),
        vec![("src/main.rs".into(), 3), ("src/notes.txt".into(), 1)]
    );
}

#[test]
fn smart_case_and_forced_case() {
    let dir = fixture();
    assert_eq!(
        locations(dir.path(), &run(dir.path(), pattern("Foo"))),
        vec![("src/main.rs".into(), 2)]
    );
    let sensitive = SearchOptions {
        case_sensitive: true,
        ..pattern("foo")
    };
    let matches = run(dir.path(), sensitive);
    assert_eq!(matches[0].submatches.len(), 1);
    assert_eq!(matches[0].submatches[0].byte_start.as_usize(), 8);
}

#[test]
fn whole_word() {
    let dir = fixture();
    let options = SearchOptions {
        whole_word: true,
        ..pattern("foobar")
    };
    assert_eq!(
        locations(dir.path(), &run(dir.path(), options)),
        vec![("src/main.rs".into(), 3)]
    );
    let options = SearchOptions {
        whole_word: true,
        case_sensitive: true,
        ..pattern("foo")
    };
    assert_eq!(
        locations(dir.path(), &run(dir.path(), options)),
        vec![("src/main.rs".into(), 2), ("src/notes.txt".into(), 1)]
    );
}

#[test]
fn include_and_exclude_globs() {
    let dir = fixture();
    let include = SearchOptions {
        include: vec!["*.txt".into()],
        ..pattern("foo")
    };
    assert_eq!(
        locations(dir.path(), &run(dir.path(), include)),
        vec![("src/notes.txt".into(), 1)]
    );
    let exclude = SearchOptions {
        exclude: vec!["src/*.txt".into()],
        ..pattern("foo")
    };
    assert_eq!(
        locations(dir.path(), &run(dir.path(), exclude)),
        vec![("src/main.rs".into(), 2), ("src/main.rs".into(), 3)]
    );
}

#[test]
fn overlay_replaces_disk_contents() {
    let dir = fixture();
    let mut overlay = Overlay::new();
    overlay.insert(
        dir.path().join("src/notes.txt"),
        "nothing\nunsaved foo\n".into(),
    );
    let matches = run_with_overlay(dir.path(), pattern("foo"), &overlay);
    assert_eq!(
        locations(dir.path(), &matches),
        vec![
            ("src/main.rs".into(), 2),
            ("src/main.rs".into(), 3),
            ("src/notes.txt".into(), 2),
        ]
    );
    assert_eq!(matches[2].line_text, "unsaved foo");
}

#[test]
fn invalid_regex_is_an_error() {
    let options = SearchOptions {
        regex: true,
        ..pattern("(")
    };
    assert!(search_streaming(options, &[PathBuf::from(".")], Default::default()).is_err());
}

#[test]
fn closing_the_receiver_stops_the_search() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..200 {
        fs::write(dir.path().join(format!("{i}.txt")), "foo\n".repeat(50)).unwrap();
    }
    let (tx, rx) = async_channel::bounded(1);
    let reader = std::thread::spawn(move || {
        rx.recv_blocking().unwrap();
        rx.close();
    });
    let sent = search_blocking(
        &pattern("foo"),
        &[dir.path().to_path_buf()],
        &Overlay::new(),
        &tx,
    )
    .unwrap();
    reader.join().unwrap();
    assert!(sent < 200 * 50, "sent {sent}");
    assert!(sent < 64, "sent {sent}");
}
