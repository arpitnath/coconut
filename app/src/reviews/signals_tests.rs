use super::*;
use crate::reviews::Verdict;

fn chunk(sha: &str, path: &str) -> Chunk {
    Chunk {
        sha: sha.into(),
        path: path.into(),
        status: "M".into(),
        adds: 1,
        dels: 0,
        verdict: Verdict::None,
    }
}

fn kinds(out: &HashMap<String, Vec<Signal>>, path: &str) -> Vec<String> {
    out.get(path)
        .map(|s| s.iter().map(|s| s.kind.clone()).collect())
        .unwrap_or_default()
}

#[test]
fn rewritten_needs_two_commits() {
    let chunks = [chunk("a", "x.rs"), chunk("b", "x.rs"), chunk("a", "y.rs")];
    let out = compute("", &chunks, &[], &[]);
    assert_eq!(out["x.rs"][0].note, "touched by 2 commits in this PR");
    assert!(!out.contains_key("y.rs"));
}

#[test]
fn tests_todo_deps_and_sensitive() {
    let diff = "diff --git a/src/auth.test.ts b/src/auth.test.ts\n--- a/src/auth.test.ts\n+++ b/src/auth.test.ts\n-  expect(a).toBe(1)\n-  it('x', () => {})\n+  // TODO later\n\
diff --git a/package.json b/package.json\n+++ b/package.json\n+    \"left-pad\": \"^1.0.0\",\n";
    let out = compute(diff, &[], &sensitive_terms(&[]), &[]);
    assert_eq!(kinds(&out, "src/auth.test.ts"), ["tests", "todo", "sensitive"]);
    assert_eq!(out["src/auth.test.ts"][0].note, "2 test or assertion lines removed");
    assert_eq!(out["package.json"][0].note, "1 dependency line added");
    let out = compute(diff, &[], &sensitive_terms(&["package".into()]), &[]);
    assert_eq!(out["package.json"][1].note, "path matches \"package\"");
}

#[test]
fn duplicate_blocks_across_files() {
    let block = "+first line here long\n+second line here long\n+third line here long\n+fourth line here long\n+fifth line here long\n";
    let diff = format!(
        "diff --git a/a.rs b/a.rs\n{block}diff --git a/b.rs b/b.rs\n{block}diff --git a/c.rs b/c.rs\n+short\n"
    );
    let out = compute(&diff, &[], &[], &[]);
    assert_eq!(out["a.rs"][0].note, "same block also added in b.rs");
    assert_eq!(kinds(&out, "b.rs"), ["dup"]);
    assert!(!out.contains_key("c.rs"));
}

#[test]
fn codeowners_last_match_wins() {
    let owners = parse_codeowners("# c\n* @all\n/docs/ @docs\n*.rs @rust @a @b\n");
    let diff = "diff --git a/docs/a.md b/docs/a.md\n+x\ndiff --git a/src/m.rs b/src/m.rs\n+x\ndiff --git a/README b/README\n+x\n";
    let out = compute(diff, &[], &[], &owners);
    assert_eq!(out["docs/a.md"][0].note, "@docs");
    assert_eq!(line_note(&out["src/m.rs"][0]), "@rust @a +1");
    assert_eq!(out["README"][0].note, "@all");
}
