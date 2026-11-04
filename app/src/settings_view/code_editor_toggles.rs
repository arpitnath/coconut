//! The code editor's reading and saving switches, described once for the settings page, the
//! Command Palette and the palette's context flags.

use warp_core::settings::ToggleableSetting as _;
use warp_errors::report_if_error;
use warpui::ModelContext;

use super::flags;
use crate::settings::CodeSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeEditorToggle {
    IndentGuides,
    MatchingBrackets,
    Occurrences,
    TrailingWhitespace,
    TrimTrailingWhitespace,
    StickyScroll,
}

impl CodeEditorToggle {
    pub const ALL: [Self; 6] = [
        Self::IndentGuides,
        Self::MatchingBrackets,
        Self::Occurrences,
        Self::TrailingWhitespace,
        Self::TrimTrailingWhitespace,
        Self::StickyScroll,
    ];

    /// Completes "Enable …" and "Disable …" in the Command Palette.
    pub fn name(self) -> &'static str {
        match self {
            Self::IndentGuides => "indent guides",
            Self::MatchingBrackets => "matching bracket highlight",
            Self::Occurrences => "occurrence highlight",
            Self::TrailingWhitespace => "trailing whitespace marks",
            Self::TrimTrailingWhitespace => "trim trailing whitespace on save",
            Self::StickyScroll => "sticky scroll",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::IndentGuides => "Show indent guides",
            Self::MatchingBrackets => "Highlight matching brackets",
            Self::Occurrences => "Highlight occurrences of the word under the cursor",
            Self::TrailingWhitespace => "Show trailing whitespace",
            Self::TrimTrailingWhitespace => "Trim trailing whitespace on save",
            Self::StickyScroll => "Sticky scroll",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::IndentGuides => {
                "Draws a faint line at each indentation level, brighter for the block around the cursor."
            }
            Self::MatchingBrackets => {
                "Highlights the bracket next to the cursor and its partner. Go to matching bracket jumps between them."
            }
            Self::Occurrences => {
                "Softly highlights every other place the word under the cursor appears in the file."
            }
            Self::TrailingWhitespace => {
                "Marks spaces at the ends of lines with faint dots and tabs with short lines."
            }
            Self::TrimTrailingWhitespace => {
                "Removes spaces and tabs at the ends of lines when you save with Cmd+S. Markdown files and auto-save are left alone."
            }
            Self::StickyScroll => {
                "Pins the first line of the functions, classes and similar blocks you're scrolled inside to the top of the editor."
            }
        }
    }

    pub fn search_terms(self) -> &'static str {
        match self {
            Self::IndentGuides => "indent guides indentation lines vertical editor",
            Self::MatchingBrackets => "matching bracket pair parentheses braces highlight editor",
            Self::Occurrences => "occurrences highlight word symbol references editor",
            Self::TrailingWhitespace => "trailing whitespace spaces tabs dots render editor",
            Self::TrimTrailingWhitespace => "trim trailing whitespace save remove spaces editor",
            Self::StickyScroll => "sticky scroll header pinned function class scope editor",
        }
    }

    /// Present in the Command Palette's context while the setting is on.
    pub fn context_flag(self) -> &'static str {
        match self {
            Self::IndentGuides => flags::SHOW_INDENT_GUIDES,
            Self::MatchingBrackets => flags::HIGHLIGHT_MATCHING_BRACKETS,
            Self::Occurrences => flags::HIGHLIGHT_OCCURRENCES,
            Self::TrailingWhitespace => flags::SHOW_TRAILING_WHITESPACE,
            Self::TrimTrailingWhitespace => flags::TRIM_TRAILING_WHITESPACE_ON_SAVE,
            Self::StickyScroll => flags::STICKY_SCROLL,
        }
    }

    pub fn is_on(self, settings: &CodeSettings) -> bool {
        match self {
            Self::IndentGuides => *settings.show_indent_guides,
            Self::MatchingBrackets => *settings.highlight_matching_brackets,
            Self::Occurrences => *settings.highlight_occurrences,
            Self::TrailingWhitespace => *settings.show_trailing_whitespace,
            Self::TrimTrailingWhitespace => *settings.trim_trailing_whitespace_on_save,
            Self::StickyScroll => *settings.sticky_scroll,
        }
    }

    pub fn toggle(self, settings: &mut CodeSettings, ctx: &mut ModelContext<CodeSettings>) {
        match self {
            Self::IndentGuides => {
                report_if_error!(settings.show_indent_guides.toggle_and_save_value(ctx))
            }
            Self::MatchingBrackets => {
                report_if_error!(
                    settings
                        .highlight_matching_brackets
                        .toggle_and_save_value(ctx)
                )
            }
            Self::Occurrences => {
                report_if_error!(settings.highlight_occurrences.toggle_and_save_value(ctx))
            }
            Self::TrailingWhitespace => {
                report_if_error!(settings.show_trailing_whitespace.toggle_and_save_value(ctx))
            }
            Self::TrimTrailingWhitespace => report_if_error!(
                settings
                    .trim_trailing_whitespace_on_save
                    .toggle_and_save_value(ctx)
            ),
            Self::StickyScroll => {
                report_if_error!(settings.sticky_scroll.toggle_and_save_value(ctx))
            }
        }
    }
}
