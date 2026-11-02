use std::path::Path;

use super::*;

#[test]
fn builds_include_if_entry() {
    assert_eq!(
        git_include_key(Path::new("/src/coconut")),
        "includeIf.gitdir:/src/coconut/.path"
    );
    assert_eq!(
        git_include_key(Path::new("/src/coconut/")),
        "includeIf.gitdir:/src/coconut/.path"
    );
    assert_eq!(
        git_include_path("coconut"),
        "~/.coconut/git/coconut.gitconfig"
    );
}

#[test]
fn writes_quoted_identity() {
    let user = GitUser {
        name: Some("Ada \"A\" Lovelace".into()),
        email: Some("ada@example.com".into()),
    };
    assert_eq!(
        git_identity_contents(&user),
        "[user]\n\tname = \"Ada \\\"A\\\" Lovelace\"\n\temail = \"ada@example.com\"\n"
    );
}

#[test]
fn reports_added_and_changed_projects_only() {
    use super::super::config::Role;

    let config = |name: &str| ProjectConfig::new(name.into(), vec!["/src/a".into()], Role::Develop);
    let id = |slug: &str| ProjectId(slug.into());
    let old = BTreeMap::from([
        (id("same"), config("Same")),
        (id("renamed"), config("Old")),
        (id("deleted"), config("Gone")),
    ]);
    let new = BTreeMap::from([
        (id("same"), config("Same")),
        (id("renamed"), config("New")),
        (id("added"), config("Added")),
    ]);
    assert_eq!(
        changed_projects(&old, &new),
        vec![id("added"), id("renamed")]
    );
}
