//! The code editor's reading and saving switches, described once for the settings page, the
//! Command Palette and the palette's context flags.

use enum_iterator::Sequence;
use warp_core::settings::ToggleableSetting as _;
use warp_errors::report_if_error;
use warpui::ModelContext;

use super::flags;
use crate::settings::CodeSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Sequence)]
pub enum CodeEditorToggle {
    IndentGuides,
    MatchingBrackets,
    Occurrences,
    TrailingWhitespace,
    TrimTrailingWhitespace,
    StickyScroll,
    SideBySideDiff,
    BlameGutter,
    SkipDiscardConfirm,
    FollowAgentWorktree,
}

impl CodeEditorToggle {
    /// Completes "Enable …" and "Disable …" in the Command Palette.
    pub fn name(self) -> &'static str {
        match self {
            Self::IndentGuides => "indent guides",
            Self::MatchingBrackets => "matching bracket highlight",
            Self::Occurrences => "occurrence highlight",
            Self::TrailingWhitespace => "trailing whitespace marks",
            Self::TrimTrailingWhitespace => "trim trailing whitespace on save",
            Self::StickyScroll => "sticky scroll",
            Self::SideBySideDiff => "side by side diff",
            Self::BlameGutter => "git blame gutter",
            Self::SkipDiscardConfirm => "skipping the discard confirmation",
            Self::FollowAgentWorktree => "following the agent's worktree",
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
            Self::SideBySideDiff => "Side by side diff",
            Self::BlameGutter => "Show git blame gutter",
            Self::SkipDiscardConfirm => "Don't confirm discarding changes",
            Self::FollowAgentWorktree => "Follow the agent's worktree",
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
            Self::SideBySideDiff => {
                "Shows diff tabs with the old file on the left and the editable new file on the right, instead of inline."
            }
            Self::BlameGutter => {
                "Adds a column to the left of the line numbers with who last changed each line and when, fading with age."
            }
            Self::SkipDiscardConfirm => {
                "Discards tracked changes from the Changes list right away. Deleting untracked files always asks."
            }
            Self::FollowAgentWorktree => {
                "While a Claude session works in a worktree or folder inside the project, the file tree and Changes show that folder. The chip above the tree stops following."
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
            Self::SideBySideDiff => "side by side split inline diff changes git editor",
            Self::BlameGutter => "git blame gutter annotate author commit age history editor",
            Self::SkipDiscardConfirm => "discard confirm dialog ask skip changes git editor",
            Self::FollowAgentWorktree => "follow agent claude worktree branch file tree root",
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
            Self::SideBySideDiff => flags::SIDE_BY_SIDE_DIFF,
            Self::BlameGutter => flags::SHOW_BLAME_GUTTER,
            Self::SkipDiscardConfirm => flags::SKIP_DISCARD_CONFIRM,
            Self::FollowAgentWorktree => flags::FOLLOW_AGENT_WORKTREE,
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
            Self::SideBySideDiff => *settings.side_by_side_diff,
            Self::BlameGutter => *settings.show_blame_gutter,
            Self::SkipDiscardConfirm => *settings.skip_discard_confirm,
            Self::FollowAgentWorktree => *settings.follow_agent_worktree,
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
            Self::SideBySideDiff => {
                report_if_error!(settings.side_by_side_diff.toggle_and_save_value(ctx))
            }
            Self::BlameGutter => {
                report_if_error!(settings.show_blame_gutter.toggle_and_save_value(ctx))
            }
            Self::SkipDiscardConfirm => {
                report_if_error!(settings.skip_discard_confirm.toggle_and_save_value(ctx))
            }
            Self::FollowAgentWorktree => {
                report_if_error!(settings.follow_agent_worktree.toggle_and_save_value(ctx))
            }
        }
    }
}
