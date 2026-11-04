#![cfg_attr(target_family = "wasm", allow(dead_code, unused_imports))]

pub mod code_actions;
pub(crate) mod comment_editor;
mod comments;
pub mod completion;
pub(super) mod diff;
mod element;
pub mod embedded_comment;
pub mod find;
pub mod goto_line;
mod indent_guides;
pub mod line;
mod line_iterator;
mod line_marks;
pub mod model;
mod nav_bar;
mod occurrences;
pub mod rename;
pub mod scroll;
pub mod signature_help;
mod sticky_scroll;
pub mod trailing_whitespace;
pub mod view;

pub use comment_editor::{CommentEditor, CommentEditorEvent};
pub use comments::{EditorCommentsModel, EditorReviewComment};
pub(crate) use diff::{add_color, compute_unified_diff, remove_color};
pub use element::GutterHoverTarget;
pub use nav_bar::NavBarBehavior;
