use chrono::{Duration, TimeZone, Utc};

use super::{age_fade, inline_text, parse_porcelain, remap, UNCOMMITTED};

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const ZERO: &str = "0000000000000000000000000000000000000000";

fn porcelain() -> String {
    format!(
        "{A} 1 1 2\nauthor Arpit\nauthor-mail <a@b.c>\nauthor-time 1700000000\nauthor-tz +0000\n\
         summary fix url parsing\nfilename f.rs\n\tone\n\
         {A} 2 2\nfilename f.rs\n\ttwo\n\
         {ZERO} 3 3 1\nauthor Not Committed Yet\nauthor-time 1800000000\nsummary Version of f.rs\n\
         filename f.rs\n\tthree\n"
    )
}

#[test]
fn parses_commits_and_uncommitted_lines() {
    let lines = parse_porcelain(&porcelain());
    assert_eq!(lines.len(), 3);
    let first = lines[0].as_ref().unwrap();
    assert_eq!(first.author, "Arpit");
    assert_eq!(first.summary, "fix url parsing");
    assert_eq!(first.short_sha(), Some("aaaaaaa"));
    assert!(std::sync::Arc::ptr_eq(first, lines[1].as_ref().unwrap()));
    assert!(lines[2].is_none());
}

#[test]
fn edited_lines_lose_their_annotation() {
    let lines = parse_porcelain(&porcelain());
    let mapped = remap(&lines, "one\ntwo\nthree\n", "one\nTWO\nthree\nfour\n");
    assert!(mapped[0].is_some());
    assert!(mapped[1].is_none());
    assert_eq!(mapped.len(), 4);
}

#[test]
fn inline_text_names_author_age_and_summary() {
    let lines = parse_porcelain(&porcelain());
    let now = Utc.timestamp_opt(1_700_000_000, 0).unwrap() + Duration::days(2);
    let text = inline_text(lines[0].as_deref(), now, 80);
    assert_eq!(text, "Arpit, 2 days ago · fix url parsing");
    assert_eq!(inline_text(None, now, 80), UNCOMMITTED);
    assert_eq!(inline_text(lines[0].as_deref(), now, 12).chars().count(), 12);
}

#[test]
fn newest_is_brightest_and_oldest_dimmest() {
    let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
    let newest = now - Duration::days(1);
    let oldest = now - Duration::days(1000);
    assert_eq!(age_fade(newest, newest, oldest, now), 1.);
    assert_eq!(age_fade(oldest, newest, oldest, now), 0.);
    let middle = age_fade(now - Duration::days(30), newest, oldest, now);
    assert!(middle > 0. && middle < 1.);
}

fn turn(before: &str, after: &str, id: &str) -> super::Turn {
    super::Turn {
        annotation: std::sync::Arc::new(super::Annotation {
            author: "claude".to_string(),
            time: Utc.timestamp_opt(1_700_000_000, 0).unwrap(),
            summary: "p".to_string(),
            source: super::AnnotationSource::Session {
                session_id: "s".to_string(),
                agent: "claude".to_string(),
                prompt: "p".to_string(),
                turn_id: id.to_string(),
            },
        }),
        before: before.to_string(),
        after: after.to_string(),
    }
}

#[test]
fn developer_edit_inside_an_agent_hunk_flips_only_that_line() {
    let (layer, text) = super::agent_layer(&[turn("a\n", "a\nb\nc\n", "t1")]);
    let agent_view = remap(&layer, &text, "a\nB\nc\n");
    let git = vec![None, None, None];
    let merged = super::lay_under(git, &agent_view);
    assert!(merged[0].is_none());
    assert!(merged[1].is_none());
    assert!(merged[2].as_ref().unwrap().is_agent());
}

#[test]
fn later_turns_win_and_committed_lines_stay_git() {
    let (layer, text) = super::agent_layer(&[
        turn("a\n", "a\nb\n", "t1"),
        turn("a\nb\n", "a\nb\nc\n", "t2"),
    ]);
    assert_eq!(layer[1].as_ref().unwrap().group_key(), "t1");
    assert_eq!(layer[2].as_ref().unwrap().group_key(), "t2");
    let committed = parse_porcelain(&porcelain());
    let merged = super::lay_under(committed.clone(), &layer);
    assert!(std::sync::Arc::ptr_eq(merged[0].as_ref().unwrap(), committed[0].as_ref().unwrap()));
    assert_eq!(text, "a\nb\nc\n");
}
