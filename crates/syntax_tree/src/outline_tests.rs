use super::outline;

#[test]
fn rust_outline_nests_methods_in_traits() {
    let language = languages::language_by_name("rust").unwrap();
    let text = "struct Point;\n\ntrait Shape {\n    fn area(&self) -> f32;\n}\n\nfn main() {}\n";
    let items = outline(&language, text);
    let summary: Vec<_> = items
        .iter()
        .map(|item| {
            (
                item.name.as_str(),
                item.kind.as_str(),
                item.line,
                item.depth,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("Point", "struct", 0, 0),
            ("Shape", "trait", 2, 0),
            ("area", "fn", 3, 1),
            ("main", "fn", 6, 0),
        ]
    );
    assert_eq!(items[2].container.as_deref(), Some("Shape"));
}
