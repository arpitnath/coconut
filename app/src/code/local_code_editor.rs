/// This module contains a model that can be used for loading and saving text files
/// and displaying them in a code editor.
/// It also handles applying an optional diff to the file content that will be applied
/// when the file is loaded.
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use code_types::DiffType;
use futures::stream::AbortHandle;
use instant::Instant;
use lsp::types::FileLocation;
use lsp::{
    LanguageId, LanguageServerId, LspCapability, LspEvent, LspManagerModel, LspManagerModelEvent,
    LspServerModel, ReferenceLocation,
};
use lsp_types::FormattingOptions;
use markdown_parser::FormattedText;
use num_traits::SaturatingSub;
use pathfinder_color::ColorU;
use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::Vector2F;
use remote_server::manager::RemoteServerManager;
use settings::Setting as _;
#[cfg(feature = "local_fs")]
use string_offset::CharOffset;
use vec1::Vec1;
use vim::vim::{MotionType, VimMode};
use warp_core::r#async::debounce;
use warp_core::features::FeatureFlag;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warp_core::ui::theme::Fill as ThemeFill;
use warp_editor::content::buffer::InitialBufferState;
use warp_editor::content::text::IndentUnit;
use warp_editor::multiline::LF;
use warp_editor::render::model::{Decoration, LineCount};
use warp_util::content_version::ContentVersion;
use warp_util::file::{FileId, FileLoadError, FileSaveError};
use warp_util::file_type::is_markdown_file;
#[cfg(feature = "local_fs")]
use warp_util::path::to_relative_path;
use warp_util::sync::Condition;
use warpui::r#async::Timer;
use warpui::elements::{
    Anchored, AnchoredPlacement, Border, ChildAnchor, ChildView, Clipped, ClippedScrollStateHandle,
    ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Dismiss, DropShadow, Flex,
    FormattedTextElement, HighlightedHyperlink, Hoverable, MainAxisAlignment, MainAxisSize,
    MouseStateHandle, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, Radius,
    Rect, SavePosition, Shrinkable, Stack, Text,
};
use warpui::keymap::macros::*;
use warpui::keymap::{EditableBinding, FixedBinding};
use warpui::platform::SaveFilePickerConfiguration;
use warpui::text::point::Point;
use warpui::ui_components::button::ButtonVariant;
use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui::{
    AppContext, Element, Entity, ModelHandle, SingletonEntity, TypedActionView, View, ViewContext,
    ViewHandle, WindowId,
};

use crate::code::buffer_location::LocalOrRemotePath as BufferFileLocation;
use crate::code::editor::EditorReviewComment;
use crate::code::editor::code_actions::CodeActionsRequest;
use crate::code::editor::completion::{self, CompletionRequest};
use crate::code::editor::model::{CodeEditorModel, HoverableLink};
use crate::code::editor::signature_help::SignatureHelpRequest;
use crate::code::editor::trailing_whitespace;
use crate::code::footer::{CodeFooterView, CodeFooterViewEvent};
use crate::code::format_service::{self, FileTools, FormatOutcome};
use crate::code::global_buffer_model::{BufferState, GlobalBufferModel, GlobalBufferModelEvent};
use crate::code::lint_service;
use crate::code::lsp_workspace::{
    LSPInstallationStatus, PersistedWorkspace, PersistedWorkspaceEvent,
};
use crate::code::multi_buffer::{MatchSpan, MultiBufferView};
use crate::code::workspace_edit;
use crate::code::{SaveOutcome, ShowFindReferencesCardProvider};
use crate::code::editor_management::{CommitSha, DiffKind};
use crate::editor::InteractionState;
use crate::code::split_diff::{self, SplitDiffView};
use crate::code::trail::TrailStore;
use crate::code::ask_agent::{self, AskAgentView, Event as AskAgentEvent};
use crate::code::{agent_touch, blame, blame_card, edit_log, git_base, git_stage, session_names};
use crate::code_review::pr_entry::live_sessions;
use crate::terminal::CLIAgent;
use crate::terminal::cli_agent_sessions::{
    CLIAgentSessionStatus, CLIAgentSessionsModel, CLIAgentSessionsModelEvent,
};
use crate::view_components::DismissibleToast;
use crate::workspace::ToastStack;
use warp_editor::content::version::BufferVersion;
use crate::code_review::comments::CommentId;
use crate::code_review::git_repo_model::{GitRepoModels, GitRepoStatusEvent, GitRepoStatusModel};
use crate::menu::{Event, Menu, MenuItem, MenuItemFields};
use crate::settings::{AISettings, CodeSettings};
use crate::terminal::TerminalView;
use warpui::fonts::{Properties, Weight};

const DROP_SHADOW_COLOR: ColorU = ColorU {
    r: 0,
    g: 0,
    b: 0,
    a: 48,
};

const HOVER_DEBOUNCE_PERIOD: Duration = Duration::from_millis(500);
/// How long the cursor rests before the inline blame comes back after typing.
const BLAME_REST_PERIOD: Duration = Duration::from_millis(400);

/// How long to wait after the user stops typing before triggering a debounced
/// auto-save. Mirrors VS Code's default `files.autoSaveDelay` of 1000ms.
const AUTO_SAVE_DEBOUNCE_PERIOD: Duration = Duration::from_millis(1000);
/// Typing pause before the project's linters run over the buffer.
const LINT_DEBOUNCE_PERIOD: Duration = Duration::from_millis(600);
const COMPLETION_MENU_WIDTH: f32 = 420.;
const COMPLETION_MENU_MAX_HEIGHT: f32 = 260.;
const COMPLETION_DOCS_WIDTH: f32 = 360.;
const COMPLETION_DOCS_GAP: f32 = 4.;
/// Space kept between an overlay and the editor's right edge.
const OVERLAY_MARGIN: f32 = 8.;
/// Fewest lines a shrunk overlay keeps when neither side of its anchor has room.
const OVERLAY_MIN_LINES: f32 = 3.;
/// Selection pause before the selected completion item is resolved.
const COMPLETION_RESOLVE_DELAY: Duration = Duration::from_millis(80);
const SIGNATURE_HELP_MAX_WIDTH: f32 = 560.;
const SIGNATURE_HELP_MAX_HEIGHT: f32 = 120.;
const CODE_ACTIONS_MENU_WIDTH: f32 = 420.;
const CODE_ACTIONS_MENU_MAX_HEIGHT: f32 = 240.;
/// Rows the code actions menu can draw; servers rarely offer more at one spot.
const CODE_ACTION_ROWS: usize = 12;

use super::ImmediateSaveError;
use super::diff_viewer::DiffViewer;
use super::editor::scroll::{ScrollPosition, ScrollTrigger};
use super::editor::view::{CodeEditorEvent, CodeEditorView};
use super::find_references_view::{FindReferencesView, FindReferencesViewEvent};
use super::language_server_extension::ProcessedDiagnostic;

type SaveCallback =
    Box<dyn FnOnce(SaveOutcome, &mut ViewContext<LocalCodeEditorView>) + Send + Sync + 'static>;

pub fn init(app: &mut AppContext) {
    app.register_fixed_bindings([FixedBinding::new(
        "cmdorctrl-l",
        LocalCodeEditorAction::InsertSelectedTextToInput,
        id!("LocalCodeEditorView") & !id!("IMEOpen"),
    )]);
    app.register_editable_bindings([
        EditableBinding::new(
            "code_editor:ask_agent",
            "Ask the agent about the selected lines",
            LocalCodeEditorAction::AskAgent,
        )
        .with_context_predicate(id!("LocalCodeEditorView") & !id!("IMEOpen"))
        .with_key_binding("cmdorctrl-shift-L"),
        EditableBinding::new(
            "code_editor:show_callers",
            "Show callers",
            LocalCodeEditorAction::ShowCallHierarchy { incoming: true },
        )
        .with_context_predicate(id!("LocalCodeEditorView")),
        EditableBinding::new(
            "code_editor:show_callees",
            "Show callees",
            LocalCodeEditorAction::ShowCallHierarchy { incoming: false },
        )
        .with_context_predicate(id!("LocalCodeEditorView")),
    ]);
}

pub enum LocalCodeEditorEvent {
    FileLoaded,
    FailedToLoad {
        error: Rc<FileLoadError>,
    },
    FileSaved {
        /// Whether the save was triggered by auto-save. Used to suppress the
        /// "File saved." toast, which should only appear for manual (cmd-s) saves.
        auto_saved: bool,
    },
    FailedToSave {
        error: Arc<FileSaveError>,
    },
    /// A project formatter could not run or rejected the file; the save still went ahead.
    FormatFailed {
        message: String,
    },
    /// A project linter could not run; findings from the others still show.
    LintFailed {
        message: String,
    },
    /// Part of a code action could not be applied here.
    ActionNotApplied {
        message: String,
    },
    DiffAccepted,
    DiffRejected,
    /// Emitted when a user presses Escape in Vim Normal mode inside the embedded editor.
    VimMinimizeRequested,
    /// Excerpts to show in the editor's results tab, such as a symbol's callers.
    ShowResults(ViewHandle<MultiBufferView>),
    /// Emitted when a user edits the file.
    UserEdited,
    /// Emitted when the diff status changes (e.g., line counts update).
    DiffStatusUpdated,
    /// The file a diff tab shows has no changes of that kind left.
    GitDiffCleared,
    SelectionAddedAsContext {
        relative_file_path: String,
        /// 1-indexed line range of the selection: `[start, end]` both inclusive.
        line_range: Range<LineCount>,
        /// Literal text content of the selection.
        selected_text: String,
    },
    DiscardUnsavedChanges {
        path: PathBuf,
    },
    GotoDefinition {
        path: PathBuf,
        line: usize,
        column: usize,
        /// The ID of the LSP server that produced this definition.
        /// Used to register external files with the correct server.
        source_server_id: LanguageServerId,
    },
    /// Emitted when a comment is saved. This propagates the comment content
    /// changes to the CodeReviewView, which will update the comment model.
    CommentSaved {
        comment: EditorReviewComment,
    },
    RequestOpenComment(CommentId),
    DeleteComment {
        id: CommentId,
    },
    /// Emitted when the viewport is updated after layout
    ViewportUpdated,
    /// Emitted when the render state layout has been updated.
    LayoutInvalidated,
    /// Request to open LSP logs for the given file path.
    /// The workspace will handle opening a terminal with `tail -f` on the log file.
    OpenLspLogs {
        log_path: PathBuf,
    },
    RunTabConfigSkill {
        path: PathBuf,
    },
    DelayedRenderingFlushed,
}

/// Metadata about a file that is opened in the code view.
#[derive(Debug, Clone)]
struct LoadedFileMetadata {
    id: FileId,
    location: BufferFileLocation,
}

use warp_errors::report_error;

pub use super::diff_viewer::DisplayMode;

type TerminalTargetFn = dyn Fn(WindowId, &AppContext) -> Option<ViewHandle<TerminalView>>;

struct SelectionAsContextTooltip {
    mouse_state: MouseStateHandle,
    terminal_target_fn: Box<TerminalTargetFn>,
}

#[derive(Debug, Clone)]
pub enum LocalCodeEditorAction {
    InsertSelectedTextToInput,
    SaveFile,
    DiscardUnsavedChanges,
    NavigateToTarget(FileLocation),
    GotoDefinition,
    FindReferences,
    OpenContextMenu,
    /// Lazily fetch find-references and show the card (triggered on cmd-click when at definition).
    /// This is the fallback when go-to-definition has no different location to navigate to.
    FetchAndShowFindReferences {
        lsp_position: lsp::types::Location,
        anchor_offset: CharOffset,
    },
    CompletionAcceptRow(usize),
    CodeActionAcceptRow(usize),
    /// Show the callers (`incoming`) or callees of the symbol at the cursor as excerpts.
    ShowCallHierarchy {
        incoming: bool,
    },
    /// Shows diff tabs side by side, or inline when `false`.
    SetSideBySideDiff(bool),
    /// Opens the blamed commit on the browser.
    OpenBlameCommitUrl(String),
    /// Opens the prompt that sends the selected lines and a question to an agent session.
    AskAgent,
    CloseAskAgent,
}

#[derive(Default)]
struct ConflictResolutionBannerMouseStates {
    discard_mouse_state: MouseStateHandle,
    overwrite_mouse_state: MouseStateHandle,
}

#[derive(Default)]
struct ContextMenuState {
    mouse_state: MouseStateHandle,
    is_open: bool,
}

/// A hover content segment - either plain text/markdown or a code block.
pub(super) enum HoverContentSegment {
    /// Plain text/markdown content (rendered with FormattedTextElement).
    Text(FormattedText),
    /// Code block with syntax highlighting (rendered with CodeEditorView).
    CodeBlock { view: ViewHandle<CodeEditorView> },
}

/// State for the LSP hover tooltip.
pub(super) struct HoverIntel {
    pub(super) root: PathBuf,
    pub(super) changed: Arc<HashSet<String>>,
    pub(super) seq: u64,
    pub(super) note: Option<String>,
    pub(super) touched: Option<String>,
    pub(super) touched_cache: std::collections::HashMap<(String, usize), String>,
}

pub(super) enum LspHoverState {
    None,
    Loading(Option<AbortHandle>),
    Loaded {
        /// The content segments to display in the hover tooltip (from LSP hover info).
        segments: Vec<HoverContentSegment>,
        /// Diagnostics at the hovered location (displayed first, before hover info).
        diagnostics: Vec<ProcessedDiagnostic>,
        /// The offset range where the hover was triggered (used for positioning).
        hovered_offset_range: Range<CharOffset>,
        /// Scroll state for the tooltip content.
        scroll_state: ClippedScrollStateHandle,
        mouse_state: MouseStateHandle,
    },
}

impl LspHoverState {
    pub(super) fn clear(&mut self) -> bool {
        if matches!(self, LspHoverState::None) {
            return false;
        }

        if let Self::Loading(Some(handle)) = self {
            handle.abort();
        }
        *self = LspHoverState::None;
        true
    }

    pub(super) fn contains_offset(&self, offset: CharOffset) -> bool {
        if let LspHoverState::Loaded {
            hovered_offset_range,
            ..
        } = self
        {
            return hovered_offset_range.contains(&offset);
        }

        false
    }
}

/// A request the editor sent to a language server, kept so it can be re-issued.
#[derive(Clone)]
pub(super) enum ReplayableRequest {
    Completion(CompletionRequest),
    SignatureHelp(SignatureHelpRequest),
    Hover(CharOffset),
    CodeActions(CodeActionsRequest),
    Rename {
        offset: CharOffset,
        new_name: String,
    },
}

impl ReplayableRequest {
    fn kind(&self) -> lsp::RequestKind {
        match self {
            Self::Completion(_) => lsp::RequestKind::Completion,
            Self::SignatureHelp(_) => lsp::RequestKind::SignatureHelp,
            Self::Hover(_) => lsp::RequestKind::Hover,
            Self::CodeActions(_) => lsp::RequestKind::CodeActions,
            Self::Rename { .. } => lsp::RequestKind::Rename,
        }
    }
}

struct SentLspRequest {
    request: ReplayableRequest,
    buffer_version: usize,
    sent_at: Instant,
}

/// Pause after a crashed server is back before its unanswered request is re-issued.
const REPLAY_DELAY: Duration = Duration::from_millis(500);

pub(super) const HOVER_TOOLTIP_MAX_WIDTH: f32 = 560.;
pub(super) const HOVER_TOOLTIP_MAX_HEIGHT_FRACTION: f32 = 0.4;
pub(super) const HOVER_TOOLTIP_FALLBACK_MAX_HEIGHT: f32 = 240.;

pub struct LocalCodeEditorView {
    pub(super) editor: ViewHandle<CodeEditorView>,
    metadata: Option<LoadedFileMetadata>,
    enable_diff_nav_by_default: bool,
    is_new_file: bool,
    diff_type: Option<DiffType>,
    selection_as_context_tooltip: Option<SelectionAsContextTooltip>,
    pub(super) hover_intel: Option<HoverIntel>,
    /// A marker for when the backing file has first been loaded. This is used to prevent applying
    /// a diff before it can be properly calculated.
    file_loaded: Condition,
    /// Whether content was changed from its base.
    was_edited: bool,
    /// Content version of the base file state.
    base_content_version: Option<ContentVersion>,
    /// Set to `true` when a `RemoteBufferConflict` event fires for this
    /// editor's buffer. Cleared when the user discards or overwrites.
    has_remote_conflict: bool,
    conflict_banner_mouse_states: ConflictResolutionBannerMouseStates,
    /// Default directory to use for save dialogs when creating new files
    default_directory: Option<PathBuf>,
    /// Servers for the file's language, highest priority first.
    pub(super) lsp_servers: Vec<ModelHandle<LspServerModel>>,
    /// Each server's last unanswered request, re-issued once if it restarts after a crash.
    sent_lsp_requests: HashMap<LanguageServerId, SentLspRequest>,
    /// Kind of the latest request sent to any server.
    latest_lsp_request: Option<lsp::RequestKind>,
    /// Server that produced each completion item on show, by label, so resolve goes back to it.
    completion_item_servers: HashMap<String, ModelHandle<LspServerModel>>,
    /// Footer for displaying LSP status. Only created for normal editing contexts, not for diff/review views.
    footer: Option<ViewHandle<CodeFooterView>>,
    /// Context menu for right-click actions.
    context_menu: ViewHandle<Menu<LocalCodeEditorAction>>,
    context_menu_state: ContextMenuState,
    /// Channel for debouncing hover requests.
    hover_debounce_tx: async_channel::Sender<CharOffset>,
    /// Channel for debouncing auto-save requests while the user types.
    auto_save_debounce_tx: async_channel::Sender<()>,
    /// Set while an auto-save (debounced or focus-change) is in flight so the
    /// resulting `FileSaved` event can be marked as an auto-save and suppress
    /// the success toast.
    auto_save_in_flight: bool,
    /// State for the LSP hover tooltip.
    pub(super) lsp_hover_state: LspHoverState,
    /// Pending scroll position to apply after the file is loaded. This is used when
    /// `set_pending_scroll` is called before the file content has finished loading
    /// (e.g., in the GlobalBuffer path where content loads asynchronously).
    pending_scroll_on_load: Option<ScrollPosition>,
    /// Cached processed diagnostics. Updated when diagnostics change.
    /// Used as source of truth for both decorations and hover display.
    pub(super) processed_diagnostics: Vec<ProcessedDiagnostic>,
    /// Decorations for LSP diagnostics (errors and warnings).
    pub(super) diagnostic_decorations: Vec<Decoration>,
    /// Findings from the project's linters, merged into `processed_diagnostics` on refresh.
    pub(super) lint_diagnostics: Vec<ProcessedDiagnostic>,
    lint_debounce_tx: async_channel::Sender<()>,
    /// Last linter failure surfaced to the user, so a persistent failure toasts once.
    lint_failure_shown: Option<String>,
    /// The in-flight completion request, aborted when a newer one supersedes it.
    completion_request: Option<warpui::r#async::SpawnedFutureHandle>,
    completion_row_mouse_states: Vec<MouseStateHandle>,
    /// The pending resolve of the selected completion item, superseded by a newer selection.
    completion_resolve: Option<(completion::ResolveKey, warpui::r#async::SpawnedFutureHandle)>,
    /// The in-flight signature help request, aborted when a newer one supersedes it.
    signature_help_request: Option<warpui::r#async::SpawnedFutureHandle>,
    code_actions_request: Option<warpui::r#async::SpawnedFutureHandle>,
    code_action_row_mouse_states: Vec<MouseStateHandle>,
    /// View for the find references feature.
    find_references_view: Option<ViewHandle<FindReferencesView>>,
    /// Whether the diff base follows the file's committed version, set for plain editors.
    git_gutter: bool,
    /// Set for a diff tab, which shows every change against the base this names.
    git_diff: Option<DiffKind>,
    /// The file a commit diff tab shows, which has no buffer of its own to name it.
    commit_diff_path: Option<PathBuf>,
    /// The diff tab's side-by-side view, while it shows one in place of inline changes.
    split_diff: Option<ViewHandle<SplitDiffView>>,
    /// Which lines of a diff tab's file agent turns wrote, as of the last save.
    agent_blame: Option<blame::FileBlame>,
    /// Set when an agent session changed the file since its last commit.
    agent_touch: Option<agent_touch::Touch>,
    diff_layout_mouse_states: [MouseStateHandle; 2],
    /// The committed text last set as the diff base.
    git_base: Option<String>,
    /// The staged text last given to the editor.
    git_index: Option<String>,
    ask_agent: ViewHandle<AskAgentView>,
    /// The session the open ask prompt sends to, and the place it asks about.
    ask_target: Option<(ask_agent::Target, String)>,
    /// The session last asked, until it reports taking the prompt.
    asked: Option<ask_agent::Target>,
    /// The repo root and the file's path from it, once the file is known to be in a repo.
    git_location: Option<(PathBuf, String)>,
    git_base_request: Option<warpui::r#async::SpawnedFutureHandle>,
    /// Status of the file's repository, held to refresh the base when `HEAD` moves.
    git_repo_status: Option<ModelHandle<GitRepoStatusModel>>,
    /// Blame of the file as last saved, reloaded whenever the git base is.
    blame: Option<blame::FileBlame>,
    blame_request: Option<warpui::r#async::SpawnedFutureHandle>,
    /// The saved blame carried over to the buffer, and the buffer version it was carried to.
    blame_lines: Arc<blame::LineAnnotations>,
    blame_version: Option<BufferVersion>,
    /// False while the user is typing, until the cursor has rested.
    blame_resting: bool,
    blame_rest_tx: async_channel::Sender<()>,
    blame_text_mouse: MouseStateHandle,
    blame_tip_mouse: MouseStateHandle,
    /// GitHub web URL of the repo, for the commit link in the blame tip.
    blame_remote: Option<String>,
    /// Last scroll fraction seen while rendering; the inline blame hides until scrolling rests.
    blame_scroll: std::cell::Cell<f32>,
    blame_scrolling: std::cell::Cell<bool>,
}

impl LocalCodeEditorView {
    pub fn new(
        editor: ViewHandle<CodeEditorView>,
        diff_type: Option<DiffType>,
        enable_diff_nav_by_default: bool,
        display_mode: Option<DisplayMode>,
        ctx: &mut ViewContext<Self>,
    ) -> Self {
        let context_menu = ctx.add_typed_action_view(|_| {
            Menu::new()
                .prevent_interaction_with_other_elements()
                .with_drop_shadow()
        });
        ctx.subscribe_to_view(&context_menu, |me, _, event, ctx| {
            me.handle_menu_event(event, ctx);
        });

        ctx.subscribe_to_view(&editor, |me, _, event, ctx| match event {
            CodeEditorEvent::UnifiedDiffComputed => {
                ctx.emit(LocalCodeEditorEvent::DiffAccepted);
            }
            CodeEditorEvent::ContentChanged { origin, deltas } => {
                if !me.processed_diagnostics.is_empty() || !me.lint_diagnostics.is_empty() {
                    me.shift_diagnostics(deltas, ctx);
                }
                let _ = me.lint_debounce_tx.try_send(());
                if me.blame.is_some() {
                    me.blame_resting &= !origin.from_user();
                    let _ = me.blame_rest_tx.try_send(());
                }

                if origin.from_user() {
                    me.was_edited = true;
                    ctx.emit(LocalCodeEditorEvent::UserEdited);

                    // Queue a debounced auto-save while the user types. The
                    // debounced path saves without running the LSP formatter,
                    // matching VS Code's `files.autoSave: afterDelay` behavior.
                    // A `Some` `diff_type` means this editor is showing a
                    // pending accept/reject diff (e.g. an agent "edit-file"
                    // proposal), which must never auto-save. Editable
                    // code-review diffs use `diff_type = None` and stay eligible.
                    if me.diff_type.is_none() && *CodeSettings::as_ref(ctx).auto_save {
                        let _ = me.auto_save_debounce_tx.try_send(());
                    }
                }
            }
            CodeEditorEvent::CompletionsRequested(request) => {
                me.request_completions(request.clone(), ctx);
            }
            CodeEditorEvent::CompletionMenuChanged => {
                me.schedule_completion_resolve(ctx);
                ctx.notify();
            }
            CodeEditorEvent::SignatureHelpRequested(request) => {
                me.request_signature_help(request.clone(), ctx);
            }
            CodeEditorEvent::SignatureHelpChanged => ctx.notify(),
            CodeEditorEvent::CodeActionsRequested(request) => {
                me.request_code_actions(request.clone(), ctx);
            }
            CodeEditorEvent::CodeActionsMenuChanged => ctx.notify(),
            CodeEditorEvent::CodeActionChosen(action) => me.apply_code_action(action, ctx),
            CodeEditorEvent::RenameRequested { offset, new_name } => {
                me.request_rename(*offset, new_name.clone(), ctx)
            }
            CodeEditorEvent::VimEscapeInNormalMode => {
                if me.dismiss_lsp_overlays(ctx) {
                    ctx.notify();
                } else {
                    ctx.emit(LocalCodeEditorEvent::VimMinimizeRequested);
                }
            }
            CodeEditorEvent::EscapePressed => {
                if me.dismiss_lsp_overlays(ctx) {
                    ctx.notify();
                }
            }
            CodeEditorEvent::DiffUpdated => {
                ctx.emit(LocalCodeEditorEvent::DiffStatusUpdated);
            }
            CodeEditorEvent::StagingRequested {
                base_range,
                current_range,
                unstage,
            } => me.stage_change(base_range.clone(), current_range.clone(), *unstage, ctx),
            CodeEditorEvent::SelectionEnd | CodeEditorEvent::SelectionChanged => {
                ctx.notify();
            }
            CodeEditorEvent::MouseHovered {
                offset,
                cmd,
                clamped,
                is_covered,
            } => {
                // If the mouse location is clamped (meaning it's not hovering on an actual buffer text),
                // or if the event is covered by an element above the editor,
                // we should clear the hovered range and symbol.
                //
                // However, if the mouse is over the LSP hover card itself, we should not clear
                // the hover state - the "covered" event is expected when hovering over the tooltip.
                if *clamped || *is_covered {
                    // Check if the mouse is currently over the hover tooltip.
                    let is_over_hover_card =
                        if let LspHoverState::Loaded { mouse_state, .. } = &me.lsp_hover_state {
                            mouse_state
                                .lock()
                                .ok()
                                .is_some_and(|state| state.is_mouse_over_element())
                        } else {
                            false
                        };

                    // If the mouse is over the hover card, don't clear the hover state.
                    if is_over_hover_card {
                        return;
                    }

                    let mut updated = me
                        .editor
                        .update(ctx, |editor, ctx| editor.clear_hovered_symbol_range(ctx));
                    updated = updated || me.lsp_hover_state.clear();

                    if updated {
                        ctx.notify();
                    }

                    return;
                }

                // If hovering with cmd pressed, trigger goto definition search.
                if *cmd {
                    if me.is_lsp_server_available(ctx) {
                        me.definition_for_hovered_range(*offset, ctx);
                    }
                } else {
                    me.editor.update(ctx, |editor, ctx| {
                        if editor.clear_hovered_symbol_range(ctx) {
                            ctx.notify();
                        }
                    });
                    // Queue hover request for documentation/type info (debounced).
                    if me.is_lsp_server_available(ctx) {
                        // Two conditions where we should early return:
                        // 1. The active lsp hover state already contains the hovered offset.
                        // 2. The lsp hover state is None. Meaning a later movement event cancelled the in progress hover.
                        if me.lsp_hover_state.contains_offset(*offset) {
                            return;
                        }

                        if me.lsp_hover_state.clear() {
                            ctx.notify();
                        }

                        let _ = me.hover_debounce_tx.try_send(*offset);
                        me.lsp_hover_state = LspHoverState::Loading(None);
                    }
                }
            }
            CodeEditorEvent::CommentSaved { comment } => {
                ctx.emit(LocalCodeEditorEvent::CommentSaved {
                    comment: comment.clone(),
                });
            }
            CodeEditorEvent::DeleteComment { id } => {
                ctx.emit(LocalCodeEditorEvent::DeleteComment { id: *id });
            }
            CodeEditorEvent::RequestOpenComment(uuid) => {
                ctx.emit(LocalCodeEditorEvent::RequestOpenComment(*uuid));
            }
            CodeEditorEvent::ViewportUpdated => {
                ctx.emit(LocalCodeEditorEvent::ViewportUpdated);
            }
            CodeEditorEvent::LayoutInvalidated => {
                ctx.emit(LocalCodeEditorEvent::LayoutInvalidated);
            }
            CodeEditorEvent::DelayedRenderingFlushed => {
                ctx.emit(LocalCodeEditorEvent::DelayedRenderingFlushed);
            }
            CodeEditorEvent::VimGotoDefinition
            | CodeEditorEvent::VimFindReferences
            | CodeEditorEvent::VimShowHover => {
                if me.dismiss_lsp_overlays(ctx) {
                    ctx.notify();
                }
                match event {
                    CodeEditorEvent::VimGotoDefinition => me.goto_definition_at_cursor(ctx),
                    CodeEditorEvent::VimFindReferences => me.find_references_at_cursor(ctx),
                    CodeEditorEvent::VimShowHover => me.show_hover_at_cursor(ctx),
                    _ => unreachable!(),
                }
            }
            _ => {}
        });

        let is_new_file = matches!(diff_type, Some(DiffType::Create { .. }));

        let ask_agent = ctx.add_typed_action_view(AskAgentView::new);
        ctx.subscribe_to_view(&ask_agent, |me, _, event, ctx| {
            me.handle_ask_agent_event(event, ctx);
        });
        ctx.subscribe_to_model(&CLIAgentSessionsModel::handle(ctx), |me, _, event, ctx| {
            me.confirm_asked_agent(event, ctx);
        });

        // Set up debounce for hover requests
        let (hover_debounce_tx, hover_debounce_rx) = async_channel::unbounded();
        ctx.spawn_stream_local(
            debounce(HOVER_DEBOUNCE_PERIOD, hover_debounce_rx),
            |me, offset, ctx| me.hover_for_offset(offset, ctx),
            |_, _| {},
        );

        // Set up debounce for auto-save while the user types.
        let (auto_save_debounce_tx, auto_save_debounce_rx) = async_channel::unbounded();
        ctx.spawn_stream_local(
            debounce(AUTO_SAVE_DEBOUNCE_PERIOD, auto_save_debounce_rx),
            |me, (), ctx| me.auto_save_after_delay(ctx),
            |_, _| {},
        );

        let (blame_rest_tx, blame_rest_rx) = async_channel::unbounded();
        ctx.spawn_stream_local(
            debounce(BLAME_REST_PERIOD, blame_rest_rx),
            |me, (), ctx| {
                me.blame_resting = true;
                me.blame_scrolling.set(false);
                me.remap_blame(ctx);
                ctx.notify();
            },
            |_, _| {},
        );

        if ctx.has_singleton_model::<edit_log::EditNotifier>() {
            ctx.subscribe_to_model(&edit_log::EditNotifier::handle(ctx), |me, _, event, ctx| {
                let Some((repo_root, path)) = me.git_location.clone() else {
                    return;
                };
                if event.paths.iter().any(|touched| touched.starts_with(&repo_root)) {
                    me.refresh_blame(repo_root, path, ctx);
                }
            });
        }

        // Re-lint after a typing pause.
        let (lint_debounce_tx, lint_debounce_rx) = async_channel::unbounded();
        ctx.spawn_stream_local(
            debounce(LINT_DEBOUNCE_PERIOD, lint_debounce_rx),
            |me, (), ctx| me.run_lint(ctx),
            |_, _| {},
        );

        // Auto-save when the editor's window is navigated away from (mirrors VS
        // Code's `files.autoSave: onWindowChange`).
        ctx.subscribe_to_model(
            &warpui::windowing::WindowManager::handle(ctx),
            Self::handle_window_focus_change,
        );

        let model = Self {
            editor,
            diff_type,
            is_new_file,
            metadata: None,
            enable_diff_nav_by_default,
            file_loaded: Condition::new(),
            selection_as_context_tooltip: None,
            hover_intel: None,
            was_edited: false,
            base_content_version: None,
            has_remote_conflict: false,
            conflict_banner_mouse_states: Default::default(),
            default_directory: None,
            lsp_servers: Vec::new(),
            sent_lsp_requests: HashMap::new(),
            latest_lsp_request: None,
            completion_item_servers: HashMap::new(),
            footer: None,
            context_menu,
            context_menu_state: Default::default(),
            hover_debounce_tx,
            auto_save_debounce_tx,
            auto_save_in_flight: false,
            lsp_hover_state: LspHoverState::None,
            pending_scroll_on_load: None,
            processed_diagnostics: Vec::new(),
            diagnostic_decorations: Vec::new(),
            lint_diagnostics: Vec::new(),
            lint_debounce_tx,
            lint_failure_shown: None,
            completion_request: None,
            completion_resolve: None,
            signature_help_request: None,
            code_actions_request: None,
            code_action_row_mouse_states: (0..CODE_ACTION_ROWS)
                .map(|_| MouseStateHandle::default())
                .collect(),
            completion_row_mouse_states: (0..completion::VISIBLE_ROWS)
                .map(|_| MouseStateHandle::default())
                .collect(),
            find_references_view: None,
            git_gutter: false,
            git_diff: None,
            commit_diff_path: None,
            split_diff: None,
            agent_blame: None,
            agent_touch: None,
            diff_layout_mouse_states: Default::default(),
            git_base: None,
            git_index: None,
            ask_agent,
            ask_target: None,
            asked: None,
            git_location: None,
            git_base_request: None,
            git_repo_status: None,
            blame: None,
            blame_request: None,
            blame_lines: Default::default(),
            blame_version: None,
            blame_resting: true,
            blame_rest_tx,
            blame_text_mouse: Default::default(),
            blame_tip_mouse: Default::default(),
            blame_remote: None,
            blame_scroll: std::cell::Cell::new(0.),
            blame_scrolling: std::cell::Cell::new(false),
        };

        if let Some(display_mode) = display_mode {
            model.set_display_mode(display_mode, ctx);
        }
        model
    }

    /// Calls LSP goto_definition and spawns a callback with the result.
    /// Returns true if the LSP call was initiated, false if prerequisites weren't met.
    fn call_goto_definition<F>(
        &self,
        lsp_position: lsp::types::Location,
        callback: F,
        ctx: &mut ViewContext<Self>,
    ) -> bool
    where
        F: FnOnce(
                &mut Self,
                anyhow::Result<Vec<lsp::types::DefinitionLocation>>,
                &mut ViewContext<Self>,
            ) + Send
            + 'static,
    {
        let Some(file_path) = self.file_path() else {
            return false;
        };

        let Some(lsp_server) = self.lsp_server_with(LspCapability::Definition, ctx) else {
            return false;
        };

        let future = match lsp_server
            .as_ref(ctx)
            .goto_definition(file_path.to_path_buf(), lsp_position)
        {
            Ok(future) => future,
            Err(e) => {
                report_error!(e.context("Failed to call lsp.goto_definition"));
                return false;
            }
        };

        ctx.spawn(future, callback);
        true
    }

    pub fn definition_for_hovered_range(
        &mut self,
        offset: CharOffset,
        ctx: &mut ViewContext<Self>,
    ) {
        // Early return if user is not moving away from the active hovered range.
        let active_hovered_range = self.editor().as_ref(ctx).hovered_symbol_range(ctx);
        if let Some(range) = active_hovered_range
            && range.contains(&offset)
        {
            return;
        }

        let lsp_position = self
            .editor()
            .as_ref(ctx)
            .offset_to_lsp_position(offset, ctx);

        if cfg!(debug_assertions)
            && let (Some(file_path), Some(lsp_server)) =
                (self.file_path(), self.primary_lsp_server())
        {
            let buffer_version = self.editor().as_ref(ctx).buffer_version(ctx).as_usize();
            lsp_server.as_ref(ctx).log_to_server_log(
                    lsp::LspServerLogLevel::Info,
                    format!(
                        "lsp-sync: gotoDefinition -> server file={} buffer_version={buffer_version} position={}:{}",
                        file_path.display(),
                        lsp_position.line,
                        lsp_position.column,
                    ),
                );
        }

        // Only fetch definition on hover (fast path).
        // Find references is fetched lazily on click as a fallback when at the definition.
        // This follows Zed's approach: cmd-hover shows definition link quickly,
        // and find-references is only fetched when the user clicks and there's no
        // different definition to navigate to.
        self.fetch_definition_for_hover(offset, lsp_position.clone(), ctx);
    }

    /// Fetches goto definition for cmd-hover underline.
    /// On cmd-click: if definition exists and is different from current position, navigate to it.
    /// Otherwise, trigger a lazy find-references fetch.
    fn fetch_definition_for_hover(
        &mut self,
        offset: CharOffset,
        lsp_position: lsp::types::Location,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(file_path) = self.file_path().map(|p| p.to_path_buf()) else {
            return;
        };

        let lsp_position_for_references = lsp_position.clone();
        self.call_goto_definition(
            lsp_position,
            move |me, definition_result, ctx| {
                // Handle definition result - log errors and clear hover on failure
                let definition_locations = match definition_result {
                    Ok(locations) => locations,
                    Err(e) => {
                        log::debug!("Failed to get goto definition: {e}");
                        return;
                    }
                };

                // If no locations returned, clear the hovered symbol range
                if definition_locations.is_empty() {
                    me.editor.update(ctx, |editor, ctx| {
                        if editor.clear_hovered_symbol_range(ctx) {
                            ctx.notify();
                        }
                    });
                    return;
                }

                // Determine highlight range (we know definition_locations is non-empty)
                let editor = me.editor.as_ref(ctx);
                let location = definition_locations.first().unwrap();
                let highlight_range = match &location.origin {
                    Some(range) => {
                        let start = editor.lsp_location_to_offset(&range.start, ctx);
                        let end = editor.lsp_location_to_offset(&range.end, ctx);
                        start.saturating_sub(&CharOffset::from(1))
                            ..end.saturating_sub(&CharOffset::from(1))
                    }
                    None => editor
                        .word_range_at_offset(offset, ctx)
                        .map(|range| {
                            range.start.saturating_sub(&CharOffset::from(1))
                                ..range.end.saturating_sub(&CharOffset::from(1))
                        })
                        .unwrap_or_else(|| offset..offset + 1),
                };

                // Get the LSP position of the hovered offset for comparison
                let hovered_lsp_line = editor.offset_to_lsp_position(offset, ctx).line;

                // Check if definition points to a different location (not the hovered position)
                let has_different_definition = definition_locations.first().is_some_and(|loc| {
                    // Definition is "different" if it's in a different file OR at a different line
                    loc.target.path != file_path || loc.target.location.line != hovered_lsp_line
                });

                let view_id = ctx.view_id();
                let window_id = ctx.window_id();

                // Create the on-click action based on whether we have a definition
                let on_click: Box<dyn Fn(&mut warpui::AppContext)> = if has_different_definition {
                    let target_location = definition_locations.first().unwrap().target.clone();
                    Box::new(move |app| {
                        app.dispatch_typed_action_for_view(
                            window_id,
                            view_id,
                            &LocalCodeEditorAction::NavigateToTarget(target_location.clone()),
                        );
                    })
                } else {
                    // No different definition - on click, lazily fetch find-references as fallback
                    let anchor_offset = highlight_range.start;
                    Box::new(move |app| {
                        app.dispatch_typed_action_for_view(
                            window_id,
                            view_id,
                            &LocalCodeEditorAction::FetchAndShowFindReferences {
                                lsp_position: lsp_position_for_references.clone(),
                                anchor_offset,
                            },
                        );
                    })
                };

                // Set up the hoverable link
                let link = HoverableLink::new(highlight_range).with_on_click(on_click);

                me.editor.update(ctx, |editor, ctx| {
                    if editor.set_hovered_symbol_range(Some(link), ctx) {
                        ctx.notify();
                    }
                });
            },
            ctx,
        );
    }

    /// Lazily fetches find-references and shows the card.
    /// This is called when cmd-clicking on a symbol at its definition
    /// (where go-to-definition has nowhere to navigate to).
    fn fetch_find_references_and_show(
        &mut self,
        lsp_position: lsp::types::Location,
        anchor_offset: CharOffset,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(file_path) = self.file_path().map(|p| p.to_path_buf()) else {
            return;
        };

        let Some(lsp_server) = self.lsp_server_with(LspCapability::References, ctx) else {
            return;
        };

        let references_future = match lsp_server
            .as_ref(ctx)
            .find_references(file_path, lsp_position)
        {
            Ok(future) => future,
            Err(e) => {
                log::info!("Failed to call lsp.find_references: {e}");
                return;
            }
        };

        ctx.spawn(references_future, move |me, references_result, ctx| {
            let references = references_result.ok().unwrap_or_default();

            if references.is_empty() {
                return; // No references found, nothing to show
            }

            // Store the references (view will render automatically when present)
            me.store_find_references_results(references, anchor_offset, ctx);
            ctx.notify();
        });
    }

    /// Stores find references results and prepares the view for display.
    fn store_find_references_results(
        &mut self,
        references: Vec<ReferenceLocation>,
        request_offset: CharOffset,
        ctx: &mut ViewContext<Self>,
    ) {
        // Get workspace root for relative path display from the LSP server
        let workspace_root = self
            .primary_lsp_server()
            .map(|server| server.as_ref(ctx).initial_workspace().to_path_buf());

        // Create the view with editor views as a TypedActionView
        let view = ctx.add_typed_action_view(|ctx| {
            FindReferencesView::new(references, workspace_root, request_offset, ctx)
        });

        // Focus the view to enable keyboard navigation
        ctx.focus(&view);

        // Subscribe to view events
        ctx.subscribe_to_view(&view, |me, _, event, ctx| match event {
            FindReferencesViewEvent::GotoReference(index) => {
                let Some(source_server_id) = me.primary_lsp_server().map(|s| s.as_ref(ctx).id())
                else {
                    log::debug!("No LSP server available for navigate to reference");
                    return;
                };

                if let Some(ref_view) = &me.find_references_view
                    && let Some(reference) = ref_view.as_ref(ctx).get_reference(*index)
                {
                    ctx.emit(LocalCodeEditorEvent::GotoDefinition {
                        path: reference.file_path.clone(),
                        line: reference.line_number.saturating_sub(1), // Convert 1-based to 0-based
                        column: reference.column,
                        source_server_id,
                    });
                    // Close the card after navigation
                    me.find_references_view = None;
                    me.editor.update(ctx, |editor, _ctx| {
                        editor.set_find_references_anchor_offset(None);
                    });
                    ctx.notify();
                }
            }
            FindReferencesViewEvent::CloseRequested => {
                me.close_find_references_card(ctx);
                ctx.notify();
            }
        });

        self.find_references_view = Some(view);
        // Set the anchor offset on the editor so it can cache the gutter position
        self.editor.update(ctx, |editor, _ctx| {
            editor.set_find_references_anchor_offset(Some(request_offset));
        });
        // Don't notify here - the card should only show on cmd-click
    }

    /// Whether the local editor has a corresponding enabled LSP.
    pub fn language_server_enabled(&self) -> bool {
        !self.lsp_servers.is_empty()
    }

    pub(super) fn record_lsp_request(
        &mut self,
        servers: &[ModelHandle<LspServerModel>],
        request: ReplayableRequest,
        app: &AppContext,
    ) {
        let buffer_version = self.editor.as_ref(app).buffer_version(app).as_usize();
        self.latest_lsp_request = Some(request.kind());
        for server in servers {
            self.sent_lsp_requests.insert(
                server.as_ref(app).id(),
                SentLspRequest {
                    request: request.clone(),
                    buffer_version,
                    sent_at: Instant::now(),
                },
            );
        }
    }

    pub(super) fn forget_lsp_request(
        &mut self,
        server: &ModelHandle<LspServerModel>,
        app: &AppContext,
    ) {
        self.sent_lsp_requests.remove(&server.as_ref(app).id());
    }

    /// Re-issues the server's unanswered request once it is back from a crash, after a pause that
    /// lets the document reopen on it first.
    fn schedule_replay(
        &mut self,
        server: ModelHandle<LspServerModel>,
        ctx: &mut ViewContext<Self>,
    ) {
        if server.as_ref(ctx).crash_count() == 0 {
            return;
        }
        let Some(sent) = self.sent_lsp_requests.remove(&server.as_ref(ctx).id()) else {
            return;
        };
        // ponytail: fixed pause for didOpen to go out first; await the open if it ever races.
        let _ = ctx.spawn(Timer::after(REPLAY_DELAY), move |me, _, ctx| {
            let kind = sent.request.kind();
            let current_version = me.editor.as_ref(ctx).buffer_version(ctx).as_usize();
            if !lsp::should_replay(
                kind,
                sent.buffer_version,
                me.latest_lsp_request,
                current_version,
                sent.sent_at.elapsed(),
            ) {
                return;
            }
            log::info!(
                "Re-issuing {kind:?} after {} restarted",
                server.as_ref(ctx).display_name()
            );
            match sent.request {
                ReplayableRequest::Completion(request) => me
                    .editor
                    .update(ctx, |editor, ctx| editor.replay_completions(&request, ctx)),
                ReplayableRequest::SignatureHelp(request) => {
                    me.editor.update(ctx, |editor, ctx| {
                        editor.replay_signature_help(&request, ctx)
                    })
                }
                ReplayableRequest::CodeActions(request) => me
                    .editor
                    .update(ctx, |editor, ctx| editor.replay_code_actions(&request, ctx)),
                ReplayableRequest::Hover(offset) => {
                    me.lsp_hover_state = LspHoverState::Loading(None);
                    me.hover_for_offset(offset, ctx);
                }
                ReplayableRequest::Rename { offset, new_name } => {
                    me.request_rename(offset, new_name, ctx)
                }
            }
        });
    }

    pub(super) fn primary_lsp_server(&self) -> Option<&ModelHandle<LspServerModel>> {
        self.lsp_servers.first()
    }

    /// Ready servers advertising `capability`, highest priority first.
    pub(super) fn lsp_servers_with(
        &self,
        capability: LspCapability,
        app: &AppContext,
    ) -> Vec<ModelHandle<LspServerModel>> {
        self.lsp_servers
            .iter()
            .filter(|server| {
                let server = server.as_ref(app);
                server.is_ready_for_requests() && server.supports(capability)
            })
            .cloned()
            .collect()
    }

    /// The highest-priority ready server advertising `capability`.
    pub(super) fn lsp_server_with(
        &self,
        capability: LspCapability,
        app: &AppContext,
    ) -> Option<ModelHandle<LspServerModel>> {
        self.lsp_servers_with(capability, app).into_iter().next()
    }

    /// Sends the editor's completion request to the language server, cancelling any request still
    /// in flight, and hands the answer back to the editor under the same id.
    fn request_completions(&mut self, request: CompletionRequest, ctx: &mut ViewContext<Self>) {
        if let Some(previous) = self.completion_request.take() {
            previous.abort();
        }
        self.completion_request = self.send_completion_request(request, ctx);
        if self.completion_request.is_none() {
            self.editor
                .update(ctx, |editor, ctx| editor.close_completions(ctx));
        }
    }

    fn send_completion_request(
        &mut self,
        request: CompletionRequest,
        ctx: &mut ViewContext<Self>,
    ) -> Option<warpui::r#async::SpawnedFutureHandle> {
        let file_path = self.file_path().map(Path::to_path_buf)?;
        let servers = self.lsp_servers_with(LspCapability::Completion, ctx);
        if servers.is_empty() {
            return None;
        }
        let mut triggers: Vec<String> = servers
            .iter()
            .flat_map(|server| server.as_ref(ctx).completion_trigger_characters())
            .collect();
        triggers.sort();
        triggers.dedup();
        self.editor
            .update(ctx, |editor, _| editor.set_completion_triggers(triggers));

        let position = self
            .editor
            .as_ref(ctx)
            .offset_to_lsp_position(request.cursor, ctx);
        let mut requested = Vec::new();
        let mut futures = Vec::new();
        for server in servers {
            match server.as_ref(ctx).completion(
                file_path.clone(),
                position.clone(),
                request.trigger_character.clone(),
            ) {
                Ok(future) => {
                    requested.push(server);
                    futures.push(future);
                }
                Err(error) => log::debug!("Completion not requested: {error}"),
            }
        }
        if futures.is_empty() {
            return None;
        }
        self.record_lsp_request(
            &requested,
            ReplayableRequest::Completion(request.clone()),
            ctx,
        );

        let id = request.id;
        let handle = ctx.spawn(
            futures::future::join_all(futures),
            move |me, results, ctx| {
                me.completion_request = None;
                let answers = results
                    .into_iter()
                    .zip(&requested)
                    .map(|(result, server)| {
                        if result.is_ok() {
                            me.forget_lsp_request(server, ctx);
                        }
                        result
                            .inspect_err(|error| {
                                log::warn!("textDocument/completion failed: {error}")
                            })
                            .ok()
                            .flatten()
                    })
                    .collect();
                let (items, is_incomplete) = lsp::merge_completions(answers);
                me.completion_item_servers.clear();
                let items = items
                    .into_iter()
                    .map(|(source, item)| {
                        me.completion_item_servers
                            .entry(item.label.clone())
                            .or_insert_with(|| requested[source].clone());
                        item
                    })
                    .collect();
                me.editor.update(ctx, |editor, ctx| {
                    editor.show_completions(id, items, is_incomplete, ctx)
                });
            },
        );
        Some(handle)
    }

    /// Resolves the selected completion item after a short pause, so documentation and edits the
    /// server computes lazily reach the menu. A newer selection aborts the pending resolve.
    fn schedule_completion_resolve(&mut self, ctx: &mut ViewContext<Self>) {
        let target = self
            .editor
            .as_ref(ctx)
            .completion_menu()
            .resolve_target()
            .map(|(key, item)| (key, item.clone()));
        let pending = self.completion_resolve.as_ref().map(|(key, _)| *key);
        if pending == target.as_ref().map(|(key, _)| *key) {
            return;
        }
        if let Some((_, handle)) = self.completion_resolve.take() {
            handle.abort();
        }
        let Some((key, item)) = target else {
            return;
        };
        let Some(lsp_server) = self
            .completion_item_servers
            .get(&item.label)
            .or(self.primary_lsp_server())
            .cloned()
        else {
            return;
        };
        let server = lsp_server.as_ref(ctx);
        if !server.is_ready_for_requests() || !server.supports_completion_resolve() {
            return;
        }
        let Ok(future) = server.resolve_completion_item(item) else {
            return;
        };
        let handle = ctx.spawn(
            async move {
                Timer::after(COMPLETION_RESOLVE_DELAY).await;
                future.await
            },
            move |me, result, ctx| {
                me.completion_resolve = None;
                let resolved = result
                    .inspect_err(|error| log::warn!("completionItem/resolve failed: {error}"))
                    .ok();
                me.editor.update(ctx, |editor, ctx| {
                    editor.merge_resolved_completion(key, resolved, ctx)
                });
            },
        );
        self.completion_resolve = Some((key, handle));
    }

    /// Sends the request, or closes the editor's pending signature help state when it cannot be sent.
    fn request_signature_help(
        &mut self,
        request: SignatureHelpRequest,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Some(previous) = self.signature_help_request.take() {
            previous.abort();
        }
        self.signature_help_request = self.send_signature_help_request(request, ctx);
        if self.signature_help_request.is_none() {
            self.editor
                .update(ctx, |editor, ctx| editor.close_signature_help(ctx));
        }
    }

    fn send_signature_help_request(
        &mut self,
        request: SignatureHelpRequest,
        ctx: &mut ViewContext<Self>,
    ) -> Option<warpui::r#async::SpawnedFutureHandle> {
        let (Some(lsp_server), Some(file_path)) = (
            self.lsp_server_with(LspCapability::SignatureHelp, ctx),
            self.file_path().map(Path::to_path_buf),
        ) else {
            return None;
        };
        let triggers = lsp_server.as_ref(ctx).signature_help_trigger_characters();
        self.editor.update(ctx, |editor, _| {
            editor.set_signature_help_triggers(triggers)
        });

        let editor = self.editor.as_ref(ctx);
        let is_retrigger = editor.signature_help().shown().is_some();
        let position = editor.offset_to_lsp_position(request.cursor, ctx);
        let future = match lsp_server.as_ref(ctx).signature_help(
            file_path,
            position,
            request.trigger_character.clone(),
            is_retrigger,
        ) {
            Ok(future) => future,
            Err(error) => {
                log::debug!("Signature help not requested: {error}");
                return None;
            }
        };
        self.record_lsp_request(
            std::slice::from_ref(&lsp_server),
            ReplayableRequest::SignatureHelp(request.clone()),
            ctx,
        );

        let id = request.id;
        let handle = ctx.spawn(future, move |me, result, ctx| {
            me.signature_help_request = None;
            let help = match result {
                Ok(help) => {
                    me.forget_lsp_request(&lsp_server, ctx);
                    help
                }
                Err(error) => {
                    log::warn!("textDocument/signatureHelp failed: {error}");
                    None
                }
            };
            me.editor
                .update(ctx, |editor, ctx| editor.show_signature_help(id, help, ctx));
        });
        Some(handle)
    }

    /// Above the call, flipping below, so it does not cover the completion menu.
    fn render_signature_help(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let editor = self.editor.as_ref(app);
        let (signature, anchor) = editor.signature_help().shown()?;
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let mono = appearance.monospace_font_family();
        let size = appearance.monospace_font_size();
        let main = theme.active_ui_text_color();
        let sub = theme.disabled_ui_text_color();

        let mut label_row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_constrain_horizontal_bounds_to_parent(true);
        let chars: Vec<char> = signature.label.chars().collect();
        let mut piece = |text: String, highlighted: bool| {
            if text.is_empty() {
                return;
            }
            let color = if highlighted { theme.accent() } else { main };
            let mut element = Text::new_inline(text, mono, size).with_color(color.into());
            if highlighted {
                element = element.with_style(Properties::default().weight(Weight::Bold));
            }
            label_row.add_child(element.finish());
        };
        match &signature.active_parameter {
            Some(range) => {
                piece(chars[..range.start].iter().collect(), false);
                piece(chars[range.clone()].iter().collect(), true);
                piece(chars[range.end..].iter().collect(), false);
            }
            None => piece(signature.label.clone(), false),
        }
        if let Some((index, count)) = signature.position {
            label_row.add_child(
                Container::new(
                    Text::new_inline(
                        format!("{index} of {count}"),
                        appearance.ui_font_family(),
                        appearance.ui_font_size() - 1.,
                    )
                    .with_color(sub.into())
                    .finish(),
                )
                .with_margin_left(12.)
                .finish(),
            );
        }

        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(label_row.finish());
        if let Some(documentation) = &signature.parameter_documentation {
            column.add_child(
                Container::new(
                    Text::new(
                        documentation.clone(),
                        appearance.ui_font_family(),
                        appearance.ui_font_size(),
                    )
                    .with_color(sub.into())
                    .finish(),
                )
                .with_margin_top(4.)
                .finish(),
            );
        }

        let card = Container::new(
            ConstrainedBox::new(Clipped::new(column.finish()).finish())
                .with_max_width(SIGNATURE_HELP_MAX_WIDTH)
                .with_max_height(SIGNATURE_HELP_MAX_HEIGHT)
                .finish(),
        )
        .with_horizontal_padding(8.)
        .with_vertical_padding(6.)
        .with_background(theme.background())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
        .with_border(Border::all(1.).with_border_fill(theme.outline()))
        .finish();
        self.anchored_overlay(card, anchor, AnchoredPlacement::AboveStart, None, app)
    }

    /// Asks the server for the actions at the cursor, passing the diagnostics that cover it so
    /// quick fixes come back first.
    fn request_code_actions(&mut self, request: CodeActionsRequest, ctx: &mut ViewContext<Self>) {
        if let Some(previous) = self.code_actions_request.take() {
            previous.abort();
        }
        self.code_actions_request = self.send_code_actions_request(request, ctx);
        if self.code_actions_request.is_none() {
            self.editor
                .update(ctx, |editor, ctx| editor.close_code_actions(ctx));
        }
    }

    fn send_code_actions_request(
        &mut self,
        request: CodeActionsRequest,
        ctx: &mut ViewContext<Self>,
    ) -> Option<warpui::r#async::SpawnedFutureHandle> {
        let file_path = self.file_path().map(Path::to_path_buf)?;
        let position = self
            .editor
            .as_ref(ctx)
            .offset_to_lsp_position(request.cursor, ctx);
        let lsp_position = position.clone().into_lsp();
        let mut requested = Vec::new();
        let mut futures = Vec::new();
        for handle in self.lsp_servers_with(LspCapability::CodeAction, ctx) {
            let future = {
                let server = handle.as_ref(ctx);
                let diagnostics = server
                    .diagnostics_for_path(&file_path)
                    .ok()
                    .flatten()
                    .map(|document| {
                        document
                            .diagnostics
                            .iter()
                            .filter(|diagnostic| {
                                diagnostic.range.start <= lsp_position
                                    && lsp_position <= diagnostic.range.end
                            })
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                server.code_actions(file_path.clone(), position.clone(), diagnostics)
            };
            match future {
                Ok(future) => {
                    requested.push(handle);
                    futures.push(future);
                }
                Err(error) => log::debug!("Code actions not requested: {error}"),
            }
        }
        if futures.is_empty() {
            return None;
        }
        self.record_lsp_request(
            &requested,
            ReplayableRequest::CodeActions(request.clone()),
            ctx,
        );

        let id = request.id;
        let handle = ctx.spawn(
            futures::future::join_all(futures),
            move |me, results, ctx| {
                me.code_actions_request = None;
                let actions: Vec<_> = results
                    .into_iter()
                    .zip(&requested)
                    .flat_map(|(result, server)| {
                        if result.is_ok() {
                            me.forget_lsp_request(server, ctx);
                        }
                        result
                            .inspect_err(|error| {
                                log::warn!("textDocument/codeAction failed: {error}")
                            })
                            .unwrap_or_default()
                    })
                    .collect();
                me.editor.update(ctx, |editor, ctx| {
                    editor.show_code_actions(id, actions, ctx)
                });
            },
        );
        Some(handle)
    }

    /// Applies the action's edits to this file. Edits to other files are reported, not applied,
    /// until the editor can open and save buffers it does not show.
    fn apply_code_action(&mut self, action: &lsp_types::CodeAction, ctx: &mut ViewContext<Self>) {
        if let Some(edit) = &action.edit {
            self.apply_workspace_edit(edit, &action.title, ctx);
        }
    }

    /// Applies a server edit everywhere it reaches: this file as one undoable step, other open
    /// files in their buffers, files that are not open directly on disk.
    fn apply_workspace_edit(
        &mut self,
        edit: &lsp_types::WorkspaceEdit,
        title: &str,
        ctx: &mut ViewContext<Self>,
    ) {
        let own_file = self.file_path().map(Path::to_path_buf);
        let (own_edits, outcome) = workspace_edit::apply_except_own(edit, own_file.as_deref(), ctx);
        if !own_edits.is_empty() {
            self.editor.update(ctx, |editor, ctx| {
                editor.apply_lsp_text_edits(&own_edits, ctx)
            });
        }
        if !outcome.failures.is_empty() {
            ctx.emit(LocalCodeEditorEvent::ActionNotApplied {
                message: format!(
                    "\"{title}\" could not change {}: {}",
                    if outcome.failures.len() == 1 {
                        "one file"
                    } else {
                        "some files"
                    },
                    outcome.failures.join("; ")
                ),
            });
        }
    }

    fn request_rename(
        &mut self,
        offset: CharOffset,
        new_name: String,
        ctx: &mut ViewContext<Self>,
    ) {
        let (Some(lsp_server), Some(file_path)) = (
            self.lsp_server_with(LspCapability::Rename, ctx),
            self.file_path().map(Path::to_path_buf),
        ) else {
            return;
        };
        let server = lsp_server.as_ref(ctx);
        let position = self.editor.as_ref(ctx).offset_to_lsp_position(offset, ctx);
        let future = match server.rename(file_path, position, new_name.clone()) {
            Ok(future) => future,
            Err(error) => {
                log::debug!("Rename not requested: {error}");
                return;
            }
        };
        self.record_lsp_request(
            std::slice::from_ref(&lsp_server),
            ReplayableRequest::Rename {
                offset,
                new_name: new_name.clone(),
            },
            ctx,
        );
        // Dropping the handle leaves the request running; a rename is never superseded.
        let _ = ctx.spawn(future, move |me, result, ctx| match result {
            Ok(Some(edit)) => {
                me.forget_lsp_request(&lsp_server, ctx);
                me.apply_workspace_edit(&edit, "Rename", ctx)
            }
            Ok(None) => {
                me.forget_lsp_request(&lsp_server, ctx);
                ctx.emit(LocalCodeEditorEvent::ActionNotApplied {
                    message: "Nothing to rename here".to_string(),
                })
            }
            Err(error) => ctx.emit(LocalCodeEditorEvent::ActionNotApplied {
                message: format!("Rename to \"{new_name}\" failed: {error}"),
            }),
        });
    }

    /// Below the cursor, flipping above.
    fn render_code_actions_menu(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let menu = self.editor.as_ref(app).code_actions();
        if !menu.is_open() {
            return None;
        }
        let anchor = menu.anchor()?;
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();

        let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for ((row, action, selected), mouse_state) in
            menu.rows().zip(&self.code_action_row_mouse_states)
        {
            let mut container = Container::new(
                Text::new_inline(
                    action.title.clone(),
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_color(theme.active_ui_text_color().into())
                .with_clip(warpui::text_layout::ClipConfig::end())
                .finish(),
            )
            .with_horizontal_padding(8.)
            .with_vertical_padding(4.);
            if selected {
                container = container.with_background(theme.surface_2());
            }
            rows.add_child(
                Hoverable::new(mouse_state.clone(), |_| container.finish())
                    .on_click(move |ctx, _, _| {
                        ctx.dispatch_typed_action(LocalCodeEditorAction::CodeActionAcceptRow(row));
                    })
                    .finish(),
            );
        }

        let card = Container::new(
            ConstrainedBox::new(Clipped::new(rows.finish()).finish())
                .with_width(CODE_ACTIONS_MENU_WIDTH)
                .with_max_height(CODE_ACTIONS_MENU_MAX_HEIGHT)
                .finish(),
        )
        .with_vertical_padding(4.)
        .with_background(theme.background())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
        .with_border(Border::all(1.).with_border_fill(theme.outline()))
        .finish();
        self.anchored_overlay(
            card,
            anchor,
            AnchoredPlacement::BelowStart,
            Some(CODE_ACTIONS_MENU_MAX_HEIGHT),
            app,
        )
    }

    /// The menu below the word being completed, flipping above, with the selected item's
    /// documentation to its right, flipping left and dropped when neither side has room.
    fn render_completion_overlay(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let editor = self.editor.as_ref(app);
        let menu = self.render_completion_menu(COMPLETION_MENU_WIDTH, app)?;
        let anchor = editor.completion_menu().anchor()?;
        let bounds = editor.character_bounds_in_viewport(anchor, app)?;
        let mut overlay = Anchored::new(menu, bounds, AnchoredPlacement::BelowStart)
            .relative_to(self.overlay_anchor_id())
            .with_margin(OVERLAY_MARGIN)
            .with_height_bounds(
                OVERLAY_MIN_LINES * bounds.height(),
                COMPLETION_MENU_MAX_HEIGHT,
            );
        if let Some(docs) = self.render_completion_docs(app) {
            overlay = overlay.with_side_child(docs, COMPLETION_DOCS_GAP);
        }
        Some(overlay.finish())
    }

    /// The selected item's detail (first line, monospace) and documentation, clipped to the
    /// card's size. `None` when the item has neither.
    fn render_completion_docs(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let item = self.editor.as_ref(app).completion_menu().selected_item()?;
        let detail = item
            .detail
            .as_deref()
            .and_then(|detail| detail.lines().next())
            .map(str::trim)
            .filter(|line| !line.is_empty());
        let documentation = item.documentation.as_ref().and_then(|documentation| {
            let (value, is_markdown) = match documentation {
                lsp_types::Documentation::String(text) => (text, false),
                lsp_types::Documentation::MarkupContent(content) => (
                    &content.value,
                    content.kind == lsp_types::MarkupKind::Markdown,
                ),
            };
            let value = value.trim();
            (!value.is_empty()).then(|| {
                let plain = || {
                    FormattedText::new([markdown_parser::FormattedTextLine::Line(vec![
                        markdown_parser::FormattedTextFragment::plain_text(value),
                    ])])
                };
                if is_markdown {
                    markdown_parser::parse_markdown(value).unwrap_or_else(|_| plain())
                } else {
                    plain()
                }
            })
        });
        if detail.is_none() && documentation.is_none() {
            return None;
        }

        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        if let Some(detail) = detail {
            column.add_child(
                Text::new_inline(
                    detail.to_string(),
                    appearance.monospace_font_family(),
                    appearance.monospace_font_size(),
                )
                .with_color(theme.active_ui_text_color().into())
                .with_clip(warpui::text_layout::ClipConfig::end())
                .finish(),
            );
        }
        if let Some(documentation) = documentation {
            let mut text = Container::new(
                FormattedTextElement::new(
                    documentation,
                    appearance.ui_font_size(),
                    appearance.ui_font_family(),
                    appearance.monospace_font_family(),
                    theme.disabled_ui_text_color().into(),
                    HighlightedHyperlink::default(),
                )
                .finish(),
            );
            if detail.is_some() {
                text = text.with_margin_top(4.);
            }
            column.add_child(text.finish());
        }

        Some(
            ConstrainedBox::new(
                Container::new(Clipped::new(column.finish()).finish())
                    .with_horizontal_padding(8.)
                    .with_vertical_padding(6.)
                    .with_background(theme.background())
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                    .with_border(Border::all(1.).with_border_fill(theme.outline()))
                    .finish(),
            )
            .with_width(COMPLETION_DOCS_WIDTH)
            .with_max_height(COMPLETION_MENU_MAX_HEIGHT)
            .finish(),
        )
    }

    fn render_completion_menu(&self, width: f32, app: &AppContext) -> Option<Box<dyn Element>> {
        let editor = self.editor.as_ref(app);
        let menu = editor.completion_menu();
        if !menu.is_open() {
            return None;
        }
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let syntax = CodeEditorModel::syntax_highlighting_color_map(app);
        let muted: ColorU = theme.disabled_ui_text_color().into();
        let icon_size = appearance.monospace_font_size();

        let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for ((row, item, selected), mouse_state) in
            menu.visible_rows().zip(&self.completion_row_mouse_states)
        {
            let (icon, role) = completion::icon_for_kind(item.kind);
            let icon_color = match role {
                completion::ColourRole::Function => syntax.function_color,
                completion::ColourRole::Type => syntax.type_color,
                completion::ColourRole::Keyword => syntax.keyword_color,
                completion::ColourRole::Property => syntax.property_color,
                completion::ColourRole::Constant => syntax.number_color,
                completion::ColourRole::Muted => muted,
            };
            let mut line = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_constrain_horizontal_bounds_to_parent(true)
                .with_child(
                    Container::new(
                        ConstrainedBox::new(
                            icon.to_warpui_icon(ThemeFill::Solid(icon_color)).finish(),
                        )
                        .with_width(icon_size)
                        .with_height(icon_size)
                        .finish(),
                    )
                    .with_margin_right(6.)
                    .finish(),
                )
                .with_child(
                    Shrinkable::new(
                        3.,
                        Text::new_inline(
                            item.label.clone(),
                            appearance.monospace_font_family(),
                            appearance.monospace_font_size(),
                        )
                        .with_color(theme.active_ui_text_color().into())
                        .with_clip(warpui::text_layout::ClipConfig::end())
                        .with_single_highlight(
                            warpui::elements::Highlight::new()
                                .with_properties(Properties::default().weight(Weight::Bold)),
                            menu.label_match_positions(row).to_vec(),
                        )
                        .finish(),
                    )
                    .finish(),
                );
            if let Some(detail) = &item.detail {
                line.add_child(
                    Shrinkable::new(
                        1.,
                        Container::new(
                            Text::new_inline(
                                detail.clone(),
                                appearance.ui_font_family(),
                                appearance.ui_font_size() - 1.,
                            )
                            .with_color(theme.disabled_ui_text_color().into())
                            .with_clip(warpui::text_layout::ClipConfig::end())
                            .finish(),
                        )
                        .with_margin_left(12.)
                        .finish(),
                    )
                    .finish(),
                );
            }
            let mut container = Container::new(line.finish())
                .with_horizontal_padding(8.)
                .with_vertical_padding(3.);
            if selected {
                container = container.with_background(theme.surface_2());
            }
            rows.add_child(
                Hoverable::new(mouse_state.clone(), |_| container.finish())
                    .on_click(move |ctx, _, _| {
                        ctx.dispatch_typed_action(LocalCodeEditorAction::CompletionAcceptRow(row));
                    })
                    .finish(),
            );
        }

        Some(
            Container::new(
                ConstrainedBox::new(rows.finish())
                    .with_width(width)
                    .finish(),
            )
            .with_vertical_padding(4.)
            .with_background(theme.background())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
            .with_border(Border::all(1.).with_border_fill(theme.outline()))
            .finish(),
        )
    }

    fn render_editor_child(&self, app: &AppContext) -> Box<dyn Element> {
        let editor = match &self.split_diff {
            Some(split) => ChildView::new(split).finish(),
            None => SavePosition::new(
                ChildView::new(&self.editor).finish(),
                &self.overlay_anchor_id(),
            )
            .finish(),
        };
        if self.git_diff.is_none() {
            return editor;
        }
        let toggle = split_diff::render_layout_toggle(
            self.split_diff.is_some(),
            &self.diff_layout_mouse_states,
            LocalCodeEditorAction::SetSideBySideDiff,
            Appearance::as_ref(app),
        );
        Flex::column()
            .with_child(toggle)
            .with_child(Shrinkable::new(1., editor).finish())
            .finish()
    }

    /// Saved position of the editor view that overlay anchors are measured from.
    fn overlay_anchor_id(&self) -> String {
        format!("code_editor_overlay_anchor_{}", self.editor.id())
    }

    /// Wraps `card` in an [`Anchored`] against the character at `offset`, laid out with this
    /// frame's text layout and snapped to the window. With `max_height`, the card shrinks to the
    /// room left by the window, down to [`OVERLAY_MIN_LINES`] lines.
    fn anchored_overlay(
        &self,
        card: Box<dyn Element>,
        offset: CharOffset,
        placement: AnchoredPlacement,
        max_height: Option<f32>,
        app: &AppContext,
    ) -> Option<Box<dyn Element>> {
        let bounds = self
            .editor
            .as_ref(app)
            .character_bounds_in_viewport(offset, app)?;
        let mut overlay = Anchored::new(card, bounds, placement)
            .relative_to(self.overlay_anchor_id())
            .with_margin(OVERLAY_MARGIN);
        if let Some(max_height) = max_height {
            overlay = overlay.with_height_bounds(OVERLAY_MIN_LINES * bounds.height(), max_height);
        }
        Some(overlay.finish())
    }

    /// The hover card above the hovered symbol, flipping below.
    fn anchored_hover_tooltip(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let LspHoverState::Loaded {
            hovered_offset_range,
            ..
        } = &self.lsp_hover_state
        else {
            return None;
        };
        let tooltip = self.render_hover_tooltip(app)?;
        self.anchored_overlay(
            tooltip,
            hovered_offset_range.start,
            AnchoredPlacement::AboveStart,
            None,
            app,
        )
    }

    /// Get the positioning for the find references card based on the request offset.
    /// Anchors horizontally at the gutter start, positioned below the anchor line.
    /// Returns None if the anchor is outside the visible viewport area.
    fn find_references_card_positioning(&self, app: &AppContext) -> Option<OffsetPositioning> {
        let view = self.find_references_view.as_ref()?;
        let offset = view.as_ref(app).request_offset();

        // Get the bounds of the offset in viewport coordinates.
        let bounds = self
            .editor
            .as_ref(app)
            .character_bounds_in_viewport(offset, app)?;

        // Get the viewport height to check if the anchor is within the visible area.
        // The bounds are viewport-relative (scroll offset subtracted), so:
        // - origin_y < 0 means the anchor is above the viewport
        // - origin_y > viewport_height means the anchor is below the viewport
        let viewport_height = self
            .editor
            .as_ref(app)
            .viewport_height(app)
            .unwrap_or(f32::MAX);

        // Check if the anchor is within the visible viewport area.
        // We check if the bottom of the anchor line (max_y) is visible.
        if bounds.origin_y() > viewport_height || bounds.max_y() < 0.0 {
            // Anchor is outside the viewport, don't show the card.
            return None;
        }

        // Position the card at the gutter start (x=0), below the symbol.
        // Use ParentByPosition so the card spans the full width of the editor.
        Some(OffsetPositioning::offset_from_parent(
            Vector2F::new(0., bounds.max_y()),
            ParentOffsetBounds::ParentByPosition,
            ParentAnchor::TopLeft,
            ChildAnchor::TopLeft,
        ))
    }

    /// Connects every registered server for the file's language that is not connected yet, and
    /// asks for the rest to be started.
    fn try_connect_lsp_server(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(path) = self.file_path().map(|p| p.to_path_buf()) else {
            return;
        };
        let servers = LspManagerModel::as_ref(ctx).servers_for_path(&path, ctx);
        let wanted = LanguageId::from_path(&path)
            .map(|language| lsp::registry().servers_for(language).len())
            .unwrap_or_default();
        if servers.len() < wanted {
            #[cfg(feature = "local_fs")]
            Self::start_lsp_for_path(path.clone(), ctx);
        }

        let connected: Vec<_> = self
            .lsp_servers
            .iter()
            .map(|server| server.as_ref(ctx).id())
            .collect();
        let new_servers: Vec<_> = servers
            .iter()
            .filter(|server| !connected.contains(&server.as_ref(ctx).id()))
            .cloned()
            .collect();
        if new_servers.is_empty() {
            return;
        }

        for lsp_server in &new_servers {
            // Connect the footer before any document opens so it shows Failed too.
            if let Some(footer) = &self.footer {
                footer.update(ctx, |footer, ctx| {
                    footer.subscribe_to_server_events(lsp_server, ctx)
                });
            }
            ctx.subscribe_to_model(lsp_server, |me, server, event, ctx| match event {
                LspEvent::DiagnosticsUpdated { path: updated_path } => {
                    if me.file_path() == Some(updated_path.as_path()) {
                        me.refresh_diagnostics(ctx);
                    }
                }
                LspEvent::Started => me.schedule_replay(server, ctx),
                LspEvent::Starting
                | LspEvent::BackgroundTaskUpdated
                | LspEvent::Idle
                | LspEvent::Stopped
                | LspEvent::Failed(_) => {}
            });
        }
        let order: Vec<_> = servers
            .iter()
            .map(|server| server.as_ref(ctx).id())
            .collect();
        self.lsp_servers.extend(new_servers);
        self.lsp_servers.sort_by_key(|server| {
            let id = server.as_ref(ctx).id();
            order.iter().position(|candidate| *candidate == id)
        });

        if let Some(server) = self.lsp_server_with(LspCapability::SignatureHelp, ctx) {
            let triggers = server.as_ref(ctx).signature_help_trigger_characters();
            self.editor.update(ctx, |editor, _| {
                editor.set_signature_help_triggers(triggers)
            });
        }
        let triggers: Vec<String> = self
            .lsp_servers
            .iter()
            .flat_map(|server| server.as_ref(ctx).completion_trigger_characters())
            .collect();
        self.editor
            .update(ctx, |editor, _| editor.set_completion_triggers(triggers));

        // didOpen is handled by GlobalBufferModel, which owns the document lifecycle.
        self.refresh_diagnostics(ctx);
    }

    /// Subscribe to manager event updates so we could automatically connect when a server is started.
    fn subscribe_to_lsp_manager_updates(&self, ctx: &mut ViewContext<Self>) {
        let lsp_manager = LspManagerModel::handle(ctx);
        ctx.subscribe_to_model(&lsp_manager, |me, _, event, ctx| {
            let Some(file_path) = me.file_path() else {
                return;
            };
            match event {
                LspManagerModelEvent::ServerStarted(path) if file_path.starts_with(path) => {
                    // Make sure we don't connect lsp server when the file content hasn't been loaded yet.
                    if me.base_content_version.is_some() {
                        me.try_connect_lsp_server(ctx);
                    }
                    ctx.notify();
                }
                LspManagerModelEvent::ServerStopped(path) if file_path.starts_with(path) => {
                    ctx.notify();
                }
                LspManagerModelEvent::ServerRemoved { server_id, .. } => {
                    let before = me.lsp_servers.len();
                    me.lsp_servers
                        .retain(|server| server.as_ref(ctx).id() != *server_id);
                    if me.lsp_servers.len() != before {
                        if let Some(footer) = &me.footer {
                            footer.update(ctx, |footer, ctx| {
                                footer.clear_server_subscription(*server_id, ctx);
                            });
                        }
                        me.refresh_diagnostics(ctx);
                        ctx.notify();
                    }
                }
                _ => (),
            }
        });
    }

    fn is_lsp_server_available(&self, ctx: &mut ViewContext<Self>) -> bool {
        self.lsp_servers
            .iter()
            .any(|server| server.as_ref(ctx).is_ready_for_requests())
    }

    /// Formats with the project's own tools when it has any, otherwise with the language server,
    /// then saves. Formatting never blocks the save: any failure is reported and the buffer is
    /// written as is.
    fn format_and_save(&mut self, file_id: FileId, ctx: &mut ViewContext<Self>) {
        if !*CodeSettings::as_ref(ctx).format_on_save {
            self.perform_save(file_id, ctx);
            return;
        }

        let Some(file_path) = self.file_path() else {
            self.perform_save(file_id, ctx);
            return;
        };

        let tool_settings = CodeSettings::as_ref(ctx).tools.value().to_tools_settings();
        let Some(resolving) = format_service::tools_for(file_path, tool_settings, ctx) else {
            self.format_with_lsp_and_save(file_id, ctx);
            return;
        };
        let file_path = file_path.to_path_buf();
        ctx.spawn(resolving, move |me, tools, ctx| {
            me.format_with_tools_and_save(file_id, &file_path, tools, ctx);
        });
    }

    fn format_with_tools_and_save(
        &mut self,
        file_id: FileId,
        file_path: &Path,
        tools: FileTools,
        ctx: &mut ViewContext<Self>,
    ) {
        for warning in &tools.set.warnings {
            ctx.emit(LocalCodeEditorEvent::FormatFailed {
                message: warning.clone(),
            });
        }
        if tools.set.formatters.is_empty() {
            log::info!(
                "No project formatter for {}; falling back to the language server",
                file_path.display()
            );
            self.format_with_lsp_and_save(file_id, ctx);
            return;
        }

        let invocations = tools.invocations(&tools.set.formatters, file_path);
        let editor = self.editor.as_ref(ctx);
        let text = editor.text(ctx).into_string();
        let version = editor.version(ctx);

        ctx.spawn(
            format_service::run_formatters(invocations, text.clone()),
            move |me, outcome, ctx| {
                match outcome {
                    FormatOutcome::Unchanged => {}
                    FormatOutcome::Formatted {
                        text: formatted,
                        tools,
                    } => {
                        if me.editor.as_ref(ctx).version(ctx) == version {
                            me.apply_text_edits(
                                format_service::edits_between(&text, &formatted),
                                ctx,
                            );
                            log::info!("Formatted with {}", tools.join(", "));
                        } else {
                            log::info!("Buffer changed while formatting; saving unformatted");
                        }
                    }
                    FormatOutcome::Failed { tool, message } => {
                        log::warn!("{tool} failed: {message}");
                        ctx.emit(LocalCodeEditorEvent::FormatFailed {
                            message: format!("{tool}: {message}"),
                        });
                    }
                }
                me.perform_save(file_id, ctx);
            },
        );
    }

    /// Runs the project's linters over the current buffer and merges their findings into the
    /// diagnostics. A result for a buffer that has changed since is dropped; the change already
    /// queued a newer run.
    fn run_lint(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(file_path) = self.file_path() else {
            return;
        };
        let tool_settings = CodeSettings::as_ref(ctx).tools.value().to_tools_settings();
        let Some(resolving) = format_service::tools_for(file_path, tool_settings, ctx) else {
            return;
        };
        let file_path = file_path.to_path_buf();
        ctx.spawn(resolving, move |me, tools, ctx| {
            me.lint_with_tools(&file_path, tools, ctx);
        });
    }

    fn lint_with_tools(&mut self, file_path: &Path, tools: FileTools, ctx: &mut ViewContext<Self>) {
        if tools.set.linters.is_empty() {
            if !self.lint_diagnostics.is_empty() {
                self.lint_diagnostics.clear();
                self.refresh_diagnostics(ctx);
            }
            return;
        }

        let invocations = tools.invocations(&tools.set.linters, file_path);
        let editor = self.editor.as_ref(ctx);
        let text = editor.text(ctx).into_string();
        let version = editor.version(ctx);

        ctx.spawn(
            lint_service::run_linters(invocations, text),
            move |me, outcome, ctx| {
                if me.editor.as_ref(ctx).version(ctx) != version {
                    return;
                }
                let diagnostics: Vec<_> = outcome
                    .diagnostics
                    .iter()
                    .map(|diagnostic| me.processed_from_lint(diagnostic, ctx))
                    .collect();
                me.lint_diagnostics = diagnostics;
                me.refresh_diagnostics(ctx);
                for failure in outcome.failures {
                    log::warn!("{failure}");
                    if me.lint_failure_shown.as_deref() != Some(failure.as_str()) {
                        me.lint_failure_shown = Some(failure.clone());
                        ctx.emit(LocalCodeEditorEvent::LintFailed { message: failure });
                    }
                }
            },
        );
    }

    fn format_with_lsp_and_save(&mut self, file_id: FileId, ctx: &mut ViewContext<Self>) {
        let (Some(lsp_server), Some(file_path)) = (
            self.lsp_server_with(LspCapability::Formatting, ctx),
            self.file_path(),
        ) else {
            self.perform_save(file_id, ctx);
            return;
        };
        let file_path_for_format = file_path.to_path_buf();

        let (tab_size, insert_spaces) = match self.editor.as_ref(ctx).indent_unit(ctx) {
            IndentUnit::Tab => (1, false),
            IndentUnit::Space(num) => (num, true),
        };

        // Create default formatting options
        let formatting_options = FormattingOptions {
            tab_size: tab_size as u32,
            insert_spaces,
            properties: Default::default(),
            // TODO: These should eventually come from user settings.
            trim_trailing_whitespace: Some(true),
            insert_final_newline: Some(true),
            trim_final_newlines: Some(true),
        };

        let format_future = match lsp_server
            .as_ref(ctx)
            .format_document(file_path_for_format, formatting_options)
        {
            Ok(future) => future,
            Err(e) => {
                log::warn!("Failed to request document formatting: {e}");
                self.perform_save(file_id, ctx);
                return;
            }
        };

        ctx.spawn(format_future, move |me, result, ctx| {
            match result {
                Ok(Some(text_edits)) => {
                    me.editor.update(ctx, |editor, ctx| {
                        if text_edits.is_empty() {
                            return;
                        }

                        // Convert LSP text edits to editor-friendly format
                        let mut edits: Vec<(String, Range<CharOffset>)> = Vec::new();

                        for text_edit in text_edits {
                            // Convert LSP positions to CharOffsets
                            let start_offset =
                                editor.lsp_location_to_offset(&text_edit.range.start, ctx);
                            let end_offset =
                                editor.lsp_location_to_offset(&text_edit.range.end, ctx);

                            if start_offset > end_offset {
                                log::warn!("Received invalid formatting range from language server {:?}..{:?}", text_edit.range.start, text_edit.range.end);
                                continue;
                            }

                            edits.push((text_edit.text, start_offset..end_offset));
                        }

                        // Sort edits by start position in reverse order to avoid offset shifting issues
                        edits.sort_by(|a, b| b.1.start.cmp(&a.1.start));

                        if let Ok(edits) = Vec1::try_from_vec(edits) {
                            editor.apply_edits(edits, ctx);
                        }
                    });
                }
                Ok(None) => {
                    log::debug!("LSP server doesn't support formatting for this document");
                }
                Err(e) => {
                    log::warn!("Document formatting failed: {e}");
                }
            }
            // After formatting (or if formatting failed), proceed with save
            me.perform_save(file_id, ctx);
        });
    }

    fn perform_save(&mut self, file_id: FileId, ctx: &mut ViewContext<Self>) {
        self.base_content_version = Some(self.editor.as_ref(ctx).version(ctx));

        let result = match self.diff() {
            Some(DiffType::Update {
                rename: Some(new_path),
                ..
            }) => self.editor.update(ctx, |editor, ctx| {
                let content = editor.text(ctx);
                let buffer_version = editor.version(ctx);

                GlobalBufferModel::handle(ctx).update(ctx, move |model, ctx| {
                    model.rename_and_save(
                        file_id,
                        new_path.clone(),
                        content.into_string(),
                        buffer_version,
                        ctx,
                    )
                })
            }),
            Some(DiffType::Delete { .. }) => self.editor.update(ctx, |editor, ctx| {
                let buffer_version = editor.version(ctx);
                GlobalBufferModel::handle(ctx).update(ctx, move |model, ctx| {
                    model.delete(file_id, buffer_version, ctx)
                })
            }),
            _ => self.editor.update(ctx, |editor, ctx| {
                let content = editor.text(ctx);
                let buffer_version = editor.version(ctx);

                GlobalBufferModel::handle(ctx).update(ctx, move |model, ctx| {
                    model.save(file_id, content.into_string(), buffer_version, ctx)
                })
            }),
        };

        if let Err(err) = result {
            // A synchronous save failure means no async `FileSaved` will arrive,
            // so clear the auto-save marker here.
            self.auto_save_in_flight = false;
            report_error!(&err);
            ctx.emit(LocalCodeEditorEvent::FailedToSave {
                error: Arc::new(err),
            });
        }
    }

    /// Auto-save triggered by the debounce timer after the user pauses typing.
    ///
    /// Mirrors VS Code's `files.autoSave: afterDelay`: the file is written
    /// *without* running the language-server formatter, so formatting never
    /// disrupts the user mid-edit. New/untitled files (no `file_id`) and
    /// disconnected remotes are intentionally skipped.
    fn auto_save_after_delay(&mut self, ctx: &mut ViewContext<Self>) {
        if !*CodeSettings::as_ref(ctx).auto_save {
            return;
        }

        // Never auto-save a pending accept/reject diff (e.g. an agent
        // "edit-file" proposal). Editable code-review diffs use `diff_type =
        // None` and remain eligible.
        if self.diff_type.is_some() {
            return;
        }

        if self.is_remote_disconnected(ctx) || !self.has_unsaved_changes(ctx) {
            return;
        }

        let Some(file_id) = self.file_id() else {
            return;
        };

        // Skip LSP formatting for delay-based auto-saves. Mark this as an
        // auto-save so the "File saved." toast is suppressed.
        self.auto_save_in_flight = true;
        self.perform_save(file_id, ctx);
    }

    /// Auto-save triggered when the editor loses focus (either another view in
    /// the app takes focus, or the editor's window is navigated away from).
    ///
    /// Mirrors VS Code's `files.autoSave: onFocusChange` / `onWindowChange`,
    /// which *do* honor format-on-save. We route through [`Self::save_local`] so
    /// the existing format-on-save setting is respected. `NoFileId` (untitled
    /// files) and `RemoteDisconnected` are expected no-ops; real save failures
    /// still surface via `FailedToSave` events.
    fn auto_save_on_focus_change(&mut self, ctx: &mut ViewContext<Self>) {
        // Never auto-save a pending accept/reject diff (see
        // `auto_save_after_delay`); editable code-review diffs use `diff_type =
        // None` and remain eligible.
        if !*CodeSettings::as_ref(ctx).auto_save
            || self.diff_type.is_some()
            || !self.has_unsaved_changes(ctx)
        {
            return;
        }

        // Auto-save never formats: formatting is reserved for an explicit save so the buffer does
        // not change under the user's cursor. Skip (rather than fail) when the save cannot start
        // so the next manual save still shows its "File saved." toast.
        if self.is_remote_disconnected(ctx) {
            return;
        }
        let Some(file_id) = self.file_id() else {
            return;
        };

        self.auto_save_in_flight = true;
        self.perform_save(file_id, ctx);
    }

    /// Handles application window focus changes. When the window containing this
    /// focused editor is navigated away from (the app is deactivated or another
    /// window becomes active), we auto-save — mirroring VS Code's
    /// `files.autoSave: onWindowChange`. In-app focus moves between views are
    /// handled separately by [`View::on_blur`].
    fn handle_window_focus_change(
        &mut self,
        _handle: ModelHandle<warpui::windowing::WindowManager>,
        event: &warpui::windowing::StateEvent,
        ctx: &mut ViewContext<Self>,
    ) {
        let warpui::windowing::StateEvent::ValueChanged { current, previous } = event;
        let focused = ctx.is_self_or_child_focused();
        let was_window_focused = focused && previous.active_window == Some(ctx.window_id());
        let is_window_focused = focused && current.active_window == Some(ctx.window_id());

        if was_window_focused && !is_window_focused {
            self.auto_save_on_focus_change(ctx);
        }
    }

    /// Marks the next save as an auto-save so the resulting `FileSaved` event
    /// suppresses the "File saved." toast. Used by the close flow when auto-save
    /// is enabled, so closing a file flushes edits silently.
    pub fn mark_next_save_as_auto_save(&mut self) {
        self.auto_save_in_flight = true;
    }

    pub fn is_new_file(&self) -> bool {
        self.is_new_file
    }

    // This is a footgun - we should remove this codepath.
    pub fn set_new_file(&mut self, is_new: bool) {
        self.is_new_file = is_new;
    }

    pub fn set_default_directory(&mut self, directory: Option<PathBuf>) {
        self.default_directory = directory;
    }

    pub fn reset_with_state(&mut self, state: InitialBufferState, ctx: &mut ViewContext<Self>) {
        self.base_content_version = Some(state.version);
        self.editor
            .update(ctx, |editor, ctx| editor.reset(state, ctx));
    }

    /// Whether the content of the source file this editor is based on has been loaded into the buffer.
    pub fn file_loaded(&self, ctx: &mut ViewContext<Self>) -> bool {
        // For global buffer, we could have utilized a shared buffer from another open editor. To avoid
        // any race condition, we directly check with the GlobalBufferModel rather than relying on self.base_content_version
        // which is updated via an async event.
        let Some(file_id) = self.file_id() else {
            return false;
        };

        GlobalBufferModel::as_ref(ctx).buffer_loaded(file_id)
    }

    /// Construct a new editor view with a shared buffer backed by the given location.
    ///
    /// For local files, sets the language from the file path and wires up LSP.
    /// For remote files, sets the language from the extension and skips
    /// local-only wiring (LSP, footer).
    pub fn new_with_global_buffer<T>(
        location: BufferFileLocation,
        editor_constructor: T,
        enable_diff_nav_by_default: bool,
        display_mode: Option<DisplayMode>,
        ctx: &mut ViewContext<Self>,
    ) -> Self
    where
        T: FnOnce(BufferState, &mut ViewContext<Self>) -> ViewHandle<CodeEditorView>,
    {
        let buffer_state = GlobalBufferModel::handle(ctx)
            .update(ctx, |model, ctx| model.open(location.clone(), ctx));
        let file_id = buffer_state.file_id;
        let editor = editor_constructor(buffer_state, ctx);

        match &location {
            BufferFileLocation::Local(path) => {
                editor.update(ctx, |editor, ctx| {
                    editor.set_language_with_local_path(path, ctx);
                    editor.model.update(ctx, |model, ctx| {
                        model.rebuild_layout_with_syntax_highlighting(ctx)
                    });
                });
            }
            BufferFileLocation::Remote(remote_path) => {
                editor.update(ctx, |editor, ctx| {
                    editor.set_language_with_path(&remote_path.path, ctx);
                    editor.model.update(ctx, |model, ctx| {
                        model.rebuild_layout_with_syntax_highlighting(ctx)
                    });
                });
            }
        }

        let mut local_editor =
            Self::new(editor, None, enable_diff_nav_by_default, display_mode, ctx);

        local_editor.metadata = Some(LoadedFileMetadata {
            id: file_id,
            location,
        });

        Self::subscribe_to_global_buffer_events(file_id, ctx);

        local_editor
    }

    pub fn set_pending_scroll(&mut self, position: ScrollPosition, ctx: &mut ViewContext<Self>) {
        // If the file is already loaded, we can set the scroll trigger immediately with the
        // current buffer version. Otherwise, store it and apply when the file finishes loading.
        // This handles the race condition where set_pending_scroll is called before the file
        // content has been loaded (e.g., in the GlobalBuffer path).
        if self.file_loaded(ctx) {
            self.editor.update(ctx, |editor, ctx| {
                let version = editor.buffer_version(ctx);
                editor.set_pending_scroll(ScrollTrigger::new(position, version));
            });
        } else {
            self.pending_scroll_on_load = Some(position);
        }
    }

    fn on_file_loaded(&mut self, ctx: &mut ViewContext<Self>) {
        self.apply_diffs_if_any(ctx);
        self.file_loaded.set();
        self.run_lint(ctx);
        self.refresh_git_base(ctx);

        // Apply any pending scroll position that was set before the file finished loading.
        if let Some(position) = self.pending_scroll_on_load.take() {
            self.editor.update(ctx, |editor, ctx| {
                let version = editor.buffer_version(ctx);
                editor.set_pending_scroll(ScrollTrigger::new(position, version));
            });
        }
    }

    /// Shows hunk marks against the file's committed version, kept current as `HEAD` moves.
    pub(crate) fn with_git_gutter(mut self, ctx: &mut ViewContext<Self>) -> Self {
        self.git_gutter = true;
        ctx.subscribe_to_model(&CodeSettings::handle(ctx), |me, _, _, ctx| {
            me.push_blame_gutter(ctx)
        });
        if self.file_loaded(ctx) {
            self.refresh_git_base(ctx);
        }
        self
    }

    /// Shows every change against the base `kind` names, in place of hunk marks only.
    pub(crate) fn show_git_diff(&mut self, kind: DiffKind, ctx: &mut ViewContext<Self>) {
        self.git_diff = Some(kind);
        self.git_gutter = true;
        self.editor.update(ctx, |editor, ctx| {
            editor.set_show_nav_bar(false);
            if kind == DiffKind::Index {
                editor.hide_revert_diff_hunk_button();
            }
            editor.expand_diffs(ctx);
        });
        ctx.subscribe_to_model(&CodeSettings::handle(ctx), |me, _, _, ctx| {
            me.apply_diff_layout(ctx)
        });
        self.apply_diff_layout(ctx);
        if self.file_loaded(ctx) {
            self.refresh_git_base(ctx);
        }
    }

    /// Shows what `sha` changed in `path`: the file as its parent had it against the file at the
    /// commit, which can't be edited.
    pub(crate) fn show_commit_diff(
        &mut self,
        path: PathBuf,
        sha: CommitSha,
        ctx: &mut ViewContext<Self>,
    ) {
        self.git_diff = Some(DiffKind::Commit(sha));
        self.commit_diff_path = Some(path.clone());
        self.editor.update(ctx, |editor, ctx| {
            editor.set_show_nav_bar(false);
            editor.set_interaction_state(InteractionState::Selectable, ctx);
            editor.set_language_with_local_path(&path, ctx);
            editor.expand_diffs(ctx);
        });
        ctx.subscribe_to_model(&CodeSettings::handle(ctx), |me, _, _, ctx| {
            me.apply_diff_layout(ctx)
        });
        self.apply_diff_layout(ctx);
        ctx.spawn(
            git_base::load_commit_versions(path, sha),
            |me, versions, ctx| {
                let Some((before, at_commit)) = versions else {
                    return;
                };
                me.editor.update(ctx, |editor, ctx| {
                    editor.reset(InitialBufferState::plain_text(&at_commit), ctx);
                    editor.set_base(&before, true, ctx);
                });
            },
        );
    }

    /// Shows the diff side by side or inline, as the setting says.
    fn apply_diff_layout(&mut self, ctx: &mut ViewContext<Self>) {
        let side_by_side = *CodeSettings::as_ref(ctx).side_by_side_diff;
        if side_by_side == self.split_diff.is_some() {
            return;
        }
        if side_by_side {
            let live = self.editor.clone();
            let path = self
                .file_path()
                .or(self.commit_diff_path.as_deref())
                .map(Path::to_path_buf);
            let anchor_id = self.overlay_anchor_id();
            let show_revert = self.git_diff != Some(DiffKind::Index);
            self.split_diff = Some(ctx.add_typed_action_view(|ctx| {
                SplitDiffView::new(live, path.as_deref(), anchor_id, show_revert, ctx)
            }));
            self.push_agent_lines(ctx);
        } else if let Some(split) = self.split_diff.take() {
            split.update(ctx, |split, ctx| split.detach(ctx));
        }
        ctx.notify();
    }

    /// Reloads the committed version of the file in the background and sets it as the diff base.
    fn refresh_git_base(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.git_gutter || !*CodeSettings::as_ref(ctx).git_gutter {
            return;
        }
        let Some(path) = self.file_path().map(Path::to_path_buf) else {
            return;
        };
        if let Some(previous) = self.git_base_request.take() {
            previous.abort();
        }
        let kind = self.git_diff;
        let load = async move {
            match kind {
                Some(DiffKind::WorkingTree) => git_base::load_unstaged_base(path).await,
                _ => git_base::load_head_base(path).await,
            }
        };
        let handle = ctx.spawn(load, |me, base, ctx| {
            me.git_base_request = None;
            let Some(base) = base else {
                return;
            };
            if me.git_repo_status.is_none() {
                me.watch_git_repo(base.repo_root.clone(), ctx);
            }
            me.git_location = Some((base.repo_root.clone(), base.path.clone()));
            me.refresh_blame(base.repo_root.clone(), base.path.clone(), ctx);
            if me.git_diff_cleared(&base, ctx) {
                ctx.emit(LocalCodeEditorEvent::GitDiffCleared);
            }
            if me.git_base.as_ref() != Some(&base.text) || me.git_index != base.index {
                me.editor.update(ctx, |editor, ctx| {
                    editor.set_index(base.index.as_deref(), ctx);
                    editor.set_base(&base.text, true, ctx);
                });
                me.git_base = Some(base.text);
                me.git_index = base.index;
            }
        });
        self.git_base_request = Some(handle);
    }

    fn git_diff_cleared(&self, base: &git_base::HeadBase, ctx: &AppContext) -> bool {
        let Some(kind) = self.git_diff else {
            return false;
        };
        let saved = (!self.has_unsaved_changes(ctx)).then(|| self.editor.as_ref(ctx).text(ctx));
        git_base::diff_cleared(kind, saved.as_ref().map(|text| text.as_str()), base)
    }

    /// Blames the saved file in the background; the buffer's lines follow once it's done.
    fn refresh_blame(&mut self, repo_root: PathBuf, path: String, ctx: &mut ViewContext<Self>) {
        if let Some(previous) = self.blame_request.take() {
            previous.abort();
        }
        let location = edit_log::LogLocation::current(ctx);
        if let Some(location) = location.clone() {
            let (root, rel) = (repo_root.clone(), path.clone());
            ctx.spawn(
                async move {
                    let trail = TrailStore::for_repo(&location, &root)?;
                    agent_touch::touched(&root, &trail, &[rel.clone()]).await.remove(&rel)
                },
                |me, touch, ctx| {
                    if me.agent_touch != touch {
                        me.agent_touch = touch;
                        ctx.emit(LocalCodeEditorEvent::DiffStatusUpdated);
                    }
                },
            );
        }
        if self.git_diff.is_some() {
            let Some(location) = location else {
                return;
            };
            self.blame_request = Some(ctx.spawn(
                async move {
                    let trail = TrailStore::for_repo(&location, &repo_root)?;
                    blame::load_agent_lines(&repo_root, &path, &trail)
                },
                |me, loaded, ctx| {
                    me.blame_request = None;
                    me.agent_blame = loaded;
                    me.push_agent_lines(ctx);
                },
            ));
            return;
        }
        let handle = ctx.spawn(
            async move {
                let remote = blame::remote_url(&repo_root).await;
                let trail = location.and_then(|location| TrailStore::for_repo(&location, &repo_root));
                (blame::load(&repo_root, &path, trail.as_deref()).await, remote)
            },
            |me, (loaded, remote), ctx| {
                me.blame_request = None;
                me.blame = loaded;
                me.blame_remote = remote;
                me.blame_version = None;
                me.blame_lines = Default::default();
                me.remap_blame(ctx);
                ctx.notify();
            },
        );
        self.blame_request = Some(handle);
    }

    pub fn is_agent_touched(&self) -> bool {
        self.agent_touch.is_some()
    }

    /// Tells the side-by-side diff which of the buffer's lines agents wrote.
    fn push_agent_lines(&mut self, ctx: &mut ViewContext<Self>) {
        let (Some(split), Some(blame)) = (self.split_diff.clone(), &self.agent_blame) else {
            return;
        };
        let text = self.editor.as_ref(ctx).text(ctx);
        let lines = blame::remap(&blame.lines, &blame.text, text.as_str())
            .iter()
            .map(Option::is_some)
            .collect();
        split.update(ctx, |split, ctx| split.set_agent_lines(lines, ctx));
    }

    /// The annotation of the cursor's line (`None` inside for an uncommitted one) and the end of
    /// that line's text, when blame is showing.
    fn cursor_annotation(
        &self,
        app: &AppContext,
    ) -> Option<(Option<Arc<blame::Annotation>>, pathfinder_geometry::rect::RectF)> {
        let editor = self.editor.as_ref(app);
        if self.blame.is_none()
            || !self.blame_resting
            || self.blame_version != Some(editor.buffer_version(app))
        {
            return None;
        }
        let scroll = editor.scroll_fraction(app);
        if scroll != self.blame_scroll.get() {
            self.blame_scroll.set(scroll);
            self.blame_scrolling.set(true);
            let _ = self.blame_rest_tx.try_send(());
        }
        if self.blame_scrolling.get() {
            return None;
        }
        let (line, end) = editor.cursor_line_end(app)?;
        Some((self.blame_lines.get(line)?.clone(), end))
    }

    /// The inline blame after the cursor line and, while it is hovered, its card.
    fn anchored_blame(&self, app: &AppContext) -> Vec<Box<dyn Element>> {
        const GAP: f32 = 24.;
        const MIN_WIDTH: f32 = 80.;
        const SCROLLBAR: f32 = 16.;
        let Some((annotation, end)) = self.cursor_annotation(app) else {
            return Vec::new();
        };
        let editor = self.editor.as_ref(app);
        let Some(area) =
            app.element_position_by_id_at_last_frame(editor.window_id(), &self.overlay_anchor_id())
        else {
            return Vec::new();
        };
        let max_width = area.width() - end.origin_x() - GAP - SCROLLBAR;
        if max_width < MIN_WIDTH {
            return Vec::new();
        }
        let anchor = pathfinder_geometry::rect::RectF::new(
            end.origin() + pathfinder_geometry::vector::vec2f(GAP, 0.),
            end.size(),
        );
        let text = blame::inline_text(annotation.as_deref(), chrono::Utc::now(), 60);
        let is_agent = annotation.as_deref().is_some_and(blame::Annotation::is_agent);
        let mut overlays = vec![
            Anchored::new(
                blame_card::render_inline(
                    text,
                    is_agent,
                    max_width,
                    self.blame_text_mouse.clone(),
                    app,
                ),
                anchor,
                AnchoredPlacement::RightOf,
            )
            .relative_to(self.overlay_anchor_id())
            .with_margin(OVERLAY_MARGIN)
            .finish(),
        ];
        let hovered = [&self.blame_text_mouse, &self.blame_tip_mouse]
            .iter()
            .any(|mouse| mouse.lock().ok().is_some_and(|state| state.is_hovered()));
        if let (true, Some(annotation)) = (hovered, annotation) {
            let url = self.blame_remote.as_ref().zip(annotation.sha()).map(
                |(remote, sha)| format!("{remote}/commit/{sha}"),
            );
            let (title, detail) = match annotation.session_label() {
                Some(label) => (label, Some(annotation.summary.clone())),
                None => (annotation.short_sha().unwrap_or_default().to_string(), None),
            };
            let tip = blame_card::render_tooltip(
                &title,
                detail.as_deref(),
                url,
                self.blame_tip_mouse.clone(),
                app,
            );
            overlays.push(
                Anchored::new(tip, anchor, AnchoredPlacement::AboveStart)
                    .relative_to(self.overlay_anchor_id())
                    .with_margin(OVERLAY_MARGIN)
                    .finish(),
            );
        }
        overlays
    }

    /// Carries the saved blame over to the buffer as it is now.
    fn remap_blame(&mut self, ctx: &mut ViewContext<Self>) {
        let version = self.editor.as_ref(ctx).buffer_version(ctx);
        if let Some(blame) = &self.blame
            && self.blame_version != Some(version)
        {
            let text = self.editor.as_ref(ctx).text(ctx);
            self.blame_lines = Arc::new(blame::remap(&blame.lines, &blame.text, text.as_str()));
            self.blame_version = Some(version);
        }
        self.push_blame_gutter(ctx);
    }

    /// Gives the editor the blame column to draw, or takes it away when the setting is off.
    fn push_blame_gutter(&mut self, ctx: &mut ViewContext<Self>) {
        let gutter = (*CodeSettings::as_ref(ctx).show_blame_gutter && self.blame.is_some())
            .then(|| Arc::new(blame::BlameGutter::new(self.blame_lines.clone(), chrono::Utc::now())));
        self.editor
            .update(ctx, |editor, ctx| editor.set_blame_gutter(gutter, ctx));
    }

    /// Puts one change into the git index, or takes it back out, then reloads what's staged.
    fn stage_change(
        &mut self,
        base_range: Range<usize>,
        current_range: Range<usize>,
        unstage: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let (Some((repo_root, path)), Some(base)) = (self.git_location.clone(), &self.git_base)
        else {
            return;
        };
        let current = self.editor.as_ref(ctx).text(ctx);
        let patch =
            git_stage::change_patch(&path, base, current.as_str(), base_range, current_range);
        ctx.spawn(
            async move { git_stage::apply_to_index(&repo_root, &patch, unstage).await },
            move |me, result, ctx| match result {
                Ok(()) => me.refresh_git_base(ctx),
                Err(err) => {
                    log::warn!("Couldn't change what's staged: {err:#}");
                    let verb = if unstage { "unstage" } else { "stage" };
                    ctx.emit(LocalCodeEditorEvent::ActionNotApplied {
                        message: format!("Couldn't {verb} this change"),
                    });
                }
            },
        );
    }

    fn watch_git_repo(&mut self, repo_root: PathBuf, ctx: &mut ViewContext<Self>) {
        let repo = BufferFileLocation::Local(repo_root);
        let Ok(status) =
            GitRepoModels::handle(ctx).update(ctx, |models, ctx| models.subscribe(&repo, ctx))
        else {
            return;
        };
        ctx.subscribe_to_model(&status, |me, _, event, ctx| match event {
            GitRepoStatusEvent::MetadataChanged => me.refresh_git_base(ctx),
        });
        self.git_repo_status = Some(status);
    }

    pub fn has_unsaved_changes(&self, ctx: &AppContext) -> bool {
        if self.is_new_file {
            let text = self.editor.as_ref(ctx).text(ctx);
            if text.as_str().is_empty() {
                return false;
            }
        }

        self.base_content_version
            .map(|base_version| !self.editor.as_ref(ctx).version_match(&base_version, ctx))
            .unwrap_or(false)
    }

    /// Enables the selection-as-context tooltip. For now, we only want this to be rendered within editors in code panes.
    pub(crate) fn with_selection_as_context(
        mut self,
        terminal_target_fn: Box<TerminalTargetFn>,
    ) -> Self {
        self.selection_as_context_tooltip = Some(SelectionAsContextTooltip {
            mouse_state: Default::default(),
            terminal_target_fn,
        });
        self
    }

    /// Adds where the hovered symbol is declared and used to its hover card; `changed` holds the
    /// pull request's changed files, relative to `root`.
    pub(crate) fn enable_hover_intel(&mut self, root: PathBuf, changed: Arc<HashSet<String>>) {
        self.hover_intel = Some(HoverIntel {
            root,
            changed,
            seq: 0,
            note: None,
            touched: None,
            touched_cache: Default::default(),
        });
    }

    /// Sets the find references card provider on the underlying editor.
    pub(crate) fn with_find_references_provider(
        self,
        provider: impl ShowFindReferencesCardProvider,
        ctx: &mut ViewContext<Self>,
    ) -> Self {
        self.editor.update(ctx, |editor, _ctx| {
            editor.set_show_find_references_provider(provider);
        });
        self
    }

    /// Adds the LSP status footer to the editor view.
    pub(crate) fn add_footer(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(path) = self.file_path() {
            let footer =
                ctx.add_typed_action_view(|ctx| CodeFooterView::new(path.to_path_buf(), ctx));
            ctx.subscribe_to_view(&footer, |_, _, event, ctx| match event {
                CodeFooterViewEvent::RunTabConfigSkill { path } => {
                    ctx.emit(LocalCodeEditorEvent::RunTabConfigSkill { path: path.clone() });
                }
                CodeFooterViewEvent::EnableLSP { path, .. } => {
                    Self::enable_lsp_for_path(path, ctx);
                }
                CodeFooterViewEvent::InstallAndEnableLSP { path, .. } => {
                    Self::install_and_enable_lsp_for_path(path, ctx);
                }
                CodeFooterViewEvent::OpenLogs { path } => {
                    Self::open_lsp_logs_for_path(path, ctx);
                }
                CodeFooterViewEvent::RestartServer { server } => {
                    server.update(ctx, |server, ctx| {
                        server.restart(ctx);
                    });
                }
                CodeFooterViewEvent::StopServer { server } => {
                    server.update(ctx, |server, ctx| {
                        let _ = server.stop(true, ctx);
                    });
                }
                CodeFooterViewEvent::StartServer { server } => {
                    server.update(ctx, |server, ctx| {
                        let _ = server.manual_start(ctx);
                    });
                }
                CodeFooterViewEvent::RestartAllServers { .. }
                | CodeFooterViewEvent::StopAllServers { .. }
                | CodeFooterViewEvent::StartAllServers { .. }
                | CodeFooterViewEvent::ManageServers => {}
            });

            // Subscribe to PersistedWorkspace events for LSP installation completion
            #[cfg(feature = "local_fs")]
            {
                ctx.subscribe_to_model(
                    &PersistedWorkspace::handle(ctx),
                    move |me, _, event, ctx| {
                        Self::handle_persisted_workspace_event(me, event, ctx);
                    },
                );
            }

            self.footer = Some(footer);
        }
    }

    /// Handles PersistedWorkspaceEvent for LSP installation completion.
    /// Note: Toast notifications are handled directly by PersistedWorkspace.
    #[cfg(feature = "local_fs")]
    fn handle_persisted_workspace_event(
        me: &mut Self,
        event: &PersistedWorkspaceEvent,
        ctx: &mut ViewContext<Self>,
    ) {
        match event {
            PersistedWorkspaceEvent::InstallationSucceeded
            | PersistedWorkspaceEvent::InstallationFailed => {
                // PersistedWorkspace handles spawning the server after install;
                // we only need to refresh the footer UI here.
                if let Some(footer) = &me.footer {
                    footer.update(ctx, |_, ctx| {
                        ctx.notify();
                    });
                }
            }
            PersistedWorkspaceEvent::InstallStatusUpdate {
                status: LSPInstallationStatus::Installed,
                ..
            } => {
                if me.base_content_version.is_some() {
                    me.try_connect_lsp_server(ctx);
                }
            }
            _ => {}
        }
    }

    /// Enables LSP for the given file path by:
    /// 1. Determining the language from the file extension
    /// 2. Finding the appropriate LSP server type
    /// 3. Getting the repository root from DetectedRepositories
    /// 4. Enabling the LSP server in PersistedWorkspace
    /// 5. Starting the LSP server via PersistedWorkspace
    #[cfg(feature = "local_fs")]
    fn enable_lsp_for_path(path: &Path, ctx: &mut ViewContext<Self>) {
        use crate::code::lsp_workspace::LspTask;

        // Get the language ID from the file path
        let Some(language_id) = LanguageId::from_path(path) else {
            log::warn!("Enable lsp for path should only work for supported file paths");
            return;
        };

        let server_types = server_types_for(language_id);
        if server_types.is_empty() {
            return;
        }

        let Some(repo_root) = format_service::lsp_root_for(path, ctx) else {
            return;
        };

        // Enable and start the LSP servers via PersistedWorkspace
        let path = path.to_path_buf();
        PersistedWorkspace::handle(ctx).update(ctx, |workspace, ctx| {
            for server_type in server_types {
                workspace.enable_lsp_server_for_path(&repo_root, server_type);
            }
            workspace.execute_lsp_task(LspTask::Spawn { file_path: path }, ctx);
        });
    }

    /// Starts the language server for the file's project, enabling it first when it is installed
    /// and the user has not disabled it for that project. Servers that are not installed, or whose
    /// installation check is still running, are left to the footer; the check's completion retries.
    #[cfg(feature = "local_fs")]
    pub(crate) fn start_lsp_for_path<V: warpui::View>(path: PathBuf, ctx: &mut ViewContext<V>) {
        use crate::code::lsp_workspace::{EnablementState, LspRepoStatus, LspTask};

        let Some(language_id) = LanguageId::from_path(&path) else {
            return;
        };
        let server_types = server_types_for(language_id);
        if server_types.is_empty() {
            return;
        }
        let auto_start = *CodeSettings::as_ref(ctx).auto_start_language_servers;
        let project_root = format_service::lsp_root_for(&path, ctx);

        PersistedWorkspace::handle(ctx).update(ctx, |workspace, ctx| {
            if auto_start && let Some(root) = project_root {
                for server_type in server_types {
                    let disabled_by_user = workspace.lsp_server_enablement(&root, server_type)
                        == Some(EnablementState::No);
                    if !disabled_by_user
                        && let LspRepoStatus::DisabledAndInstalled { .. } =
                            workspace.detect_lsp_workspace_status(root.clone(), server_type, ctx)
                    {
                        log::info!("Starting {server_type:?} for {}", root.display());
                        workspace.enable_lsp_server_for_path(&root, server_type);
                    }
                }
            }
            workspace.execute_lsp_task(LspTask::Spawn { file_path: path }, ctx);
        });
    }

    /// Installs the LSP server and then enables it for the given file path.
    /// This delegates to PersistedWorkspace which handles the async installation
    /// and emits events that are handled by handle_persisted_workspace_event.
    #[cfg(feature = "local_fs")]
    fn install_and_enable_lsp_for_path(path: &Path, ctx: &mut ViewContext<Self>) {
        use crate::code::lsp_workspace::LspTask;

        let Some(language_id) = LanguageId::from_path(path) else {
            log::warn!("Install and enable lsp for path should only work for supported file paths");
            return;
        };

        let Some(lsp_server_type) = lsp::server_for(language_id) else {
            return;
        };
        let path = path.to_path_buf();

        let Some(repo_root) = format_service::lsp_root_for(&path, ctx) else {
            return;
        };

        // Delegate to PersistedWorkspace which uses interactive PATH and emits events
        PersistedWorkspace::handle(ctx).update(ctx, |workspace, ctx| {
            workspace.execute_lsp_task(
                LspTask::Install {
                    file_path: path,
                    repo_root,
                    server_type: lsp_server_type,
                },
                ctx,
            );
        });
    }

    /// Opens the LSP log file in a terminal pane using `tail -f`.
    /// Emits an event that bubbles up to Workspace which handles opening the terminal.
    #[cfg(feature = "local_fs")]
    fn open_lsp_logs_for_path(path: &Path, ctx: &mut ViewContext<Self>) {
        // Get the workspace root from LspManagerModel (canonical source for running servers)
        let lsp_manager = LspManagerModel::handle(ctx);
        let lsp_manager_ref = lsp_manager.as_ref(ctx);

        let Some((repo_root, lsp_server_type)) =
            lsp_manager_ref.server_for_path(path, ctx).map(|server| {
                let server = server.as_ref(ctx);
                (
                    server.initial_workspace().to_path_buf(),
                    server.server_type(),
                )
            })
        else {
            log::warn!(
                "Could not determine workspace root for path: {}",
                path.display()
            );
            return;
        };

        let log_path = crate::code::lsp_logs::log_file_path(lsp_server_type, &repo_root);

        // Emit event to bubble up to Workspace
        ctx.emit(LocalCodeEditorEvent::OpenLspLogs { log_path });
    }

    /// Unsubscribes from any existing GlobalBufferModel subscription and sets up a
    /// new one for the given `file_id`.  Handles BufferLoaded, FailedToLoad,
    /// BufferUpdatedFromFileEvent, FileSaved, and FailedToSave events.
    fn subscribe_to_global_buffer_events(file_id: FileId, ctx: &mut ViewContext<Self>) {
        ctx.unsubscribe_to_model(&GlobalBufferModel::handle(ctx));
        ctx.subscribe_to_model(&GlobalBufferModel::handle(ctx), move |me, _, event, ctx| {
            if event.file_id() != file_id {
                return;
            }
            match event {
                GlobalBufferModelEvent::BufferLoaded {
                    content_version, ..
                } => {
                    // For a reopen (discard), base_content_version is already
                    // set from the initial load. Accept the new version and
                    // clear any conflict flag.
                    me.has_remote_conflict = false;
                    if me.base_content_version.is_some() {
                        me.base_content_version = Some(*content_version);
                        me.git_base = None;
                        me.refresh_git_base(ctx);
                        ctx.notify();
                    } else {
                        me.base_content_version = Some(*content_version);
                        me.subscribe_to_lsp_manager_updates(ctx);
                        me.try_connect_lsp_server(ctx);
                        me.on_file_loaded(ctx);
                        ctx.emit(LocalCodeEditorEvent::FileLoaded);
                    }
                }
                GlobalBufferModelEvent::FailedToLoad { error, .. } => {
                    me.is_new_file = true;
                    me.on_file_loaded(ctx);
                    ctx.emit(LocalCodeEditorEvent::FailedToLoad {
                        error: error.clone(),
                    });
                }
                GlobalBufferModelEvent::BufferUpdatedFromFileEvent {
                    success,
                    content_version,
                    ..
                } => {
                    if !*success {
                        ctx.notify();
                    } else {
                        me.base_content_version = Some(*content_version);
                    }
                }
                GlobalBufferModelEvent::FileSaved {
                    content_version, ..
                } => {
                    // Consume the auto-save marker: suppress the toast for
                    // auto-saves, show it for manual (cmd-s) saves.
                    let auto_saved = std::mem::take(&mut me.auto_save_in_flight);
                    me.base_content_version = Some(*content_version);
                    me.has_remote_conflict = false;
                    if me.git_repo_status.is_none() {
                        me.refresh_git_base(ctx);
                    }
                    if let Some(path) = me.file_path().map(Path::to_path_buf) {
                        let futures: Vec<_> = me
                            .lsp_servers
                            .iter()
                            .filter_map(|server| {
                                server.as_ref(ctx).did_save_document(path.clone()).ok()
                            })
                            .collect();
                        for future in futures {
                            ctx.spawn(future, |_, result, _| {
                                if let Err(error) = result {
                                    log::debug!("textDocument/didSave failed: {error}");
                                }
                            });
                        }
                    }
                    ctx.emit(LocalCodeEditorEvent::FileSaved { auto_saved });
                }
                GlobalBufferModelEvent::FailedToSave { error, .. } => {
                    me.auto_save_in_flight = false;
                    me.base_content_version = GlobalBufferModel::as_ref(ctx).base_version(file_id);
                    ctx.emit(LocalCodeEditorEvent::FailedToSave {
                        error: error.clone(),
                    });
                }
                GlobalBufferModelEvent::RemoteBufferConflict { .. } => {
                    me.has_remote_conflict = true;
                    ctx.notify();
                }
                GlobalBufferModelEvent::ServerLocalBufferUpdated { .. } => {
                    // Not relevant for local code editors.
                }
            }
        });
    }

    pub fn has_version_conflicts(&self, app: &AppContext) -> bool {
        // Remote buffers use SyncClock for conflict detection.
        // The flag is set by the RemoteBufferConflict event handler.
        if matches!(self.file_location(), Some(BufferFileLocation::Remote(_))) {
            return self.has_remote_conflict;
        }
        let Some(file_id) = self.file_id() else {
            return false;
        };
        self.has_unsaved_changes(app)
            && self.base_content_version != GlobalBufferModel::as_ref(app).base_version(file_id)
    }

    /// Returns `true` when this editor is backed by a remote file whose
    /// host no longer has any connected session. Derived on-the-fly from
    /// `RemoteServerManager` so it is always in sync with actual
    /// connection state.
    pub fn is_remote_disconnected(&self, app: &AppContext) -> bool {
        let Some(BufferFileLocation::Remote(remote_path)) = self.file_location() else {
            return false;
        };
        RemoteServerManager::as_ref(app)
            .client_for_host(&remote_path.host_id)
            .is_none()
    }

    /// Whether auto-save can actually persist this editor's changes: it needs
    /// a backing file and, for remote files, a still-connected host. Untitled
    /// buffers (no `file_id`) and disconnected remotes return `false`.
    pub fn can_auto_save(&self, app: &AppContext) -> bool {
        self.file_id().is_some() && !self.is_remote_disconnected(app)
    }

    /// Save the file to the local file system (or remotely via the remote server).
    /// This will only return an error immediately if there is a failure in the sync part of the call.
    /// Other errors could be returned asynchronously via the FileModelEvent::FailedToSave event.
    pub fn save_local(&mut self, ctx: &mut ViewContext<Self>) -> Result<(), ImmediateSaveError> {
        if self.is_remote_disconnected(ctx) {
            return Err(ImmediateSaveError::RemoteDisconnected);
        }

        let Some(file_id) = self.file_id() else {
            return Err(ImmediateSaveError::NoFileId);
        };

        self.trim_trailing_whitespace(ctx);
        // Always attempt to format before saving if LSP is available
        self.format_and_save(file_id, ctx);
        Ok(())
    }

    /// Markdown is skipped because two trailing spaces there mean a line break.
    fn trim_trailing_whitespace(&mut self, ctx: &mut ViewContext<Self>) {
        let is_markdown = self.file_path().is_some_and(is_markdown_file);
        if !*CodeSettings::as_ref(ctx).trim_trailing_whitespace_on_save || is_markdown {
            return;
        }
        // Ranges count characters as the buffer stores them, with `\n` line endings.
        let text = self.editor.as_ref(ctx).text(ctx);
        let text = text.to_format::<LF>();
        // Last first, so earlier ranges stay valid as later ones are removed.
        let edits = trailing_whitespace::trailing_ranges(text.as_str())
            .into_iter()
            .rev()
            .map(|range| (String::new(), range))
            .collect();
        self.apply_text_edits(edits, ctx);
    }

    /// Applies edits given as char ranges into the editor's text.
    fn apply_text_edits(&self, edits: Vec<(String, Range<usize>)>, ctx: &mut ViewContext<Self>) {
        if let Ok(edits) = Vec1::try_from_vec(format_service::into_buffer_offsets(edits)) {
            self.editor
                .update(ctx, |editor, ctx| editor.apply_edits(edits, ctx));
        }
    }

    /// Open a save dialog to save the file with a new name, optionally with a completion callback.
    pub fn save_as(&mut self, callback: Option<SaveCallback>, ctx: &mut ViewContext<Self>) {
        ctx.open_save_file_picker(
            move |path_opt, me, ctx| Self::handle_save_as(callback, path_opt, me, ctx),
            if let Some(default_dir) = &self.default_directory {
                SaveFilePickerConfiguration::new().with_default_directory(default_dir.clone())
            } else {
                SaveFilePickerConfiguration::new()
            },
        );
    }

    fn handle_save_as(
        callback: Option<SaveCallback>,
        path_opt: Option<String>,
        me: &mut Self,
        ctx: &mut ViewContext<Self>,
    ) {
        let callback = callback.unwrap_or(Box::new(|_, _| {}));
        let Some(path_str) = path_opt else {
            callback(SaveOutcome::Canceled, ctx);
            return;
        };
        let path = PathBuf::from(path_str);

        // Ensure parent directories exist before registering file watcher / LSP.
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }

        let buffer = me.editor.as_ref(ctx).model.as_ref(ctx).buffer().clone();
        let buffer_state = GlobalBufferModel::handle(ctx)
            .update(ctx, |model, ctx| model.register(path.clone(), buffer, ctx));

        let file_id = buffer_state.file_id;
        me.metadata = Some(LoadedFileMetadata {
            id: file_id,
            location: BufferFileLocation::Local(path.clone()),
        });

        me.set_new_file(false);

        me.editor.update(ctx, |editor, ctx| {
            editor.set_language_with_local_path(&path, ctx);
        });

        let content = me.editor.as_ref(ctx).text(ctx).into_string();
        let buffer_version = me.editor.as_ref(ctx).version(ctx);

        me.base_content_version = Some(buffer_version);
        let save_outcome = match GlobalBufferModel::handle(ctx).update(ctx, move |model, ctx| {
            model.save(file_id, content, buffer_version, ctx)
        }) {
            Err(err) => {
                report_error!(&err);
                ctx.emit(LocalCodeEditorEvent::FailedToSave {
                    error: Arc::new(err),
                });
                SaveOutcome::Failed
            }
            _ => {
                Self::subscribe_to_global_buffer_events(file_id, ctx);
                SaveOutcome::Succeeded
            }
        };
        callback(save_outcome, ctx);
    }

    pub fn cursor_at(&self, point: Point, ctx: &mut ViewContext<Self>) {
        self.editor.update(ctx, |editor, ctx| {
            editor.cursor_at(point, ctx);
        });
    }

    /// If there is a pending diff available, apply it on the buffer. This should only be called _after_ the buffer
    /// has been loaded.
    fn apply_diffs_if_any(&mut self, ctx: &mut ViewContext<Self>) -> Option<usize> {
        let diff = self.diff_type.clone()?;
        let deltas = match diff {
            DiffType::Create { delta } => vec![delta],
            DiffType::Update { mut deltas, .. } => {
                deltas.sort_by_key(|delta| delta.replacement_line_range.start);
                deltas
            }
            DiffType::Delete { delta } => vec![delta],
        };

        // Early return if the pending diff itself is empty.
        let first_line_start = deltas
            .first()
            .map(|diff| diff.replacement_line_range.start)?;

        self.editor.update(ctx, |editor, ctx| {
            editor.apply_diffs(deltas, ctx);

            if self.enable_diff_nav_by_default {
                editor.toggle_diff_nav(None, ctx);
            }
        });

        Some(first_line_start)
    }

    pub fn file_id(&self) -> Option<FileId> {
        self.metadata.as_ref().map(|m| m.id)
    }

    /// Returns the unified file location (local or remote).
    pub fn file_location(&self) -> Option<&BufferFileLocation> {
        self.metadata.as_ref().map(|m| &m.location)
    }

    /// Current branch of the repo holding this file, once its git status has loaded.
    pub fn git_branch(&self, app: &AppContext) -> Option<String> {
        let status = self.git_repo_status.as_ref()?.as_ref(app);
        Some(status.metadata(app)?.current_branch_name.clone())
    }

    /// Returns the local path if this editor is backed by a local file.
    /// Returns `None` for remote files. Used by LSP and other local-only code paths.
    pub fn file_path(&self) -> Option<&Path> {
        self.file_location().and_then(|loc| loc.to_local_path())
    }

    /// Update this editor's file identity after a `GlobalBufferModel::rename`.
    /// Sets the new file_id and path, re-subscribes to `GlobalBufferModelEvent`,
    /// and updates the language from the new path.
    #[cfg(feature = "local_fs")]
    pub fn apply_rename(
        &mut self,
        buffer_state: BufferState,
        new_path: &Path,
        ctx: &mut ViewContext<Self>,
    ) {
        let file_id = buffer_state.file_id;
        self.metadata = Some(LoadedFileMetadata {
            id: file_id,
            location: BufferFileLocation::Local(new_path.to_path_buf()),
        });

        self.editor.update(ctx, |editor, ctx| {
            editor.set_language_with_local_path(new_path, ctx);
        });

        // Re-subscribe to GlobalBufferModel events for the new file_id.
        Self::subscribe_to_global_buffer_events(file_id, ctx);
        self.git_repo_status = None;
        self.git_base = None;
        self.refresh_git_base(ctx);
    }

    pub fn editor(&self) -> &ViewHandle<CodeEditorView> {
        &self.editor
    }

    /// The current vertical scroll position as a fraction of the scrollable range, in `0..=1`.
    pub fn scroll_fraction(&self, ctx: &AppContext) -> f32 {
        self.editor.as_ref(ctx).scroll_fraction(ctx)
    }

    /// Accept the diff that is currently in the editor. For local files, this can only be called after the file contents
    /// have been loaded into the editor.
    /// If it is a local file, the diff content will be retrieved and the pending diff will be marked as completed.
    /// If it is not a local file, the pending diff will be marked as completed with an empty diff.
    pub fn accept_diff(&mut self, ctx: &mut ViewContext<Self>) {
        match self.file_path() {
            Some(file) => {
                // Begin calculating the diff that will be saved.  When the result comes back, the diff will be marked completed.
                self.editor.update(ctx, |view, ctx| {
                    view.retrieve_unified_diff(file.display().to_string(), ctx)
                });
            }
            None => {
                ctx.emit(LocalCodeEditorEvent::DiffAccepted);
            }
        };
    }

    pub fn close_find_bar(&mut self, should_focus_editor: bool, ctx: &mut ViewContext<Self>) {
        self.editor.update(ctx, |editor, ctx| {
            editor.close_find_bar(should_focus_editor, ctx);
        });
    }

    /// If a single terminal view exists in the active window, returns the active file path's relative to to the terminal's session.
    fn file_path_relative_to_terminal_view(&self, app: &AppContext) -> Option<String> {
        if let Some(terminal_target_fn) = self
            .selection_as_context_tooltip
            .as_ref()
            .map(|tooltip| &tooltip.terminal_target_fn)
        {
            app.windows().active_window().and_then(|window_id| {
                terminal_target_fn(window_id, app).and_then(|terminal_view| {
                    terminal_view
                        .as_ref(app)
                        .active_session_path_if_local(app)
                        .and_then(|cwd| {
                            let is_wsl = terminal_view
                                .as_ref(app)
                                .active_session_wsl_distro(app)
                                .is_some();
                            self.file_path()
                                .and_then(|file_path| to_relative_path(is_wsl, file_path, &cwd))
                        })
                })
            })
        } else {
            None
        }
    }

    fn render_selection_tooltip(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        // If there's a single selection and an active terminal view, we want to give the user an option to add the selection as context.
        self.selection_as_context_tooltip
            .as_ref()
            .and_then(|selection_as_context_tooltip| {
                if self.editor.as_ref(app).selected_lines(app).is_some()
                    && self.file_path_relative_to_terminal_view(app).is_some()
                {
                    let appearance = Appearance::as_ref(app);
                    let theme = appearance.theme();
                    let modifier_keys = if cfg!(target_os = "macos") {
                        "⌘L"
                    } else {
                        "Ctrl-L"
                    };

                    let mut row = Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_main_axis_alignment(MainAxisAlignment::Center)
                        .with_main_axis_size(MainAxisSize::Min);
                    row.add_child(
                        Shrinkable::new(
                            1.,
                            Text::new_inline(
                                "Add as context",
                                appearance.ui_font_family(),
                                appearance.ui_font_size(),
                            )
                            .with_color(theme.active_ui_text_color().into())
                            .finish(),
                        )
                        .finish(),
                    );
                    row.add_child(
                        Container::new(
                            Text::new_inline(
                                modifier_keys,
                                appearance.ui_font_family(),
                                appearance.ui_font_size() * 0.75,
                            )
                            .with_color(theme.disabled_ui_text_color().into())
                            .finish(),
                        )
                        .with_margin_left(8.)
                        .finish(),
                    );

                    Some(
                        Hoverable::new(selection_as_context_tooltip.mouse_state.clone(), |state| {
                            let background_color = if state.is_hovered() {
                                theme.surface_2()
                            } else {
                                theme.surface_1()
                            };
                            let internal_container = Container::new(row.finish())
                                .with_padding_left(12.)
                                .with_padding_right(12.)
                                .with_padding_top(4.)
                                .with_padding_bottom(4.)
                                .finish();
                            Container::new(internal_container)
                                .with_background(background_color)
                                .with_padding_top(4.)
                                .with_padding_bottom(4.)
                                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                                .with_border(Border::all(1.5).with_border_fill(theme.surface_2()))
                                .with_drop_shadow(DropShadow::new_with_standard_offset_and_spread(
                                    DROP_SHADOW_COLOR,
                                ))
                                .finish()
                        })
                        .on_click(move |ctx, _app, _pos| {
                            ctx.dispatch_typed_action(
                                LocalCodeEditorAction::InsertSelectedTextToInput,
                            );
                        })
                        .finish(),
                    )
                } else {
                    None
                }
            })
    }

    /// Opens the prompt for a question about the selected lines, or the cursor's line, addressed
    /// to the Claude Code session best placed to take it.
    fn show_ask_agent(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(file) = self.file_path().map(Path::to_path_buf) else {
            return;
        };
        let lines = self.read_selection(ctx, |editor, app| editor.selection_lines(app));
        let Some((start, end)) = lines else {
            return;
        };
        let window = ctx.window_id();
        let Some(session) = live_sessions(ctx).into_iter().max_by_key(|session| {
            ask_agent::fit(session.cwd.as_deref(), session.window == window, &file)
        }) else {
            self.show_ask_agent_toast("No Claude Code session is running to ask".to_string(), ctx);
            return;
        };
        let agent = CLIAgent::Claude.command_prefix();
        let title = match &session.session_id {
            Some(id) => session_names::display_name(id, agent),
            None => agent.to_string(),
        };
        let path = ask_agent::path_for_session(&file, session.cwd.as_deref());
        let reference = ask_agent::reference(&path, start, end);
        let label = format!("{reference}  →  {title}");
        self.ask_target = Some((
            ask_agent::Target {
                terminal: session.terminal,
                window: session.window,
                title,
            },
            reference,
        ));
        self.ask_agent.update(ctx, |ask, ctx| ask.open(label, ctx));
        ctx.focus(&self.ask_agent);
        ctx.notify();
    }

    /// Reads the editor's selection, with a Vim visual selection turned into a plain one of whole
    /// lines and Vim left in normal mode.
    fn read_selection<R>(
        &mut self,
        ctx: &mut ViewContext<Self>,
        read: impl FnOnce(&CodeEditorView, &AppContext) -> R,
    ) -> R {
        self.editor.update(ctx, |editor, ctx| {
            let has_vim_visual = matches!(editor.vim_mode(ctx), Some(VimMode::Visual(_)));
            if has_vim_visual {
                editor.model.update(ctx, |model, ctx| {
                    model.vim_visual_selection_range(MotionType::Linewise, false, ctx);
                });
            }
            let selection = read(editor, ctx);
            if has_vim_visual {
                editor.enter_vim_normal_mode(ctx);
            }
            selection
        })
    }

    fn close_ask_agent(&mut self, ctx: &mut ViewContext<Self>) {
        self.ask_target = None;
        self.ask_agent.update(ctx, |ask, ctx| ask.close(ctx));
        self.editor.update(ctx, |editor, ctx| editor.focus(ctx));
        ctx.notify();
    }

    fn handle_ask_agent_event(&mut self, event: &AskAgentEvent, ctx: &mut ViewContext<Self>) {
        let question = match event {
            AskAgentEvent::Close => return self.close_ask_agent(ctx),
            AskAgentEvent::Send { question } => question,
        };
        let Some((target, reference)) = self.ask_target.clone() else {
            return;
        };
        // Enter on a session's own permission prompt would answer it, so the question waits.
        let blocked = CLIAgentSessionsModel::as_ref(ctx)
            .session(target.terminal)
            .is_some_and(|session| matches!(session.status, CLIAgentSessionStatus::Blocked { .. }));
        if blocked {
            self.show_ask_agent_toast(
                format!(
                    "{} is waiting on your answer; reply there, then send",
                    target.title
                ),
                ctx,
            );
            return;
        }
        let prompt = format!("{reference} {question}");
        let sent = ctx
            .view_with_id::<TerminalView>(target.window, target.terminal)
            .is_some_and(|terminal| {
                terminal.update(ctx, |terminal, ctx| {
                    terminal.submit_prompt_to_cli_agent(&prompt, ctx)
                })
            });
        let message = if sent {
            format!("Sent to {}", target.title)
        } else {
            format!("{} is no longer running", target.title)
        };
        self.show_ask_agent_toast(message, ctx);
        self.asked = sent.then_some(target);
        self.close_ask_agent(ctx);
    }

    /// Says so once the session asked reports taking the prompt.
    fn confirm_asked_agent(
        &mut self,
        event: &CLIAgentSessionsModelEvent,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(asked) = self
            .asked
            .as_ref()
            .filter(|asked| asked.terminal == event.terminal_view_id())
        else {
            return;
        };
        match event {
            CLIAgentSessionsModelEvent::StatusChanged {
                is_prompt_submit: true,
                ..
            } => {
                let message = format!("{} is working on it", asked.title);
                self.asked = None;
                self.show_ask_agent_toast(message, ctx);
            }
            CLIAgentSessionsModelEvent::Ended { .. } => self.asked = None,
            CLIAgentSessionsModelEvent::StatusChanged { .. }
            | CLIAgentSessionsModelEvent::Started { .. }
            | CLIAgentSessionsModelEvent::SessionUpdated { .. } => {}
        }
    }

    fn show_ask_agent_toast(&self, message: String, ctx: &mut ViewContext<Self>) {
        let window_id = ctx.window_id();
        ToastStack::handle(ctx).update(ctx, |toast_stack, ctx| {
            let toast = DismissibleToast::default(message).with_object_id("ask_agent".to_string());
            toast_stack.add_ephemeral_toast(toast, window_id, ctx);
        });
    }

    fn insert_selected_text_to_input(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(relative_file_path) = self.file_path_relative_to_terminal_view(ctx) else {
            return;
        };

        let selection = self.read_selection(ctx, |editor, app| {
            // selected_lines() returns 1-indexed row numbers.
            editor.selected_lines(app).map(|(start, end)| {
                (
                    LineCount::from(start as usize)..LineCount::from(end as usize),
                    editor.selected_text(app).unwrap_or_default(),
                )
            })
        });
        let Some((line_range, selected_text)) = selection else {
            return;
        };

        ctx.emit(LocalCodeEditorEvent::SelectionAddedAsContext {
            relative_file_path,
            line_range,
            selected_text,
        });
        self.editor.update(ctx, |editor, ctx| {
            editor.clear_selection(ctx);
        });
    }

    pub fn diff(&self) -> Option<&DiffType> {
        self.diff_type.as_ref()
    }

    /// Handles context menu events (like menu closing)
    fn handle_menu_event(&mut self, event: &Event, ctx: &mut ViewContext<Self>) {
        if let Event::Close { .. } = event {
            self.context_menu_state.is_open = false;
        }
        ctx.notify();
    }

    /// Creates menu items for the context menu
    fn context_menu_items(&self) -> Vec<MenuItem<LocalCodeEditorAction>> {
        vec![
            MenuItemFields::new("Go to definition")
                .with_on_select_action(LocalCodeEditorAction::GotoDefinition)
                .into_item(),
            MenuItemFields::new("Find references")
                .with_on_select_action(LocalCodeEditorAction::FindReferences)
                .into_item(),
            MenuItemFields::new("Show callers")
                .with_on_select_action(LocalCodeEditorAction::ShowCallHierarchy { incoming: true })
                .into_item(),
            MenuItemFields::new("Show callees")
                .with_on_select_action(LocalCodeEditorAction::ShowCallHierarchy { incoming: false })
                .into_item(),
        ]
    }

    /// `textDocument/documentSymbol` for this file, when a language server serves it.
    pub fn document_symbols(
        &self,
        app: &AppContext,
    ) -> Option<
        impl std::future::Future<Output = anyhow::Result<Option<lsp_types::DocumentSymbolResponse>>>
        + use<>,
    > {
        let path = self.file_path()?.to_path_buf();
        self.primary_lsp_server()?
            .as_ref(app)
            .document_symbols(path)
            .ok()
    }

    /// Shows the callers (`incoming`) or callees of the symbol at `position`, or at the cursor,
    /// as excerpts with the call sites highlighted.
    pub fn show_call_hierarchy(
        &mut self,
        position: Option<lsp::types::Location>,
        incoming: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        self.context_menu_state.is_open = false;
        let (Some(server), Some(path)) = (
            self.primary_lsp_server().cloned(),
            self.file_path().map(Path::to_path_buf),
        ) else {
            return;
        };
        let position =
            position.unwrap_or_else(|| self.editor().as_ref(ctx).cursor_lsp_position(ctx));
        let prepare = match server.as_ref(ctx).prepare_call_hierarchy(path, position) {
            Ok(prepare) => prepare,
            Err(error) => {
                log::info!("Failed to prepare call hierarchy: {error}");
                return;
            }
        };
        ctx.spawn(prepare, move |me, items, ctx| {
            let Some(item) = items.ok().and_then(|items| items.into_iter().next()) else {
                return;
            };
            let Some(server) = me.primary_lsp_server().cloned() else {
                return;
            };
            let name = item.name.clone();
            if incoming {
                let Ok(calls) = server.as_ref(ctx).incoming_calls(item) else {
                    return;
                };
                ctx.spawn(calls, move |me, calls, ctx| {
                    let sites = calls
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|call| {
                            Some((lsp::lsp_uri_to_path(&call.from.uri).ok()?, call.from_ranges))
                        })
                        .collect();
                    me.show_call_sites(format!("Callers of {name}"), sites, ctx);
                });
            } else {
                let Ok(item_path) = lsp::lsp_uri_to_path(&item.uri) else {
                    return;
                };
                let Ok(calls) = server.as_ref(ctx).outgoing_calls(item) else {
                    return;
                };
                ctx.spawn(calls, move |me, calls, ctx| {
                    let sites = calls
                        .unwrap_or_default()
                        .into_iter()
                        .map(|call| (item_path.clone(), call.from_ranges))
                        .collect();
                    me.show_call_sites(format!("Callees of {name}"), sites, ctx);
                });
            }
        });
    }

    fn show_call_sites(
        &mut self,
        title: String,
        sites: Vec<(PathBuf, Vec<lsp_types::Range>)>,
        ctx: &mut ViewContext<Self>,
    ) {
        let results = ctx.add_typed_action_view(|ctx| MultiBufferView::new(title, ctx));
        results.update(ctx, |results, ctx| {
            for (path, ranges) in sites {
                let spans = ranges.into_iter().map(|range| MatchSpan {
                    line: range.start.line as usize,
                    column: range.start.character as usize,
                    len: if range.end.line == range.start.line {
                        range.end.character.saturating_sub(range.start.character) as usize
                    } else {
                        0
                    },
                });
                results.add_matches(BufferFileLocation::Local(path), spans, ctx);
            }
        });
        ctx.emit(LocalCodeEditorEvent::ShowResults(results));
    }

    /// Perform find references at the cursor position and show the references card.
    fn find_references_at_cursor(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.is_lsp_server_available(ctx) {
            return;
        }
        let editor = self.editor().as_ref(ctx);
        let lsp_position = editor.cursor_lsp_position(ctx);
        let anchor_offset = editor.lsp_location_to_offset(&lsp_position, ctx);
        self.fetch_find_references_and_show(lsp_position, anchor_offset, ctx);
    }

    /// Dismiss any open LSP overlays (hover tooltip and find references card).
    fn dismiss_lsp_overlays(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        let had_refs = self.close_find_references_card(ctx);
        let had_hover = self.lsp_hover_state.clear();
        had_refs || had_hover
    }

    /// Perform goto definition at the cursor position and navigate directly.
    fn goto_definition_at_cursor(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.is_lsp_server_available(ctx) {
            return;
        }
        let lsp_position = self.editor().as_ref(ctx).cursor_lsp_position(ctx);
        let Some(source_server_id) = self
            .lsp_server_with(LspCapability::Definition, ctx)
            .map(|s| s.as_ref(ctx).id())
        else {
            log::debug!("No LSP server available for goto definition");
            return;
        };

        self.call_goto_definition(
            lsp_position,
            move |_me, result, ctx| match result {
                Ok(locations) => {
                    if let Some(location) = locations.first() {
                        ctx.emit(LocalCodeEditorEvent::GotoDefinition {
                            path: location.target.path.clone(),
                            line: location.target.location.line,
                            column: location.target.location.column,
                            source_server_id,
                        });
                    }
                }
                Err(e) => {
                    log::debug!("Failed to get goto definition: {e}");
                }
            },
            ctx,
        );
    }

    /// Show hover (documentation/type info) at the current cursor position.
    fn show_hover_at_cursor(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.is_lsp_server_available(ctx) {
            return;
        }
        let cursor_offset = self.editor().as_ref(ctx).cursor_head_offset(ctx);
        self.lsp_hover_state = LspHoverState::Loading(None);
        self.hover_for_offset(cursor_offset, ctx);
    }

    /// Close the find references card if it is open and refocus the editor.
    /// Returns true if a card was closed.
    fn close_find_references_card(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        if self.find_references_view.is_some() {
            self.find_references_view = None;
            self.editor.update(ctx, |editor, _ctx| {
                editor.set_find_references_anchor_offset(None);
            });
            ctx.focus(&self.editor);
            true
        } else {
            false
        }
    }
}

impl DiffViewer for LocalCodeEditorView {
    fn editor(&self) -> &ViewHandle<CodeEditorView> {
        &self.editor
    }

    fn diff(&self) -> Option<&DiffType> {
        self.diff_type.as_ref()
    }

    fn was_edited(&self) -> bool {
        self.was_edited
    }

    fn reject_diff(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.emit(LocalCodeEditorEvent::DiffRejected);
    }
}

impl Entity for LocalCodeEditorView {
    type Event = LocalCodeEditorEvent;
}

impl View for LocalCodeEditorView {
    fn ui_name() -> &'static str {
        "LocalCodeEditorView"
    }

    fn on_focus(&mut self, focus_ctx: &warpui::FocusContext, ctx: &mut ViewContext<Self>) {
        if !focus_ctx.is_self_focused() {
            return;
        }
        if self.ask_agent.as_ref(ctx).is_open() {
            ctx.focus(&self.ask_agent);
        } else {
            self.editor.update(ctx, |editor, ctx| editor.focus(ctx));
        }
    }

    fn on_blur(&mut self, _blur_ctx: &warpui::BlurContext, ctx: &mut ViewContext<Self>) {
        // When focus leaves this editor's subtree entirely, treat it as a
        // focus-change auto-save (mirrors VS Code's `files.autoSave:
        // onFocusChange`). Focus moving to a child overlay (hover card,
        // find-references card, context menu, etc.) stays within the subtree, so
        // `is_self_or_child_focused` prevents saving on those transitions.
        if !ctx.is_self_or_child_focused() {
            self.auto_save_on_focus_change(ctx);
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn warpui::Element> {
        // Rendering the remote disconnection banner or version conflict banner.
        // Only show the disconnection banner if the file was successfully loaded;
        // if it never loaded, the error/loading state handles that.
        let base: Box<dyn Element> =
            if self.base_content_version.is_some() && self.is_remote_disconnected(app) {
                let appearance = Appearance::as_ref(app);
                let banner = render_remote_disconnected_banner(appearance);
                let mut col = Flex::column().with_child(banner);

                let editor_view = self.render_editor_child(app);
                if self.editor.as_ref(app).needs_vertical_constraint() {
                    col.add_child(Shrinkable::new(1., editor_view).finish());
                } else {
                    col.add_child(editor_view);
                }
                col.finish()
            } else if self.has_version_conflicts(app) {
                let appearance = Appearance::as_ref(app);
                let banner = render_unsaved_changes_banner(
                    appearance,
                    self.conflict_banner_mouse_states
                        .discard_mouse_state
                        .clone(),
                    self.conflict_banner_mouse_states
                        .overwrite_mouse_state
                        .clone(),
                );
                let mut col = Flex::column().with_child(banner);

                let editor_view = self.render_editor_child(app);
                if self.editor.as_ref(app).needs_vertical_constraint() {
                    col.add_child(Shrinkable::new(1., editor_view).finish());
                } else {
                    col.add_child(editor_view);
                }
                col.finish()
            } else {
                self.render_editor_child(app)
            };

        let base_with_handler =
            Hoverable::new(self.context_menu_state.mouse_state.clone(), |_| base)
                .on_right_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(LocalCodeEditorAction::OpenContextMenu);
                })
                .finish();

        let mut stack = Stack::new()
            .with_constrain_absolute_children()
            .with_child(base_with_handler);

        let editor = self.editor().as_ref(app);
        let mut tooltips = Vec::new();
        if self.selection_as_context_tooltip.is_some() {
            // When a single terminal exists in the window and the user has made a selection (but isn't currently selecting),
            // we render a tooltip that allows them to add the selected text to the terminal context.
            let is_ai_enabled = AISettings::as_ref(app).is_any_ai_enabled(app);
            if is_ai_enabled
                && FeatureFlag::SelectionAsContext.is_enabled()
                && !editor.is_selecting()
            {
                tooltips.extend(self.render_selection_tooltip(app));
            }
        }
        if !tooltips.is_empty() {
            let row = Flex::row().with_spacing(6.).with_children(tooltips).finish();
            stack.add_positioned_child(row, editor.selection_position_anchor(app));
        }

        // Render context menu if open
        if self.context_menu_state.is_open {
            stack.add_positioned_child(
                ChildView::new(&self.context_menu).finish(),
                editor.selection_position_anchor(app),
            )
        }
        // Render find references card if loaded (render before hover tooltip so hover appears on top)
        if let Some(references_view) = &self.find_references_view {
            let provider = editor.show_find_references_provider();

            // Get the cached gutter position from the last paint (in screen coordinates).
            // Same pattern as comment editor in CodeEditorView::render.
            let line_location = app.element_position_by_id_at_last_frame(
                editor.window_id(),
                editor.find_references_save_position_id(),
            );

            // Determine if we should show the card.
            // When line_location is None (first frame or anchor not rendered), default to true.
            // This matches the comment editor pattern and avoids a one-frame delay on first click.
            // The scroll-bounding check only runs when we have a cached position.
            let should_show = match line_location {
                Some(line_location) => {
                    provider.should_show_find_references_card(line_location, app)
                }
                None => true,
            };

            if should_show {
                // Compute positioning fresh from the stable CharOffset each frame.
                // Same pattern as comment editor which uses vertical_offset_at_render_location.
                if let Some(positioning) = self.find_references_card_positioning(app) {
                    stack.add_positioned_overlay_child(
                        ChildView::new(references_view).finish(),
                        positioning,
                    );
                }
            }
        }

        stack.extend(
            [
                self.anchored_hover_tooltip(app),
                self.render_completion_overlay(app),
                self.render_signature_help(app),
                self.render_code_actions_menu(app),
            ]
            .into_iter()
            .flatten(),
        );
        stack.extend(self.anchored_blame(app));

        if self.ask_agent.as_ref(app).is_open() {
            let prompt = Dismiss::new(ChildView::new(&self.ask_agent).finish())
                .on_dismiss(|ctx, _app| {
                    ctx.dispatch_typed_action(LocalCodeEditorAction::CloseAskAgent);
                })
                .finish();
            stack.add_overlay_child(prompt);
        }

        if let Some(footer) = &self.footer {
            let mut col = Flex::column();

            if self.editor.as_ref(app).needs_vertical_constraint() {
                col.add_child(Shrinkable::new(1., stack.finish()).finish());
            } else {
                col.add_child(stack.finish());
            }
            col.with_child(ChildView::new(footer).finish()).finish()
        } else {
            stack.finish()
        }
    }
}

impl TypedActionView for LocalCodeEditorView {
    type Action = LocalCodeEditorAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            LocalCodeEditorAction::CompletionAcceptRow(row) => {
                self.editor
                    .update(ctx, |editor, ctx| editor.accept_completion_row(*row, ctx));
            }
            LocalCodeEditorAction::CodeActionAcceptRow(row) => {
                self.editor
                    .update(ctx, |editor, ctx| editor.accept_code_action_row(*row, ctx));
            }
            LocalCodeEditorAction::InsertSelectedTextToInput => {
                self.insert_selected_text_to_input(ctx);
            }
            LocalCodeEditorAction::AskAgent => self.show_ask_agent(ctx),
            LocalCodeEditorAction::CloseAskAgent => self.close_ask_agent(ctx),
            LocalCodeEditorAction::SaveFile => {
                if let Err(ImmediateSaveError::FailedToSave(err)) = self.save_local(ctx) {
                    report_error!(&err);
                    ctx.emit(LocalCodeEditorEvent::FailedToSave {
                        error: Arc::new(err),
                    });
                };
            }
            LocalCodeEditorAction::DiscardUnsavedChanges => {
                if let Some(path) = self.file_path().map(Path::to_path_buf) {
                    self.base_content_version = Some(self.editor().as_ref(ctx).version(ctx));
                    ctx.emit(LocalCodeEditorEvent::DiscardUnsavedChanges { path });
                } else if self.has_remote_conflict {
                    // Remote file: re-open the buffer from the server to get
                    // the latest on-disk content. The BufferLoaded event will
                    // clear has_remote_conflict and update base_content_version.
                    // If the re-open fails, has_remote_conflict stays true and
                    // the banner remains visible so the user can retry.
                    if let Some(file_id) = self.file_id() {
                        GlobalBufferModel::handle(ctx).update(ctx, |model, ctx| {
                            model.reopen_remote_buffer(file_id, ctx);
                        });
                    }
                }
            }
            LocalCodeEditorAction::NavigateToTarget(location) => {
                let Some(source_server_id) = self
                    .lsp_server_with(LspCapability::Definition, ctx)
                    .map(|s| s.as_ref(ctx).id())
                else {
                    log::debug!("No LSP server available for navigate to target");
                    return;
                };
                ctx.emit(LocalCodeEditorEvent::GotoDefinition {
                    path: location.path.clone(),
                    line: location.location.line,
                    column: location.location.column,
                    source_server_id,
                });
            }
            LocalCodeEditorAction::GotoDefinition => {
                self.context_menu_state.is_open = false;
                // Cursor was already set to right-click position, use it
                self.goto_definition_at_cursor(ctx);
            }
            LocalCodeEditorAction::FindReferences => {
                self.context_menu_state.is_open = false;
                self.find_references_at_cursor(ctx);
            }
            LocalCodeEditorAction::ShowCallHierarchy { incoming } => {
                self.show_call_hierarchy(None, *incoming, ctx);
            }
            LocalCodeEditorAction::OpenBlameCommitUrl(url) => {
                self.blame_text_mouse = Default::default();
                self.blame_tip_mouse = Default::default();
                ctx.open_url(url);
                ctx.notify();
            }
            LocalCodeEditorAction::SetSideBySideDiff(side_by_side) => {
                CodeSettings::handle(ctx).update(ctx, |settings, ctx| {
                    warp_errors::report_if_error!(
                        settings.side_by_side_diff.set_value(*side_by_side, ctx)
                    )
                });
            }
            LocalCodeEditorAction::OpenContextMenu => {
                // Only show context menu if LSP is available
                if self.is_lsp_server_available(ctx) {
                    self.context_menu_state.is_open = true;
                    let menu_items = self.context_menu_items();
                    self.context_menu.update(ctx, move |menu, ctx| {
                        menu.set_items(menu_items, ctx);
                        ctx.notify();
                    });
                    ctx.notify();
                }
            }
            LocalCodeEditorAction::FetchAndShowFindReferences {
                lsp_position,
                anchor_offset,
            } => {
                // Lazily fetch find-references as fallback when at the definition.
                // This is triggered on cmd-click when go-to-definition has no different location.
                self.fetch_find_references_and_show(lsp_position.clone(), *anchor_offset, ctx);
            }
        }
    }
}

/// Renders a banner warning that the file has saved changes not reflected in the diff
/// Every server registered for `language`, highest priority first.
#[cfg(feature = "local_fs")]
fn server_types_for(language: LanguageId) -> Vec<lsp::ServerId> {
    lsp::registry()
        .servers_for(language)
        .into_iter()
        .map(|manifest| lsp::ServerId::new(&manifest.id))
        .collect()
}

pub fn render_unsaved_changes_banner(
    appearance: &Appearance,
    discard_mouse_state: MouseStateHandle,
    overwrite_mouse_state: MouseStateHandle,
) -> Box<dyn Element> {
    let left = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(
            Container::new(
                ConstrainedBox::new(
                    Icon::Warning
                        .to_warpui_icon(appearance.theme().active_ui_text_color())
                        .finish(),
                )
                .with_height(16.)
                .with_width(16.)
                .finish(),
            )
            .with_margin_right(8.)
            .finish(),
        )
        .with_child(
            Shrinkable::new(
                1.,
                Text::new(
                    "This file has saved changes that are not reflected here.",
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_color(appearance.theme().active_ui_text_color().into())
                .soft_wrap(true)
                .finish(),
            )
            .finish(),
        )
        .finish();

    let right = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(
            appearance
                .ui_builder()
                .button(ButtonVariant::Text, discard_mouse_state)
                .with_text_label("Discard this version".into())
                .with_style(UiComponentStyles {
                    height: Some(24.),
                    padding: Some(Coords {
                        left: 8.,
                        right: 8.,
                        ..Default::default()
                    }),
                    font_color: Some(appearance.theme().active_ui_text_color().into()),
                    ..Default::default()
                })
                .build()
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(LocalCodeEditorAction::DiscardUnsavedChanges)
                })
                .finish(),
        )
        .with_child(
            Container::new(
                appearance
                    .ui_builder()
                    .button(ButtonVariant::Outlined, overwrite_mouse_state)
                    .with_text_label("Overwrite".into())
                    .with_style(UiComponentStyles {
                        font_color: Some(appearance.theme().active_ui_text_color().into()),
                        ..Default::default()
                    })
                    .build()
                    .on_click(move |ctx, _, _| {
                        ctx.dispatch_typed_action(LocalCodeEditorAction::SaveFile)
                    })
                    .finish(),
            )
            .with_margin_left(4.)
            .finish(),
        )
        .finish();

    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(Shrinkable::new(1., left).finish())
            .with_child(right)
            .finish(),
    )
    .with_background(appearance.theme().text_selection_as_context_color())
    .with_padding_top(4.)
    .with_padding_bottom(4.)
    .with_padding_left(12.)
    .with_padding_right(12.)
    .finish()
}

/// Renders a banner indicating that the remote SSH session is disconnected
/// and save / auto-reload are unavailable.
pub fn render_remote_disconnected_banner(appearance: &Appearance) -> Box<dyn Element> {
    let row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_child(
            Container::new(
                ConstrainedBox::new(
                    Icon::Warning
                        .to_warpui_icon(appearance.theme().active_ui_text_color())
                        .finish(),
                )
                .with_height(16.)
                .with_width(16.)
                .finish(),
            )
            .with_margin_right(8.)
            .finish(),
        )
        .with_child(
            Shrinkable::new(
                1.,
                Text::new(
                    "Remote host disconnected. You will not be able to see updates and save changes.",
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_color(appearance.theme().active_ui_text_color().into())
                .soft_wrap(true)
                .finish(),
            )
            .finish(),
        )
        .finish();

    Container::new(row)
        .with_background(appearance.theme().text_selection_as_context_color())
        .with_padding_top(8.)
        .with_padding_bottom(8.)
        .with_padding_left(12.)
        .with_padding_right(12.)
        .finish()
}

/// Renders a small yellow circle with tooltip indicating unsaved changes
pub fn render_unsaved_circle_with_tooltip(
    mouse_state: MouseStateHandle,
    tooltip_text: String,
    size: f32,
    right_margin: f32,
    appearance: &Appearance,
) -> Box<dyn Element> {
    Hoverable::new(mouse_state, |state| {
        let rect = Container::new(
            ConstrainedBox::new(
                Rect::new()
                    .with_background_color(appearance.theme().active_ui_text_color().into())
                    .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
                    .finish(),
            )
            .with_width(size)
            .with_height(size)
            .finish(),
        )
        .with_margin_right(right_margin)
        .finish();

        if state.is_hovered() {
            let mut stack = Stack::new().with_child(rect);

            let tooltip = appearance
                .ui_builder()
                .tool_tip(tooltip_text)
                .build()
                .finish();

            stack.add_positioned_overlay_child(
                tooltip,
                OffsetPositioning::offset_from_parent(
                    Vector2F::new(0., 4.),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::BottomMiddle,
                    ChildAnchor::TopMiddle,
                ),
            );
            stack.finish()
        } else {
            rect
        }
    })
    .finish()
}

/// Provider for determining find references card visibility based on scroll state.
#[derive(Debug)]
pub struct ShowFindReferencesCard {
    pub editor_window_id: WindowId,
    /// Optional: position ID of parent scrollable container (e.g., code review list).
    /// If None, card is in standalone LocalCodeEditorView - visibility is determined
    /// by whether the anchor gutter element is rendered (cached position exists).
    pub parent_scrollable_position_id: Option<String>,
}

impl ShowFindReferencesCardProvider for ShowFindReferencesCard {
    fn should_show_find_references_card(
        &self,
        card_anchor_location: RectF,
        app: &AppContext,
    ) -> bool {
        // For standalone editors (no parent scrollable), we don't need to check scroll bounds.
        let Some(parent_position_id) = &self.parent_scrollable_position_id else {
            return true;
        };

        // For editors within a parent scrollable (e.g., code review), check if anchor
        // is within the parent's visible bounds.
        let Some(parent_bounds) =
            app.element_position_by_id_at_last_frame(self.editor_window_id, parent_position_id)
        else {
            return false;
        };

        // Check if anchor point is within parent scrollable bounds
        // Use same logic as ShowCommentEditor: check upper-right and lower-left corners
        let upper_right_in = parent_bounds.contains_point(card_anchor_location.upper_right());
        let lower_left_in = parent_bounds.contains_point(card_anchor_location.lower_left());
        upper_right_in || lower_left_in
    }
}
