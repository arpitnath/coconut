use std::path::Path;

use fuzzy_match::FuzzyMatchResult;

/// Basic file search result structure that can be used across different UI components.
/// This is the common data format returned by the FileSearchModel.
#[derive(Debug, Clone)]
pub struct FileSearchResult {
    pub path: String,
    pub project_directory: String,
    pub is_directory: bool,
}

/// Extended file search item that includes match results for UI rendering.
/// UI components can convert FileSearchResult + FuzzyMatchResult into this.
#[derive(Debug, Clone)]
pub struct FileSearchItem {
    pub path: String,
    pub match_result: FuzzyMatchResult,
    pub is_directory: bool,
}

impl FileSearchItem {
    /// Create a FileSearchItem from a FileSearchResult and match result
    pub fn from_result(result: FileSearchResult, match_result: FuzzyMatchResult) -> Self {
        Self {
            path: result.path,
            match_result,
            is_directory: result.is_directory,
        }
    }

    /// Create a FileSearchItem with no match highlighting (for zero state)
    pub fn from_result_no_match(result: FileSearchResult) -> Self {
        Self {
            path: result.path,
            match_result: FuzzyMatchResult::no_match(),
            is_directory: result.is_directory,
        }
    }
}

/// Name shown before results from `root` when a project has more than one root.
pub fn root_label(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.to_string_lossy().into_owned())
}

/// `path` as `<label>/<path>` with match indices shifted to the prefixed form; unchanged
/// without a label.
pub fn prefix_with_root_label(
    label: Option<&str>,
    path: &str,
    match_result: &FuzzyMatchResult,
) -> (String, FuzzyMatchResult) {
    let Some(label) = label else {
        return (path.to_string(), match_result.clone());
    };
    let offset = label.len() + 1;
    (
        format!("{label}/{path}"),
        FuzzyMatchResult {
            score: match_result.score,
            matched_indices: match_result
                .matched_indices
                .iter()
                .map(|index| index + offset)
                .collect(),
        },
    )
}

#[cfg(test)]
#[path = "search_item_tests.rs"]
mod tests;
