use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use super::*;
use crate::reviews::Review;

fn pr() -> PrRef {
    PrRef::parse("https://github.com/o/r/pull/7").unwrap()
}

fn doubt() -> Doubt {
    Doubt::new(
        "src/a.rs".to_string(),
        (3, 5),
        " why? ".to_string(),
        "let a = 1;".to_string(),
        "0123456789abcdef".to_string(),
    )
}

#[test]
fn composes_the_message_with_the_marker() {
    let d = doubt();
    assert_eq!(d.place(), "src/a.rs:3-5");
    assert_eq!(place("x", 4, 4), "x:4");
    assert_eq!(
        d.message(&pr()),
        format!(
            "Review comment on src/a.rs:3-5 (PR #7 o/r, head 0123456) {}\n```\nlet a = 1;\n```\nwhy?",
            d.marker
        )
    );
    assert_eq!(base36(0), "0");
    assert_eq!(base36(36 * 36 + 35), "10z");
}

#[test]
fn store_keeps_doubts_per_review() {
    let dir = tempfile::tempdir().unwrap();
    let store = ReviewStore::at(&dir.path().join("trail.sqlite")).unwrap();
    let review = Review {
        pr: pr(),
        title: String::new(),
        author: String::new(),
        body: String::new(),
        base_ref: "main".to_string(),
        head_sha: "h".to_string(),
        base_sha: "b".to_string(),
        prev_head_sha: None,
        dir: PathBuf::new(),
        commits: Vec::new(),
        chunks: Vec::new(),
        files: Vec::new(),
        read_files: HashMap::new(),
        changed_since: HashSet::new(),
        signals: HashMap::new(),
    };
    store.save(&review).unwrap();
    let mut d = doubt();
    store.save_doubt(&review.pr, &d).unwrap();
    d.answer = "because".to_string();
    d.done = true;
    store.save_doubt(&review.pr, &d).unwrap();
    let loaded = store.doubts(&review.pr);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].answer, "because");
    assert_eq!(loaded[0].id, d.id);
    store.save(&review).unwrap();
    assert_eq!(store.doubts(&review.pr).len(), 1);

    let note = Entry::by_user(
        "n1".to_string(),
        "src/b.rs".to_string(),
        (2, 2),
        "h".to_string(),
        "nit".to_string(),
        String::new(),
    );
    store.save_entry(&review.pr, &note).unwrap();
    store.save_entry(&review.pr, &Entry::ask(&d)).unwrap();
    store.save_entry(&review.pr, &Entry::answer(&d)).unwrap();
    let thread = store.entries(&review.pr);
    assert_eq!(thread.len(), 3);
    let answer = thread.iter().find(|e| e.is_agent()).unwrap();
    assert_eq!(answer.reply_to.as_deref(), Some(d.id.as_str()));
    assert_eq!(answer.body, "because");
    store.delete_entry(&review.pr, "n1").unwrap();
    assert_eq!(store.entries(&review.pr).len(), 2);
}

#[test]
fn reads_the_answer_to_the_marked_turn() {
    let transcript = [
        r#"{"type":"user","message":{"content":"earlier"}}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"old"}]}}"#,
        r#"{"type":"user","message":{"content":"Review comment on a.rs:1 [doubt k1]\nwhy?"}}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read"}]}}"#,
        r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"x"}]}}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Because "}]}}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"it is."}]}}"#,
        "{\"type\":\"assistant\"",
    ]
    .join("\n");
    assert_eq!(
        answer_to(&transcript, "[doubt k1]"),
        Some(("Because \n\nit is.".to_string(), false))
    );
    let ended = format!(
        "{transcript}\n{}",
        r#"{"type":"system","subtype":"turn_duration"}"#
    );
    assert_eq!(
        answer_to(&ended, "[doubt k1]").map(|(_, done)| done),
        Some(true)
    );
    let next = format!(
        "{transcript}\n{}",
        r#"{"type":"user","message":{"content":"thanks"}}"#
    );
    assert_eq!(
        answer_to(&next, "[doubt k1]").map(|(_, done)| done),
        Some(true)
    );
    assert_eq!(answer_to(&transcript, "[doubt nope]"), None);
}

#[test]
fn places_sessions_against_the_pr() {
    let checkout = crate::reviews::reviews_root().unwrap().join("o-r-7");
    assert_eq!(relation(&checkout, &checkout, &pr()), Relation::ThisPr);
    let other = crate::reviews::reviews_root().unwrap().join("o-r-12");
    assert_eq!(relation(&other, &checkout, &pr()), Relation::OtherPr);
    let docs = crate::reviews::reviews_root().unwrap().join("o-r-docs-3");
    assert_eq!(relation(&docs, &checkout, &pr()), Relation::Other);

    let clone = tempfile::tempdir().unwrap();
    std::fs::create_dir(clone.path().join(".git")).unwrap();
    std::fs::write(
        clone.path().join(".git/config"),
        "[remote \"origin\"]\n\turl = git@github.com:O/R.git\n",
    )
    .unwrap();
    assert_eq!(relation(clone.path(), &checkout, &pr()), Relation::Clone);
    assert_eq!(
        project_dir(Path::new("/a/b.c"))
            .unwrap()
            .file_name()
            .unwrap(),
        "-a-b-c"
    );
}
