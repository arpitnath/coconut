//! Applies a server `WorkspaceEdit` to every file it names, except the one the caller owns.
use std::ops::Range;
use std::path::Path;

use lsp_types::{TextEdit, WorkspaceEdit};
use string_offset::CharOffset;
use warp_util::content_version::ContentVersion;
use warpui::{AppContext, SingletonEntity};

use super::editor::code_actions;
use super::global_buffer_model::GlobalBufferModel;

/// What happened to the files other than the caller's own.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub files_changed: usize,
    pub failures: Vec<String>,
}

/// Applies every file's edits except `own_file`, whose edits are returned for the caller to apply
/// in its editor (as an undoable step). Open buffers are edited in place and left unsaved, as any
/// other edit would be; files that are not open are rewritten on disk.
pub fn apply_except_own(
    edit: &WorkspaceEdit,
    own_file: Option<&Path>,
    ctx: &mut AppContext,
) -> (Vec<TextEdit>, Outcome) {
    let mut own_edits = Vec::new();
    let mut outcome = Outcome::default();
    for (uri, edits) in code_actions::edits_per_file(edit) {
        let path = match lsp::lsp_uri_to_path(&uri) {
            Ok(path) => path,
            Err(error) => {
                outcome.failures.push(format!("{}: {error}", uri.as_str()));
                continue;
            }
        };
        if own_file == Some(path.as_path()) {
            own_edits.extend(edits);
            continue;
        }
        match apply_to_file(&path, &edits, ctx) {
            Ok(()) => outcome.files_changed += 1,
            Err(error) => outcome
                .failures
                .push(format!("{}: {error}", path.display())),
        }
    }
    (own_edits, outcome)
}

fn apply_to_file(path: &Path, edits: &[TextEdit], ctx: &mut AppContext) -> anyhow::Result<()> {
    let buffer = GlobalBufferModel::as_ref(ctx).loaded_buffer_for_path(path, ctx);
    if let Some(buffer) = buffer {
        buffer.update(ctx, |buffer, ctx| {
            let text = buffer.text().into_string();
            let edits = edits
                .iter()
                .map(|edit| {
                    let range = char_range(&text, edit.range);
                    (
                        CharOffset::from(range.start)..CharOffset::from(range.end),
                        edit.new_text.clone(),
                    )
                })
                .collect();
            buffer.insert_at_char_offset_ranges(edits, ContentVersion::new(), ctx);
        });
        return Ok(());
    }
    let text = std::fs::read_to_string(path)?;
    std::fs::write(path, apply_to_text(&text, edits))?;
    Ok(())
}

/// The edits applied to `text`, all ranges relative to the original text as the protocol defines.
pub fn apply_to_text(text: &str, edits: &[TextEdit]) -> String {
    let mut ranges: Vec<(Range<usize>, &str)> = edits
        .iter()
        .map(|edit| (char_range(text, edit.range), edit.new_text.as_str()))
        .collect();
    ranges.sort_by(|a, b| b.0.start.cmp(&a.0.start));
    let mut chars: Vec<char> = text.chars().collect();
    for (range, new_text) in ranges {
        let end = range.end.min(chars.len());
        let start = range.start.min(end);
        chars.splice(start..end, new_text.chars());
    }
    chars.into_iter().collect()
}

/// A protocol range (lines and UTF-16 columns) as char offsets into `text`. Positions past the
/// end clamp to the end.
pub fn char_range(text: &str, range: lsp_types::Range) -> Range<usize> {
    let start = char_offset(text, range.start);
    start..char_offset(text, range.end).max(start)
}

fn char_offset(text: &str, position: lsp_types::Position) -> usize {
    let mut offset = 0;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        if index as u32 == position.line {
            let content = line.strip_suffix('\n').unwrap_or(line);
            return offset + lsp::encoding::chars_for_utf16(content, position.character as usize);
        }
        offset += line.chars().count();
    }
    offset
}

#[cfg(test)]
#[path = "workspace_edit_tests.rs"]
mod tests;
