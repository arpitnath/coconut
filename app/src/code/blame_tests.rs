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
    assert_eq!(first.short_sha(), "aaaaaaa");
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
