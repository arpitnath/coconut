use std::path::Path;

use super::validation_error;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn requires_a_name() {
    assert!(validation_error("  ", Some(root()), |_| false).is_some());
}

#[test]
fn requires_an_existing_directory_as_primary_root() {
    assert!(validation_error("app", None, |_| false).is_some());
    assert!(validation_error("app", Some(&root().join("missing-dir")), |_| false).is_some());
    assert!(validation_error("app", Some(&root().join("Cargo.toml")), |_| false).is_some());
}

#[test]
fn warns_about_a_taken_slug() {
    let error = validation_error("My App", Some(root()), |slug| slug == "my-app");
    assert_eq!(
        error.as_deref(),
        Some("A project with the id \"my-app\" already exists")
    );
}

#[test]
fn accepts_a_valid_form() {
    assert_eq!(validation_error("My App", Some(root()), |_| false), None);
}
