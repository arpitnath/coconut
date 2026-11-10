use std::path::Path;

use super::{fit, path_for_session, reference};

#[test]
fn reference_names_one_line_or_a_range() {
    assert_eq!(reference("src/main.rs", 12, 12), "@src/main.rs:12");
    assert_eq!(reference("src/main.rs", 12, 40), "@src/main.rs:12-40");
}

#[test]
fn path_is_relative_to_the_session_folder_when_inside_it() {
    let file = Path::new("/work/repo/src/main.rs");
    assert_eq!(
        path_for_session(file, Some(Path::new("/work/repo"))),
        "src/main.rs"
    );
    assert_eq!(
        path_for_session(file, Some(Path::new("/work/other"))),
        "/work/repo/src/main.rs"
    );
    assert_eq!(path_for_session(file, None), "/work/repo/src/main.rs");
}

#[test]
fn session_holding_the_file_beats_one_in_this_window() {
    let file = Path::new("/work/repo/app/src/main.rs");
    let holds_file = fit(Some(Path::new("/work/repo")), false, file);
    let deeper = fit(Some(Path::new("/work/repo/app")), false, file);
    let this_window = fit(Some(Path::new("/work/other")), true, file);
    let elsewhere = fit(None, false, file);
    assert!(deeper > holds_file);
    assert!(holds_file > this_window);
    assert!(this_window > elsewhere);
}
