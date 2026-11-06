use arborium::tree_sitter::{Parser, Tree};
use languages::language_by_filename;
use warp_util::standardized_path::StandardizedPath;

use super::enclosing_scopes;

fn parse(file_name: &str, text: &str) -> Tree {
    let path = StandardizedPath::try_new(file_name).expect("valid path");
    let language = language_by_filename(&path).expect("language");
    let mut parser = Parser::new();
    parser.set_language(&language.grammar).expect("grammar");
    parser.parse(text, None).expect("parse")
}

const RUST: &str = "impl Server {
    fn start(&self) {
        let config = Config {
            port: 3000,
        };
        run(config);
    }
}";

#[test]
fn nested_rust_scopes_come_outermost_first() {
    let tree = parse("/test.rs", RUST);
    assert_eq!(enclosing_scopes(&tree, 5), vec![0..=7, 1..=6]);
}

#[test]
fn struct_literals_and_calls_are_not_scopes() {
    let tree = parse("/test.rs", RUST);
    assert_eq!(enclosing_scopes(&tree, 3), vec![0..=7, 1..=6]);
}

#[test]
fn a_scope_starting_on_the_line_is_not_pinned() {
    let tree = parse("/test.rs", RUST);
    assert_eq!(enclosing_scopes(&tree, 1), vec![0..=7]);
    assert!(enclosing_scopes(&tree, 0).is_empty());
}

#[test]
fn javascript_classes_and_methods_are_scopes() {
    let text = "class Server {\n  start() {\n    listen();\n  }\n}";
    let tree = parse("/test.js", text);
    assert_eq!(enclosing_scopes(&tree, 2), vec![0..=4, 1..=3]);
}
