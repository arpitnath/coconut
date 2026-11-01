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
