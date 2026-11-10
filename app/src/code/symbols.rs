//! Symbols of a file or a project, from a language server or, without one, from the tree-sitter
//! outline. Shared by "Go to symbol in project" and the outline panel.
use std::path::{Path, PathBuf};

use lsp_types::{
    CompletionItemKind, DocumentSymbol, DocumentSymbolResponse, OneOf, SymbolKind,
    WorkspaceSymbolResponse,
};
use warp_core::ui::icons::Icon;
use warp_util::standardized_path::StandardizedPath;

use crate::code::editor::completion::{ColourRole, icon_for_kind as completion_icon};

/// A named declaration at a position in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    /// The enclosing declaration's name, when known.
    pub container: Option<String>,
    pub path: PathBuf,
    /// 0-based line and char column of the name.
    pub line: usize,
    pub column: usize,
    /// 0-based line range of the whole declaration, end inclusive; just `line` when unknown.
    pub end_line: usize,
    /// Nesting depth within the file.
    pub depth: usize,
}

/// Flattens a `workspace/symbol` answer; symbols whose file is not local are dropped.
pub fn from_workspace_symbols(response: WorkspaceSymbolResponse) -> Vec<Symbol> {
    match response {
        WorkspaceSymbolResponse::Flat(items) => items
            .into_iter()
            .filter_map(|item| {
                let path = lsp::lsp_uri_to_path(&item.location.uri).ok()?;
                let range = item.location.range;
                Some(Symbol {
                    name: item.name,
                    kind: item.kind,
                    container: item.container_name,
                    path,
                    line: range.start.line as usize,
                    column: range.start.character as usize,
                    end_line: range.end.line as usize,
                    depth: 0,
                })
            })
            .collect(),
        WorkspaceSymbolResponse::Nested(items) => items
            .into_iter()
            .filter_map(|item| {
                let (uri, range) = match &item.location {
                    OneOf::Left(location) => (&location.uri, Some(location.range)),
                    OneOf::Right(location) => (&location.uri, None),
                };
                let path = lsp::lsp_uri_to_path(uri).ok()?;
                let start = range.map(|range| range.start).unwrap_or_default();
                Some(Symbol {
                    name: item.name,
                    kind: item.kind,
                    container: item.container_name,
                    path,
                    line: start.line as usize,
                    column: start.character as usize,
                    end_line: range.map_or(start.line, |range| range.end.line) as usize,
                    depth: 0,
                })
            })
            .collect(),
    }
}

/// Flattens a `textDocument/documentSymbol` answer for `path` in document order, nested
/// symbols after their parent with `depth` set.
pub fn from_document_symbols(path: &Path, response: DocumentSymbolResponse) -> Vec<Symbol> {
    match response {
        DocumentSymbolResponse::Flat(items) => {
            let mut symbols: Vec<Symbol> = items
                .into_iter()
                .map(|item| {
                    let range = item.location.range;
                    Symbol {
                        name: item.name,
                        kind: item.kind,
                        container: item.container_name,
                        path: path.to_path_buf(),
                        line: range.start.line as usize,
                        column: range.start.character as usize,
                        end_line: range.end.line as usize,
                        depth: 0,
                    }
                })
                .collect();
            symbols.sort_by_key(|symbol| (symbol.line, symbol.column));
            symbols
        }
        DocumentSymbolResponse::Nested(items) => {
            let mut symbols = Vec::new();
            flatten_document_symbols(path, items, None, 0, &mut symbols);
            symbols
        }
    }
}

fn flatten_document_symbols(
    path: &Path,
    mut items: Vec<DocumentSymbol>,
    container: Option<&str>,
    depth: usize,
    out: &mut Vec<Symbol>,
) {
    items.sort_by_key(|item| (item.range.start.line, item.range.start.character));
    for item in items {
        out.push(Symbol {
            name: item.name.clone(),
            kind: item.kind,
            container: container.map(str::to_string),
            path: path.to_path_buf(),
            line: item.selection_range.start.line as usize,
            column: item.selection_range.start.character as usize,
            end_line: item.range.end.line as usize,
            depth,
        });
        if let Some(children) = item.children {
            flatten_document_symbols(path, children, Some(&item.name), depth + 1, out);
        }
    }
}

/// The tree-sitter outline of `text` as symbols; empty for languages without an outline query.
pub fn outline_symbols(path: &Path, text: &str) -> Vec<Symbol> {
    let Ok(standardized) = StandardizedPath::try_from_local(path) else {
        return Vec::new();
    };
    let Some(language) = languages::language_by_filename(&standardized) else {
        return Vec::new();
    };
    syntax_tree::outline::outline(&language, text)
        .into_iter()
        .map(|item| Symbol {
            kind: kind_for_outline(&item.kind),
            name: item.name,
            container: item.container,
            path: path.to_path_buf(),
            line: item.line,
            column: item.column,
            end_line: *item.lines.end(),
            depth: item.depth,
        })
        .collect()
}

/// The symbol kind for an outline capture suffix such as `fn` or `struct`.
pub fn kind_for_outline(kind: &str) -> SymbolKind {
    match kind {
        "fn" | "func" | "function" | "def" | "component" => SymbolKind::FUNCTION,
        "method" => SymbolKind::METHOD,
        "struct" => SymbolKind::STRUCT,
        "class" => SymbolKind::CLASS,
        "enum" => SymbolKind::ENUM,
        "trait" | "interface" => SymbolKind::INTERFACE,
        "type" => SymbolKind::TYPE_PARAMETER,
        "mod" | "module" => SymbolKind::MODULE,
        "const" | "static" => SymbolKind::CONSTANT,
        "macro" => SymbolKind::FUNCTION,
        _ => SymbolKind::VARIABLE,
    }
}

/// The glyph and colour drawn for a symbol of `kind`, matching completion rows.
pub fn icon_for_kind(kind: SymbolKind) -> (Icon, ColourRole) {
    let completion_kind = match kind {
        SymbolKind::FUNCTION => CompletionItemKind::FUNCTION,
        SymbolKind::METHOD => CompletionItemKind::METHOD,
        SymbolKind::CONSTRUCTOR => CompletionItemKind::CONSTRUCTOR,
        SymbolKind::CLASS => CompletionItemKind::CLASS,
        SymbolKind::STRUCT => CompletionItemKind::STRUCT,
        SymbolKind::INTERFACE => CompletionItemKind::INTERFACE,
        SymbolKind::ENUM => CompletionItemKind::ENUM,
        SymbolKind::ENUM_MEMBER => CompletionItemKind::ENUM_MEMBER,
        SymbolKind::TYPE_PARAMETER => CompletionItemKind::TYPE_PARAMETER,
        SymbolKind::MODULE | SymbolKind::NAMESPACE | SymbolKind::PACKAGE => {
            CompletionItemKind::MODULE
        }
        SymbolKind::FIELD | SymbolKind::PROPERTY => CompletionItemKind::FIELD,
        SymbolKind::CONSTANT => CompletionItemKind::CONSTANT,
        SymbolKind::EVENT => CompletionItemKind::EVENT,
        SymbolKind::OPERATOR => CompletionItemKind::OPERATOR,
        SymbolKind::FILE => CompletionItemKind::FILE,
        _ => CompletionItemKind::VARIABLE,
    };
    completion_icon(Some(completion_kind))
}

#[cfg(test)]
#[path = "symbols_tests.rs"]
mod tests;
