use std::path::Path;

use lsp_types::{DocumentSymbol, DocumentSymbolResponse, Position, Range, SymbolKind};

use super::{from_document_symbols, kind_for_outline, outline_symbols};

fn range(line: u32) -> Range {
    Range::new(Position::new(line, 0), Position::new(line + 1, 0))
}

#[allow(deprecated)]
fn symbol(name: &str, line: u32, children: Vec<DocumentSymbol>) -> DocumentSymbol {
    DocumentSymbol {
        name: name.to_string(),
        detail: None,
        kind: SymbolKind::FUNCTION,
        tags: None,
        deprecated: None,
        range: range(line),
        selection_range: range(line),
        children: Some(children),
    }
}

#[test]
fn nested_document_symbols_flatten_in_order_with_depth() {
    let response = DocumentSymbolResponse::Nested(vec![
        symbol("later", 9, vec![]),
        symbol("Outer", 1, vec![symbol("inner", 2, vec![])]),
    ]);
    let flat = from_document_symbols(Path::new("/a.rs"), response);
    let summary: Vec<_> = flat
        .iter()
        .map(|s| (s.name.as_str(), s.depth, s.container.as_deref()))
        .collect();
    assert_eq!(
        summary,
        [
            ("Outer", 0, None),
            ("inner", 1, Some("Outer")),
            ("later", 0, None)
        ]
    );
}

#[test]
fn outline_fallback_reads_rust() {
    let symbols = outline_symbols(Path::new("/tmp/lib.rs"), "struct A;\nfn b() {}\n");
    let names: Vec<_> = symbols.iter().map(|s| (s.name.as_str(), s.kind)).collect();
    assert_eq!(
        names,
        [("A", SymbolKind::STRUCT), ("b", SymbolKind::FUNCTION)]
    );
    assert_eq!(kind_for_outline("trait"), SymbolKind::INTERFACE);
}
