use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use chrono::{DateTime, Local, Utc};
use string_offset::CharOffset;
use warp_editor::render::model::LineCount;
use warpui::elements::new_scrollable::{
    NewScrollable, NewScrollableElement, ScrollableAppearance, SingleAxisConfig,
};
use warpui::elements::{
    Border, ChildView, Clipped, ClippedScrollStateHandle, ConstrainedBox, Container, CornerRadius,
    CrossAxisAlignment, Empty, Expanded, Flex, Hoverable, List, ListState, MainAxisAlignment,
    MainAxisSize, MouseStateHandle, ParentElement, Radius, Rect, ScrollStateHandle, Shrinkable,
    Text,
};
use warpui::elements::{ScrollOffset, ScrollbarWidth};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::{EditableBinding, FixedBinding};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{
    AppContext, Element, EntityId, SingletonEntity, TypedActionView as _, ViewContext, ViewHandle,
};

use super::{CodeReviewAction, CodeReviewView, CodeReviewViewState, FileState};
use crate::appearance::Appearance;
use crate::code::editor::comment_editor::create_readonly_comment_markdown_editor;
use crate::code::editor::line::EditorLineLocation;
use crate::code::local_code_editor::LocalCodeEditorView;
use crate::code_review::comment_rendering::{HeaderClickHandler, render_note_card};
use crate::code_review::comments::{AttachedReviewComment, CommentId};
use crate::code_review::diff_state::DiffMode;
use crate::code_review::pr_entry::{EntryTarget, Pick, live_sessions};
use crate::editor::InteractionState;
use crate::editor::{EditorOptions, EditorView, Event as EditorEvent, TextOptions};
use crate::notebooks::editor::view::RichTextEditorView;
use crate::projects::ProjectsModel;
use crate::reviews::doubts::{self, ALL, Doubt, Entry};
use crate::reviews::store::ReviewStore;
use crate::reviews::{
    Chunk, Opened, PrRef, Review, Verdict, git, is_noise, log_event, reading_order, signals,
};
use crate::terminal::TerminalView;
use crate::terminal::cli_agent_sessions::{
    CLIAgentSessionContext, CLIAgentSessionStatus, CLIAgentSessionsModel,
    CLIAgentSessionsModelEvent,
};
use crate::view_components::DismissibleToast;
use crate::workspace::{ToastStack, WorkspaceAction};

const SMALL: f32 = 11.;
const METER_WIDTH: f32 = 96.;
const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";

pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;

    let keys = id!("PrReviewKeys");
    let pr = CodeReviewAction::Pr;
    app.register_fixed_bindings([
        FixedBinding::new("j", pr(PrAction::Move(true)), keys.clone()),
        FixedBinding::new("k", pr(PrAction::Move(false)), keys.clone()),
        FixedBinding::new("space", pr(PrAction::NextHunk), keys.clone()),
        FixedBinding::new("u", pr(PrAction::MarkRead), keys),
        FixedBinding::new("escape", pr(PrAction::Escape), id!("PrReview")),
    ]);
    let commands = [
        (
            "review:mark_read",
            "Review: Mark read, go to the next unread",
            PrAction::MarkRead,
        ),
        (
            "review:next_file",
            "Review: Next file",
            PrAction::Move(true),
        ),
        (
            "review:previous_file",
            "Review: Previous file",
            PrAction::Move(false),
        ),
        (
            "review:next_change",
            "Review: Next change",
            PrAction::NextHunk,
        ),
        (
            "review:skip_noise",
            "Review: Skip noise files",
            PrAction::SkipNoise,
        ),
        ("review:sync", "Review: Sync with GitHub", PrAction::Sync),
        (
            "review:since_read",
            "Review: Show changes since your read",
            PrAction::ShowSince,
        ),
        (
            "review:back_to_pr",
            "Review: Back to the pull request",
            PrAction::BackToPr,
        ),
        (
            "review:description",
            "Review: Toggle the PR description",
            PrAction::ToggleDescription,
        ),
        (
            "review:commits",
            "Review: Go to Commits",
            PrAction::Tab(PrTab::Commits),
        ),
        (
            "review:doubts",
            "Review: Go to Doubts",
            PrAction::Thread(true),
        ),
    ];
    app.register_editable_bindings(commands.map(|(name, description, action)| {
        EditableBinding::new(name, description, CodeReviewAction::Pr(action))
            .with_context_predicate(id!("PrReview"))
    }));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrTab {
    Files,
    Commits,
}

/// What the panel diffs: the PR against its merge-base, the head against the head read last, or
/// one commit against its parent.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Base {
    Pr,
    Since,
    Commit { sha: String, path: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum PrAction {
    Tab(PrTab),
    Move(bool),
    NextHunk,
    MarkRead,
    MarkFile(String),
    SkipNoise,
    ToggleDescription,
    Sync,
    ShowSince,
    /// Flips between the PR diff and the since-your-read view, landing on this file.
    ToggleSince(String),
    BackToPr,
    ToggleCommit(String),
    OpenCommitFile {
        sha: String,
        path: String,
    },
    MarkCommit(String),
    ToggleDoubt(String),
    Resolve(String),
    Jump(String),
    JumpTo {
        path: String,
        line: u32,
    },
    /// Opens the conversation, asks only when true.
    Thread(bool),
    ThreadAsks,
    ThreadCommit(Option<String>),
    PickThreadCommit,
    /// Picks or unpicks a note to send.
    ToggleNote(String),
    /// Opens or closes the list of sessions to send notes to.
    PickSendSession,
    /// Sends the picked notes, or every unsent note, to the session at this index of the list.
    SendNotes(usize),
    /// Opens or closes the box for typing a note that points at `@path:line`.
    NewNote,
    Escape,
}

/// A doubt waiting for its session to be free.
struct Outgoing {
    doubt: String,
    terminal: EntityId,
    text: String,
}

/// What the conversation list shows.
#[derive(Default)]
struct ThreadFilter {
    asks: bool,
    commit: Option<String>,
    picking_commit: bool,
    /// Entry ids of the notes picked to send together.
    selected: HashSet<String>,
    /// The sessions offered while picking where to send notes.
    send_sessions: Option<Vec<doubts::Session>>,
}

/// A conversation card, by its index in the doubts or the entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThreadKey {
    Ask(usize),
    Note(usize),
}

/// Conversation cards around the scroll position whose answers get a Markdown view.
const ANSWERS_BEHIND: usize = 4;
const ANSWERS_AHEAD: usize = 12;

/// What the sidebar shows per file, for the review and base on screen.
#[derive(Default)]
struct Marks {
    read: HashSet<String>,
    /// Kind badge, `ws`, and signal glyphs.
    tags: HashMap<String, Vec<&'static str>>,
    noise_left: usize,
}

impl Marks {
    fn new(review: &Review, base: &Base) -> Self {
        let read = match base {
            Base::Commit { sha, .. } => review
                .chunks
                .iter()
                .filter(|c| &c.sha == sha && c.verdict != Verdict::None)
                .map(|c| c.path.clone())
                .collect(),
            Base::Pr | Base::Since => review.read_files.keys().cloned().collect(),
        };
        let mut tags: HashMap<String, Vec<&'static str>> = HashMap::new();
        for file in &review.files {
            let file_tags = tags.entry(file.path.clone()).or_default();
            file_tags.extend(file.kind.badge());
            if file.ws_only {
                file_tags.push("ws");
            }
        }
        for (path, found) in &review.signals {
            tags.entry(path.clone()).or_default().extend(
                found
                    .iter()
                    .filter_map(|signal| signals::glyph(&signal.kind)),
            );
        }
        let noise_left = review
            .files
            .iter()
            .filter(|file| is_noise(file) && !review.is_read(&file.path))
            .count();
        Self {
            read,
            tags,
            noise_left,
        }
    }
}

pub(super) struct PrReview {
    pr: PrRef,
    store: Option<ReviewStore>,
    review: Option<Review>,
    error: Option<String>,
    auth: git::Auth,
    tab: PrTab,
    base: Base,
    description: Option<ViewHandle<RichTextEditorView>>,
    description_open: bool,
    syncing: bool,
    open_commits: HashSet<String>,
    /// File index and hunk index of the last change `space` went to.
    hunk: Option<(usize, usize)>,
    /// The file at the top of the viewport and the 1-based change of it that reached the top,
    /// from the last scroll.
    top_change: Option<(String, usize)>,
    /// A file, and a line in it, to show once the diffs load.
    pending: Option<(String, Option<u32>)>,
    doubts: Vec<Doubt>,
    entries: Vec<Entry>,
    /// Answers as Markdown, once for the cards in the diff and once for the conversation.
    answers: HashMap<String, ViewHandle<RichTextEditorView>>,
    thread_answers: HashMap<String, ViewHandle<RichTextEditorView>>,
    /// The conversation's cards in order, one row each in `thread_list`.
    thread_keys: Vec<ThreadKey>,
    thread_list: ListState<()>,
    thread_scroll: ScrollStateHandle,
    thread_picker_scroll: ClippedScrollStateHandle,
    open_doubts: HashSet<String>,
    entry: ViewHandle<EntryTarget>,
    /// The box for a note typed in the conversation, while it is open.
    composer: Option<ViewHandle<EditorView>>,
    thread: ThreadFilter,
    outbox: Vec<Outgoing>,
    /// Terminals handed a doubt that the user has not submitted yet.
    pasted: HashSet<EntityId>,
    marks: Marks,
    mice: RefCell<HashMap<u64, MouseStateHandle>>,
}

impl PrReview {
    // ponytail: hashed keys, a collision shares one hover state between two controls.
    fn mouse(&self, key: &[&str]) -> MouseStateHandle {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        self.mice
            .borrow_mut()
            .entry(hasher.finish())
            .or_default()
            .clone()
    }

    fn refresh_marks(&mut self) {
        self.marks = self
            .review
            .as_ref()
            .map(|review| Marks::new(review, &self.base))
            .unwrap_or_default();
    }

    fn queued(&self, id: &str) -> bool {
        self.outbox.iter().any(|out| out.doubt == id)
    }

    fn unseen(&self) -> usize {
        self.doubts
            .iter()
            .filter(|d| !d.answer.is_empty() && !d.seen)
            .count()
    }

    fn state(&self, doubt: &Doubt) -> &'static str {
        if doubt.resolved {
            "resolved"
        } else if !doubt.answer.is_empty() {
            if doubt.done {
                "answered"
            } else {
                "answering…"
            }
        } else if self.queued(&doubt.id) {
            "waiting on you"
        } else if doubt.done {
            "no answer recorded"
        } else {
            "waiting…"
        }
    }

    fn save_doubt(&self, doubt: &Doubt) {
        if let Some(store) = &self.store
            && let Err(err) = store.save_doubt(&self.pr, doubt)
        {
            log::warn!("Failed to save doubt {}: {err:#}", doubt.id);
        }
    }

    /// Adds or rewrites an entry; a rewrite keeps when and to whom it was first sent.
    fn put_entry(&mut self, mut entry: Entry) {
        match self
            .entries
            .iter_mut()
            .find(|e| e.entry_id == entry.entry_id)
        {
            Some(old) => {
                entry.created = old.created;
                if entry.target.is_empty() {
                    entry.target = old.target.clone();
                }
                *old = entry.clone();
            }
            None => self.entries.push(entry.clone()),
        }
        if let Some(store) = &self.store
            && let Err(err) = store.save_entry(&self.pr, &entry)
        {
            log::warn!("Failed to save entry {}: {err:#}", entry.entry_id);
        }
    }

    /// The conversation, oldest first, through the filter.
    fn thread_items(&self) -> Vec<ThreadKey> {
        let in_commit: Option<HashSet<&str>> = self.thread.commit.as_ref().map(|sha| {
            self.review
                .iter()
                .flat_map(|review| &review.chunks)
                .filter(|chunk| &chunk.sha == sha)
                .map(|chunk| chunk.path.as_str())
                .collect()
        });
        let shown = |path: &str| in_commit.as_ref().is_none_or(|paths| paths.contains(path));
        let ids: HashSet<&str> = self.doubts.iter().map(|d| d.id.as_str()).collect();
        let mut items: Vec<(DateTime<Utc>, ThreadKey)> = self
            .doubts
            .iter()
            .enumerate()
            .filter(|(_, d)| shown(&d.path))
            .map(|(index, d)| (d.at, ThreadKey::Ask(index)))
            .collect();
        if !self.thread.asks {
            items.extend(
                self.entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| shown(&e.path))
                    .filter(|(_, e)| !ids.contains(e.entry_id.as_str()))
                    .filter(|(_, e)| !e.reply_to.as_deref().is_some_and(|id| ids.contains(id)))
                    .map(|(index, e)| (e.created, ThreadKey::Note(index))),
            );
        }
        items.sort_by_key(|(at, _)| *at);
        items.into_iter().map(|(_, item)| item).collect()
    }

    /// Whether `path` reads as done in what the panel shows.
    fn is_read(&self, path: &str) -> bool {
        self.marks.read.contains(path)
    }

    fn pill(
        &self,
        key: &[&str],
        label: Box<dyn Element>,
        action: PrAction,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let (outline, hover) = (theme.outline(), theme.surface_2());
        let action = CodeReviewAction::Pr(action);
        Hoverable::new(self.mouse(key), move |state| {
            let mut container = Container::new(label)
                .with_horizontal_padding(8.)
                .with_vertical_padding(3.)
                .with_border(Border::all(1.).with_border_fill(outline))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
            if state.is_hovered() {
                container = container.with_background(hover);
            }
            container.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish()
    }

    fn row(
        &self,
        key: &[&str],
        child: Box<dyn Element>,
        action: PrAction,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let hover = appearance.theme().surface_2();
        let action = CodeReviewAction::Pr(action);
        Hoverable::new(self.mouse(key), move |state| {
            let mut container = Container::new(child)
                .with_vertical_padding(4.)
                .with_horizontal_padding(8.)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
            if state.is_hovered() {
                container = container.with_background(hover);
            }
            container.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish()
    }
}

fn text(
    content: impl Into<std::borrow::Cow<'static, str>>,
    size: f32,
    color: pathfinder_color::ColorU,
    appearance: &Appearance,
) -> Box<dyn Element> {
    Text::new(content, appearance.ui_font_family(), size)
        .with_color(color)
        .soft_wrap(false)
        .with_clip(ClipConfig::end())
        .finish()
}

/// Splits `@path:a` or `@path:a-b` off the front of a typed note: the path, the 1-based lines and
/// the rest as the body. `None` without a reference or a body.
fn parse_reference(text: &str) -> Option<(String, (u32, u32), String)> {
    let text = text.trim().strip_prefix('@')?;
    let (reference, body) = text.split_once(char::is_whitespace)?;
    let (path, lines) = reference.rsplit_once(':')?;
    let (start, end) = match lines.split_once('-') {
        Some((start, end)) => (start.parse().ok()?, end.parse().ok()?),
        None => {
            let line = lines.parse().ok()?;
            (line, line)
        }
    };
    let path = path.trim_start_matches("./");
    let body = body.trim();
    (!path.is_empty() && start >= 1 && end >= start && !body.is_empty())
        .then(|| (path.to_string(), (start, end), body.to_string()))
}

/// A note the user saved without sending it to any session.
fn is_unsent_note(entry: &Entry) -> bool {
    entry.author_kind == "user" && entry.target.is_empty()
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

fn lines_of(text: &str, start: u32, end: u32) -> String {
    text.lines()
        .skip(start.saturating_sub(1) as usize)
        .take(end.saturating_sub(start) as usize + 1)
        .collect::<Vec<_>>()
        .join("\n")
}

fn when(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%b %-d %H:%M").to_string()
}

/// `path:L12` or `path:L12–L40`.
fn lines_label(path: &str, start: i32, end: i32) -> String {
    if start == end {
        format!("{path}:L{start}")
    } else {
        format!("{path}:L{start}–L{end}")
    }
}

impl CodeReviewView {
    /// Turns this panel into the review of the pull request whose checkout it shows.
    pub(super) fn attach_pr_review(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(dir) = self
            .repo_path()
            .and_then(|path| path.to_local_path())
            .map(|path| path.to_path_buf())
        else {
            return;
        };
        let Some(pr) = crate::reviews::pr_for_checkout(&dir, ctx) else {
            return;
        };
        let store = crate::reviews::store_for(&pr, ctx);
        let (doubts, entries) = store
            .as_ref()
            .map(|store| (store.doubts(&pr), store.entries(&pr)))
            .unwrap_or_default();
        let entry = ctx.add_typed_action_view({
            let pr = pr.clone();
            move |ctx| EntryTarget::new(pr, ctx)
        });
        self.pr = Some(Box::new(PrReview {
            pr,
            store,
            review: None,
            error: None,
            auth: git::Auth::default(),
            tab: PrTab::Files,
            base: Base::Pr,
            description: None,
            description_open: false,
            syncing: false,
            open_commits: HashSet::new(),
            hunk: None,
            top_change: None,
            pending: None,
            doubts,
            entries,
            answers: HashMap::new(),
            thread_answers: HashMap::new(),
            thread_keys: Vec::new(),
            thread_list: self.pr_thread_list(ctx),
            thread_scroll: ScrollStateHandle::default(),
            thread_picker_scroll: ClippedScrollStateHandle::default(),
            open_doubts: HashSet::new(),
            entry,
            composer: None,
            thread: ThreadFilter::default(),
            outbox: Vec::new(),
            pasted: HashSet::new(),
            marks: Marks::default(),
            mice: Default::default(),
        }));
        self.file_sidebar_expanded = true;
        self.pr_thread_changed(ctx);
        ctx.subscribe_to_model(&CLIAgentSessionsModel::handle(ctx), |me, _, event, ctx| {
            me.on_agent_event(event, ctx);
        });
        self.pr_open(false, ctx);
    }

    pub(super) fn is_pr_review(&self) -> bool {
        self.pr.is_some()
    }

    /// A review reads the checkout: no edits, no reverts, and comment boxes with a target.
    pub(super) fn pr_prepare_editor(
        &self,
        local: &ViewHandle<LocalCodeEditorView>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(pr) = &self.pr else {
            return;
        };
        let changed: Arc<HashSet<String>> = Arc::new(
            pr.review
                .iter()
                .flat_map(|review| review.files.iter().map(|file| file.path.clone()))
                .collect(),
        );
        let root = pr.pr.checkout_dir();
        let entry = pr.entry.clone();
        local.update(ctx, |local, ctx| {
            if let Some(root) = root {
                local.enable_hover_intel(root, changed);
            }
            local.editor().update(ctx, |editor, ctx| {
                editor.set_entry_target(entry, ctx);
                editor.hide_revert_diff_hunk_button();
                editor.set_interaction_state(InteractionState::Selectable, ctx);
            });
        });
    }

    fn pr_toast(&self, text: String, ctx: &mut ViewContext<Self>) {
        let window_id = self.window_id;
        ToastStack::handle(ctx).update(ctx, |stack, ctx| {
            stack.add_ephemeral_toast(DismissibleToast::default(text), window_id, ctx);
        });
    }

    fn pr_open(&mut self, sync: bool, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        if pr.syncing {
            return;
        }
        pr.syncing = true;
        let open = crate::reviews::open_for(pr.pr.clone(), ctx);
        ctx.spawn(open, move |me, result, ctx| {
            if let Some(pr) = me.pr.as_mut() {
                pr.syncing = false;
            }
            match result {
                Ok(opened) => me.pr_opened(opened, sync, ctx),
                Err(err) if sync => me.pr_toast(format!("{err:#}"), ctx),
                Err(err) => {
                    if let Some(pr) = me.pr.as_mut() {
                        pr.error = Some(format!("{err:#}"));
                    }
                }
            }
            ctx.notify();
        });
        ctx.notify();
    }

    fn pr_opened(&mut self, opened: Opened, sync: bool, ctx: &mut ViewContext<Self>) {
        let Opened {
            review,
            auth,
            head_changed,
            ..
        } = opened;
        let (id, title) = (review.pr.project_id(), review.title.clone());
        let saved = ProjectsModel::handle(ctx).update(ctx, |model, ctx| {
            model.update_config(
                &id,
                |config| match &mut config.review {
                    Some(section) if section.title.as_ref() != Some(&title) => {
                        section.title = Some(title);
                        true
                    }
                    Some(_) | None => false,
                },
                ctx,
            )
        });
        if let Err(err) = saved {
            log::warn!("Failed to save the review title: {err:#}");
        }
        if !sync {
            log_event(
                "open",
                &review.pr,
                serde_json::json!({ "head": review.head_sha }),
            );
        }
        let toast = sync.then(|| {
            if head_changed {
                let changed = review.changed_since.len();
                format!(
                    "new head {}: {changed} file{} changed, {} still read",
                    short(&review.head_sha),
                    if changed == 1 { "" } else { "s" },
                    review.read_files.len()
                )
            } else {
                "head unchanged".to_string()
            }
        });
        let description = (!review.body.trim().is_empty())
            .then(|| create_readonly_comment_markdown_editor(&review.body, false, None, ctx));
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        if let Some(store) = &pr.store {
            store.touch(&pr.pr);
        }
        pr.error = None;
        pr.auth = auth;
        pr.description = description;
        let since = sync && head_changed && !review.changed_since.is_empty();
        if !sync {
            let order = reading_order(&review.files);
            pr.pending = order
                .iter()
                .find(|file| !review.is_read(&file.path) && !is_noise(file))
                .map(|file| (file.path.clone(), None));
        }
        pr.review = Some(review);
        if let Some(toast) = toast {
            self.pr_toast(toast, ctx);
        }
        let base = if since { Base::Since } else { Base::Pr };
        self.pr_set_base(base, ctx);
    }

    /// Checks out what `base` reads and points the diff at it.
    fn pr_set_base(&mut self, base: Base, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        let Some(review) = &pr.review else {
            return;
        };
        let (rev, from) = match &base {
            Base::Pr => (review.head_sha.clone(), review.base_sha.clone()),
            Base::Since => (review.head_sha.clone(), git::prev_head_ref(&pr.pr)),
            Base::Commit { sha, path } => {
                let parent = review
                    .commits
                    .iter()
                    .find(|commit| &commit.sha == sha)
                    .and_then(|commit| commit.parents.first().cloned())
                    .unwrap_or_else(|| format!("{sha}^"));
                pr.pending = Some((path.clone(), None));
                (sha.clone(), parent)
            }
        };
        let (dir, auth) = (review.dir.clone(), pr.auth.clone());
        pr.base = base;
        pr.hunk = None;
        pr.refresh_marks();
        ctx.spawn(
            async move { git::git(&dir, &["checkout", "--quiet", "--detach", &rev], &auth).await },
            move |me, result, ctx| {
                if let Err(err) = result {
                    me.pr_toast(format!("{err:#}"), ctx);
                }
                let mode = DiffMode::OtherBranch(from);
                let preferred_session = me.preferred_review_session(ctx);
                let same = me
                    .diff_state_model
                    .read(ctx, |model, ctx| model.diff_mode(ctx))
                    == mode;
                me.diff_state_model.update(ctx, |model, ctx| {
                    if same {
                        model.load_diffs_for_current_repo(false, true, preferred_session, ctx);
                    } else {
                        model.set_diff_mode(mode, false, true, preferred_session, ctx);
                    }
                });
            },
        );
        ctx.notify();
    }

    /// Reading order for the loaded files in a PR review; the since-your-read view keeps only the
    /// files whose blobs changed since the read, each against the blob read.
    pub(super) fn pr_sort(&self, files: &mut Vec<FileState>) {
        let Some(pr) = self.pr.as_ref() else {
            return;
        };
        let Some(review) = pr.review.as_ref() else {
            return;
        };
        if pr.base == Base::Since {
            files.retain(|file| review.changed_since.contains(&file.file_diff.file_path));
        }
        let rank: HashMap<&str, usize> = reading_order(&review.files)
            .into_iter()
            .enumerate()
            .map(|(index, file)| (file.path.as_str(), index))
            .collect();
        files.sort_by_key(|file| {
            rank.get(file.file_diff.file_path.as_str())
                .copied()
                .unwrap_or(usize::MAX)
        });
    }

    /// Lands a pending jump once the diffs are in.
    pub(super) fn pr_after_load(&mut self, ctx: &mut ViewContext<Self>) {
        let Some((path, line)) = self.pr.as_mut().and_then(|pr| pr.pending.take()) else {
            return;
        };
        let Some(index) = self.pr_index_of(&path) else {
            return;
        };
        self.handle_action(&CodeReviewAction::FileSelected(index), ctx);
        if let Some(line) = line {
            let line = line.saturating_sub(1) as usize;
            let location = EditorLineLocation::Current {
                line_number: LineCount::from(line),
                line_range: LineCount::from(line)..LineCount::from(line + 1),
            };
            self.scroll_to_line(index, &location, 0., ctx);
        }
    }

    /// Records which change of the file at the top of the viewport has reached the top.
    pub(super) fn pr_track_top_change(
        &mut self,
        offset: ScrollOffset,
        ctx: &mut ViewContext<Self>,
    ) {
        if cfg!(target_family = "wasm") || self.pr.is_none() {
            return;
        }
        let index = offset.list_item_index();
        let top = offset.offset_from_start().as_f32();
        let CodeReviewViewState::Loaded(state) = self.state() else {
            return;
        };
        let Some((path, file)) = state.file_states.get_index(index) else {
            return;
        };
        let Some(editor_state) = file.editor_state.as_ref() else {
            return;
        };
        let editor = editor_state.editor.as_ref(ctx).editor();
        let reached = file
            .file_diff
            .hunks
            .iter()
            .filter(|hunk| {
                let line = LineCount::from(hunk.new_start_line.max(1) - 1);
                let location = EditorLineLocation::Current {
                    line_number: line,
                    line_range: line..LineCount::from(hunk.new_start_line.max(1)),
                };
                let (start, _) = editor.read(ctx, |view, ctx| {
                    view.line_location_to_offsets(&location, ctx)
                });
                self.get_match_character_bounds(index, start, start + CharOffset::from(1), ctx)
                    .is_some_and(|(y, _)| y.as_f32() <= top + 1.)
            })
            .count();
        let top_change = Some((path.clone(), reached.max(1)));
        if let Some(pr) = self.pr.as_mut()
            && pr.top_change != top_change
        {
            pr.top_change = top_change;
            ctx.notify();
        }
    }

    fn pr_index_of(&self, path: &str) -> Option<usize> {
        let CodeReviewViewState::Loaded(state) = self.state() else {
            return None;
        };
        state.file_states.get_index_of(path)
    }

    /// The file at the top of the diff list.
    fn pr_current(&self) -> Option<(usize, String)> {
        let CodeReviewViewState::Loaded(state) = self.state() else {
            return None;
        };
        let index = self.viewported_list_state.get_scroll_index();
        state
            .file_states
            .get_index(index)
            .map(|(path, _)| (index, path.clone()))
    }

    pub(super) fn pr_keymap_context(&self, context: &mut warpui::keymap::Context, typing: bool) {
        if self.pr.is_none() {
            return;
        }
        context.set.insert("PrReview");
        if !typing {
            context.set.insert("PrReviewKeys");
        }
    }

    pub(super) fn handle_pr_action(&mut self, action: &PrAction, ctx: &mut ViewContext<Self>) {
        match action {
            PrAction::Tab(tab) => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.tab = *tab;
                }
                self.file_sidebar_expanded = true;
            }
            PrAction::Move(forward) => {
                let index = self.pr_current().map_or(0, |(index, _)| index);
                let len = match self.state() {
                    CodeReviewViewState::Loaded(state) => state.file_states.len(),
                    _ => 0,
                };
                let next = if *forward {
                    (index + 1 < len).then_some(index + 1)
                } else {
                    index.checked_sub(1)
                };
                if let Some(next) = next {
                    self.handle_action(&CodeReviewAction::FileSelected(next), ctx);
                }
            }
            PrAction::NextHunk => self.pr_next_hunk(ctx),
            PrAction::MarkRead => {
                if let Some((_, path)) = self.pr_current() {
                    self.pr_mark(&path, true, ctx);
                }
            }
            PrAction::MarkFile(path) => self.pr_mark(path, false, ctx),
            PrAction::SkipNoise => self.pr_skip_noise(ctx),
            PrAction::ToggleDescription => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.description_open = !pr.description_open;
                }
            }
            PrAction::Sync => {
                self.pr_toast("syncing…".to_string(), ctx);
                self.pr_open(true, ctx);
            }
            PrAction::ShowSince => self.pr_set_base(Base::Since, ctx),
            PrAction::ToggleSince(path) => {
                let Some(pr) = self.pr.as_mut() else {
                    return;
                };
                let base = if pr.base == Base::Since {
                    Base::Pr
                } else {
                    Base::Since
                };
                pr.pending = Some((path.clone(), None));
                self.pr_set_base(base, ctx);
            }
            PrAction::BackToPr => self.pr_set_base(Base::Pr, ctx),
            PrAction::ToggleCommit(sha) => {
                if let Some(pr) = self.pr.as_mut()
                    && !pr.open_commits.remove(sha)
                {
                    pr.open_commits.insert(sha.clone());
                }
            }
            PrAction::OpenCommitFile { sha, path } => {
                let base = Base::Commit {
                    sha: sha.clone(),
                    path: path.clone(),
                };
                if self.pr.as_ref().is_some_and(|pr| pr.base == base) {
                    if let Some(index) = self.pr_index_of(path) {
                        self.handle_action(&CodeReviewAction::FileSelected(index), ctx);
                    }
                } else {
                    self.pr_set_base(base, ctx);
                }
            }
            PrAction::MarkCommit(sha) => self.pr_mark_commit(sha, ctx),
            PrAction::ToggleDoubt(id) => {
                if let Some(pr) = self.pr.as_mut() {
                    if !pr.open_doubts.remove(id) {
                        pr.open_doubts.insert(id.clone());
                    }
                    if let Some(doubt) = pr.doubts.iter_mut().find(|d| &d.id == id)
                        && !doubt.answer.is_empty()
                        && !doubt.seen
                    {
                        doubt.seen = true;
                        let doubt = doubt.clone();
                        pr.save_doubt(&doubt);
                    }
                }
            }
            PrAction::Resolve(id) => {
                if let Some(pr) = self.pr.as_mut()
                    && let Some(doubt) = pr.doubts.iter_mut().find(|d| &d.id == id)
                {
                    doubt.resolved = !doubt.resolved;
                    let doubt = doubt.clone();
                    pr.save_doubt(&doubt);
                    pr.put_entry(Entry::ask(&doubt));
                }
            }
            PrAction::Jump(id) => self.pr_jump_to_doubt(id, ctx),
            PrAction::JumpTo { path, line } => self.pr_jump(path.clone(), *line, ctx),
            PrAction::Thread(asks) => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.thread.asks = *asks;
                    let seen: Vec<Doubt> = pr
                        .doubts
                        .iter_mut()
                        .filter(|d| !d.answer.is_empty() && !d.seen)
                        .map(|d| {
                            d.seen = true;
                            d.clone()
                        })
                        .collect();
                    for doubt in &seen {
                        pr.save_doubt(doubt);
                    }
                }
                self.comment_list_view
                    .update(ctx, |list, ctx| list.expand(ctx));
            }
            PrAction::ThreadAsks => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.thread.asks = !pr.thread.asks;
                }
            }
            PrAction::ThreadCommit(sha) => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.thread.commit = sha.clone();
                    pr.thread.picking_commit = false;
                }
            }
            PrAction::PickThreadCommit => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.thread.picking_commit = !pr.thread.picking_commit;
                }
            }
            PrAction::ToggleNote(id) => {
                if let Some(pr) = self.pr.as_mut()
                    && !pr.thread.selected.remove(id)
                {
                    pr.thread.selected.insert(id.clone());
                }
            }
            PrAction::PickSendSession => {
                let live = live_sessions(ctx);
                if let Some(pr) = self.pr.as_mut() {
                    pr.thread.send_sessions = match pr.thread.send_sessions.take() {
                        Some(_) => None,
                        None => {
                            let checkout = pr.pr.checkout_dir().unwrap_or_default();
                            let mut sessions =
                                doubts::sessions(live, Vec::new(), &checkout, &pr.pr);
                            sessions.retain(|session| session.terminal.is_some());
                            sessions.sort_by_key(|session| {
                                session.relation != doubts::Relation::ThisPr
                            });
                            Some(sessions)
                        }
                    };
                }
            }
            PrAction::SendNotes(index) => self.pr_send_notes(*index, ctx),
            PrAction::NewNote => self.pr_toggle_composer(ctx),
            PrAction::Escape => {
                if let CodeReviewViewState::Loaded(state) = self.state() {
                    for file in state.file_states.values() {
                        if let Some(editor) = &file.editor_state {
                            editor.editor().update(ctx, |local, ctx| {
                                local
                                    .editor()
                                    .update(ctx, |editor, ctx| editor.clear_selection(ctx))
                            });
                        }
                    }
                }
            }
        }
        if let PrAction::ToggleDoubt(id) | PrAction::Resolve(id) | PrAction::Jump(id) = action
            && let Some(doubt) = self
                .pr
                .as_ref()
                .and_then(|pr| pr.doubts.iter().find(|d| &d.id == id))
        {
            self.pr_relayout(&doubt.path);
        }
        self.pr_thread_changed(ctx);
        ctx.notify();
    }

    /// Doubt cards live inside the diff list, whose rows cache their heights.
    fn pr_relayout(&self, path: &str) {
        if let Some(index) = self.pr_index_of(path) {
            self.viewported_list_state
                .invalidate_height_for_index(index);
        }
    }

    /// Scrolls to the next change: the next hunk in the file on top, or the first of the next file.
    fn pr_next_hunk(&mut self, ctx: &mut ViewContext<Self>) {
        let CodeReviewViewState::Loaded(state) = self.state() else {
            return;
        };
        let top = self.viewported_list_state.get_scroll_index();
        let last = self.pr.as_ref().and_then(|pr| pr.hunk);
        let (mut file, mut hunk) = match last {
            Some((file, hunk)) if file == top => (file, hunk + 1),
            _ => (top, 0),
        };
        let found = loop {
            let Some((_, state)) = state.file_states.get_index(file) else {
                break None;
            };
            if let Some(found) = state.file_diff.hunks.get(hunk) {
                break Some((file, hunk, found.new_start_line.max(1)));
            }
            file += 1;
            hunk = 0;
        };
        let Some((file, hunk, line)) = found else {
            return;
        };
        if let Some(pr) = self.pr.as_mut() {
            pr.hunk = Some((file, hunk));
        }
        let location = EditorLineLocation::Current {
            line_number: LineCount::from(line - 1),
            line_range: LineCount::from(line - 1)..LineCount::from(line),
        };
        self.scroll_to_line(file, &location, 0., ctx);
    }

    fn pr_save_verdicts(&mut self, target: impl Fn(&Chunk) -> bool, verdict: Verdict) -> usize {
        let Some(pr) = self.pr.as_mut() else {
            return 0;
        };
        let Some(review) = pr.review.as_mut() else {
            return 0;
        };
        let count = review.set_verdict(&target, verdict);
        if let Some(store) = &pr.store
            && let Err(err) = store.save_verdicts(review, &target)
        {
            log::warn!("Failed to save a review verdict: {err:#}");
        }
        pr.refresh_marks();
        count
    }

    /// Marks `path` read, or unread when it already is; `advance` then goes to the next unread.
    fn pr_mark(&mut self, path: &str, advance: bool, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_ref() else {
            return;
        };
        let verdict = if pr.is_read(path) {
            Verdict::None
        } else {
            Verdict::Understood
        };
        let commit = match &pr.base {
            Base::Commit { sha, .. } => Some(sha.clone()),
            Base::Pr | Base::Since => None,
        };
        let count = self.pr_save_verdicts(
            |chunk| chunk.path == path && commit.as_ref().is_none_or(|sha| &chunk.sha == sha),
            verdict,
        );
        if let Some(pr) = &self.pr {
            log_event(
                "verdict",
                &pr.pr,
                serde_json::json!({
                    "verdict": verdict.as_str(),
                    "target": if commit.is_some() { "chunk" } else { "file" },
                    "count": count,
                    "path": path,
                }),
            );
        }
        if !advance || verdict == Verdict::None {
            return;
        }
        let CodeReviewViewState::Loaded(state) = self.state() else {
            return;
        };
        let Some(pr) = self.pr.as_ref() else {
            return;
        };
        let paths: Vec<&String> = state.file_states.keys().collect();
        let from = paths.iter().position(|p| *p == path).unwrap_or(0);
        let next = paths[from + 1..]
            .iter()
            .chain(&paths[..from])
            .position(|p| !pr.is_read(p))
            .map(|offset| (from + 1 + offset) % paths.len());
        if let Some(next) = next {
            self.handle_action(&CodeReviewAction::FileSelected(next), ctx);
        }
    }

    fn pr_skip_noise(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(review) = self.pr.as_ref().and_then(|pr| pr.review.as_ref()) else {
            return;
        };
        let paths: HashSet<String> = review
            .files
            .iter()
            .filter(|file| is_noise(file) && !review.is_read(&file.path))
            .map(|file| file.path.clone())
            .collect();
        if paths.is_empty() {
            return;
        }
        let count = self.pr_save_verdicts(|chunk| paths.contains(&chunk.path), Verdict::Understood);
        if let Some(pr) = &self.pr {
            log_event(
                "verdict",
                &pr.pr,
                serde_json::json!({ "verdict": "understood", "target": "files", "count": count }),
            );
        }
        ctx.notify();
    }

    fn pr_mark_commit(&mut self, sha: &str, ctx: &mut ViewContext<Self>) {
        let Some(review) = self.pr.as_ref().and_then(|pr| pr.review.as_ref()) else {
            return;
        };
        let all_read = review
            .chunks
            .iter()
            .filter(|chunk| chunk.sha == sha)
            .all(|chunk| chunk.verdict != Verdict::None);
        let verdict = if all_read {
            Verdict::None
        } else {
            Verdict::Understood
        };
        let count = self.pr_save_verdicts(|chunk| chunk.sha == sha, verdict);
        if let Some(pr) = &self.pr {
            log_event(
                "verdict",
                &pr.pr,
                serde_json::json!({ "verdict": verdict.as_str(), "target": "commit", "count": count }),
            );
        }
        ctx.notify();
    }

    /// Files a comment saved from a box: a note, an ask to the picked session, or one more
    /// comment for the Instruct batch, which then goes out.
    pub(super) fn pr_save_entry(
        &mut self,
        comment: AttachedReviewComment,
        comment_editor: EntityId,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(pr) = self.pr.as_ref() else {
            return;
        };
        let target = pr.entry.as_ref(ctx);
        let line = comment
            .target
            .line_number()
            .map_or(1, |line| line.as_u32() + 1);
        let (pick, range) = if target.owner() == Some(comment_editor) {
            (target.pick().clone(), target.range())
        } else {
            (Pick::Nobody, (line, line))
        };
        pr.entry.update(ctx, |target, ctx| target.detach(ctx));
        let path = self
            .repo_path()
            .and_then(|repo| repo.to_local_path())
            .zip(
                comment
                    .target
                    .absolute_file_path()
                    .and_then(|file| file.to_local_path()),
            )
            .and_then(|(repo, file)| {
                file.strip_prefix(repo)
                    .ok()
                    .map(|path| path.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        let rev = self.pr_rev();
        match pick {
            Pick::Session {
                terminal,
                session_id,
                title,
            } => {
                let mut doubt = Doubt::new(
                    path,
                    range,
                    comment.content.trim().to_string(),
                    String::new(),
                    rev,
                );
                doubt.title = title;
                doubt.session_id = session_id;
                self.pr_ask(doubt, terminal, ctx);
            }
            Pick::Nobody | Pick::All => {
                let all = pick == Pick::All;
                let entry = Entry::by_user(
                    comment.id.to_string(),
                    path,
                    range,
                    rev,
                    comment.content.clone(),
                    if all { ALL.to_string() } else { String::new() },
                );
                if let Some(pr) = self.pr.as_mut() {
                    pr.put_entry(entry);
                }
                self.update_review_comment(comment, ctx);
                if all {
                    self.handle_submit_review_with_comments(ctx);
                }
            }
        }
        self.pr_thread_changed(ctx);
    }

    /// The revision the panel shows: the head, or the commit opened on its own.
    fn pr_rev(&self) -> String {
        let Some(pr) = self.pr.as_ref() else {
            return String::new();
        };
        match (&pr.base, &pr.review) {
            (Base::Commit { sha, .. }, _) => sha.clone(),
            (Base::Pr | Base::Since, Some(review)) => review.head_sha.clone(),
            (Base::Pr | Base::Since, None) => String::new(),
        }
    }

    pub(super) fn pr_forget_entry(&mut self, id: CommentId, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        let id = id.to_string();
        pr.entries.retain(|entry| entry.entry_id != id);
        if let Some(store) = &pr.store
            && let Err(err) = store.delete_entry(&pr.pr, &id)
        {
            log::warn!("Failed to delete entry {id}: {err:#}");
        }
        self.pr_thread_changed(ctx);
    }

    fn pr_toggle_composer(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        if pr.composer.take().is_some() {
            return;
        }
        let composer = ctx.add_typed_action_view(|ctx| {
            let appearance = Appearance::as_ref(ctx);
            let mut editor = EditorView::new(
                EditorOptions {
                    text: TextOptions::ui_text(Some(appearance.ui_font_size()), appearance),
                    ..Default::default()
                },
                ctx,
            );
            editor.set_placeholder_text("@path/to/file.ts:55 what to ask about it", ctx);
            editor
        });
        ctx.subscribe_to_view(&composer, |me, composer, event, ctx| match event {
            EditorEvent::Enter => {
                let text = composer.as_ref(ctx).buffer_text(ctx);
                me.pr_save_composed(&text, ctx);
            }
            EditorEvent::Escape => {
                if let Some(pr) = me.pr.as_mut() {
                    pr.composer = None;
                }
                me.pr_thread_changed(ctx);
                ctx.notify();
            }
            _ => {}
        });
        ctx.focus(&composer);
        pr.composer = Some(composer);
    }

    /// Files a typed note as an unsent note on the place its `@path:line` names.
    fn pr_save_composed(&mut self, text: &str, ctx: &mut ViewContext<Self>) {
        let Some((path, range, body)) = parse_reference(text) else {
            self.pr_toast(
                "start with @path:line, like @src/app.ts:55".to_string(),
                ctx,
            );
            return;
        };
        let rev = self.pr_rev();
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        pr.put_entry(Entry::by_user(
            CommentId::new().to_string(),
            path,
            range,
            rev,
            body,
            String::new(),
        ));
        pr.composer = None;
        self.pr_thread_changed(ctx);
        ctx.notify();
    }

    /// Turns the picked notes, or every unsent note when none is picked, into asks to one session.
    /// Each becomes an ask card in its place, which shows where it went and collects the answer.
    fn pr_send_notes(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let rev = self.pr_rev();
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        let sessions = pr.thread.send_sessions.take().unwrap_or_default();
        let selected = std::mem::take(&mut pr.thread.selected);
        let Some(session) = sessions.into_iter().nth(index) else {
            return;
        };
        let Some(terminal) = session.terminal else {
            return;
        };
        let notes: Vec<Entry> = pr
            .entries
            .iter()
            .filter(|entry| is_unsent_note(entry))
            .filter(|entry| selected.is_empty() || selected.contains(&entry.entry_id))
            .cloned()
            .collect();
        for note in notes {
            let range = (note.line_start.max(1) as u32, note.line_end.max(1) as u32);
            let mut doubt = Doubt::new(
                note.path.clone(),
                range,
                note.body.trim().to_string(),
                String::new(),
                rev.clone(),
            );
            doubt.title = session.title.clone();
            doubt.session_id = (!session.id.is_empty()).then(|| session.id.clone());
            // A note's id is the id of the review comment it was saved from.
            if let Ok(id) = uuid::Uuid::parse_str(&note.entry_id) {
                self.delete_comment_by_id(CommentId::from_uuid(id), ctx);
            }
            self.pr_ask(doubt, terminal, ctx);
        }
    }

    /// The conversation list renders from this view's state: brings its rows up to date, keeping
    /// the scroll position when cards were only appended.
    fn pr_thread_changed(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_ref() else {
            return;
        };
        let keys = pr.thread_items();
        let list = if keys.starts_with(&pr.thread_keys) {
            None
        } else {
            Some(self.pr_thread_list(ctx))
        };
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        match list {
            Some(list) => {
                pr.thread_list = list;
                for _ in &keys {
                    pr.thread_list.add_item();
                }
            }
            None => {
                for row in 0..pr.thread_keys.len() {
                    pr.thread_list.invalidate_height_for_index(row);
                }
                for _ in pr.thread_keys.len()..keys.len() {
                    pr.thread_list.add_item();
                }
            }
        }
        pr.thread_keys = keys;
        let index = pr.thread_list.get_scroll_index();
        self.pr_mount_answers(index, ctx);
        self.comment_list_view.update(ctx, |_, ctx| ctx.notify());
    }

    /// Records an ask and hands it to its session as soon as the session is at its prompt.
    fn pr_ask(&mut self, mut doubt: Doubt, terminal: EntityId, ctx: &mut ViewContext<Self>) {
        doubt.snippet = self
            .repo_path()
            .and_then(|repo| repo.to_local_path())
            .and_then(|repo| std::fs::read_to_string(repo.join(&doubt.path)).ok())
            .map(|text| lines_of(&text, doubt.line_start as u32, doubt.line_end as u32))
            .unwrap_or_default();
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        ctx.dispatch_typed_action_deferred(WorkspaceAction::FocusTerminalViewInWorkspace {
            terminal_view_id: terminal,
        });
        log_event(
            "doubt",
            &pr.pr,
            serde_json::json!({
                "path": doubt.path,
                "lines": { "start": doubt.line_start, "end": doubt.line_end },
            }),
        );
        pr.save_doubt(&doubt);
        pr.put_entry(Entry::ask(&doubt));
        pr.outbox.push(Outgoing {
            doubt: doubt.id.clone(),
            terminal,
            text: format!("{PASTE_START}{}{PASTE_END}", doubt.message(&pr.pr)),
        });
        let (id, path) = (doubt.id.clone(), doubt.path.clone());
        pr.open_doubts.insert(id.clone());
        pr.doubts.push(doubt);
        self.update_editor_comment_markers(ctx);
        self.pr_drain(ctx);
        self.pr_relayout(&path);
        let queued = self.pr.as_ref().is_some_and(|pr| pr.queued(&id));
        let toast = if queued {
            "waiting on you: the question goes in once the session is at its prompt"
        } else {
            "sent"
        };
        self.pr_toast(toast.to_string(), ctx);
    }

    /// Hands each waiting doubt to its session once that session is at its prompt.
    fn pr_drain(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        if pr.outbox.is_empty() {
            return;
        }
        let live = live_sessions(ctx);
        let mut index = 0;
        while index < pr.outbox.len() {
            let id = pr.outbox[index].terminal;
            let ready = live
                .iter()
                .find(|l| l.terminal == id && l.idle)
                .filter(|_| !pr.pasted.contains(&id))
                .map(|session| (session.window, session.session_id.clone()));
            let Some((window, session_id)) = ready else {
                index += 1;
                continue;
            };
            let text = pr.outbox[index].text.clone();
            let written = ctx
                .view_with_id::<TerminalView>(window, id)
                .is_some_and(|view| {
                    view.update(ctx, |view, ctx| view.try_send_text_to_cli_agent(text, ctx))
                });
            if !written {
                index += 1;
                continue;
            }
            pr.pasted.insert(id);
            let out = pr.outbox.remove(index);
            if let Some(doubt) = pr.doubts.iter_mut().find(|d| d.id == out.doubt) {
                doubt.session_id = session_id.or(doubt.session_id.take());
                let doubt = doubt.clone();
                pr.save_doubt(&doubt);
                pr.put_entry(Entry::ask(&doubt));
            }
        }
        self.pr_thread_changed(ctx);
        ctx.notify();
    }

    fn on_agent_event(&mut self, event: &CLIAgentSessionsModelEvent, ctx: &mut ViewContext<Self>) {
        match event {
            CLIAgentSessionsModelEvent::StatusChanged {
                terminal_view_id,
                status,
                is_prompt_submit,
                session_context,
                ..
            } => {
                if *is_prompt_submit && let Some(pr) = self.pr.as_mut() {
                    pr.pasted.remove(terminal_view_id);
                }
                if *status == CLIAgentSessionStatus::Success {
                    self.pr_take_answers(session_context, ctx);
                }
            }
            CLIAgentSessionsModelEvent::Ended {
                terminal_view_id, ..
            } => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.pasted.remove(terminal_view_id);
                }
            }
            CLIAgentSessionsModelEvent::Started { .. }
            | CLIAgentSessionsModelEvent::SessionUpdated { .. } => {}
        }
        self.pr_drain(ctx);
    }

    /// At the end of a turn, reads the session's transcript for the turns that carry a pending
    /// doubt's marker and keeps what the assistant said in them.
    fn pr_take_answers(&mut self, context: &CLIAgentSessionContext, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_ref() else {
            return;
        };
        let Some(path) = context.transcript_path.clone() else {
            return;
        };
        let pending: Vec<(String, String)> = pr
            .doubts
            .iter()
            .filter(|d| !d.done && !pr.queued(&d.id))
            .map(|d| (d.id.clone(), d.marker.clone()))
            .collect();
        if pending.is_empty() {
            return;
        }
        let response = context.response.clone().unwrap_or_default();
        let session_id = context.session_id.clone();
        ctx.spawn(
            async move { std::fs::read_to_string(path).unwrap_or_default() },
            move |me, transcript, ctx| {
                let Some(pr) = me.pr.as_mut() else {
                    return;
                };
                let mut answered = Vec::new();
                for (id, marker) in pending {
                    let Some((answer, _)) = doubts::answer_to(&transcript, &marker) else {
                        continue;
                    };
                    let Some(doubt) = pr.doubts.iter_mut().find(|d| d.id == id) else {
                        continue;
                    };
                    doubt.answer = if answer.is_empty() {
                        response.clone()
                    } else {
                        answer
                    };
                    doubt.done = true;
                    doubt.session_id = session_id.clone().or(doubt.session_id.take());
                    let doubt = doubt.clone();
                    pr.answers.remove(&doubt.id);
                    pr.thread_answers.remove(&doubt.id);
                    log_event(
                        "answer",
                        &pr.pr,
                        serde_json::json!({ "doubt": doubt.id, "path": doubt.path }),
                    );
                    pr.save_doubt(&doubt);
                    pr.put_entry(Entry::answer(&doubt));
                    answered.push(doubt.path);
                }
                for path in &answered {
                    me.pr_relayout(path);
                }
                me.pr_thread_changed(ctx);
                ctx.notify();
            },
        );
    }

    /// The Markdown views that answers render in: for the open cards in the diff, and for the
    /// conversation cards near `thread_index`.
    fn pr_mount_answers(&mut self, thread_index: usize, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_ref() else {
            return;
        };
        let start = thread_index.saturating_sub(ANSWERS_BEHIND);
        let near = pr.thread_keys.iter().enumerate().skip(start);
        let thread = near
            .take(ANSWERS_BEHIND + ANSWERS_AHEAD)
            .filter_map(|(row, key)| match *key {
                ThreadKey::Ask(index) => Some((Some(row), pr.doubts.get(index)?)),
                ThreadKey::Note(_) => None,
            })
            .filter(|(_, d)| !pr.thread_answers.contains_key(&d.id));
        let inline = pr
            .doubts
            .iter()
            .filter(|d| pr.open_doubts.contains(&d.id) && !pr.answers.contains_key(&d.id))
            .map(|d| (None, d));
        let missing: Vec<(Option<usize>, String, String)> = thread
            .chain(inline)
            .filter(|(_, d)| !d.answer.is_empty())
            .map(|(row, d)| (row, d.id.clone(), d.answer.clone()))
            .collect();
        for (row, id, answer) in missing {
            let editor = create_readonly_comment_markdown_editor(&answer, true, None, ctx);
            let Some(pr) = self.pr.as_mut() else {
                return;
            };
            match row {
                Some(row) => {
                    pr.thread_answers.insert(id, editor);
                    pr.thread_list.invalidate_height_for_index(row);
                }
                None => {
                    pr.answers.insert(id, editor);
                }
            }
        }
    }

    fn pr_thread_list(&self, ctx: &mut ViewContext<Self>) -> ListState<()> {
        let handle = self.handle.clone();
        let (list, scrolled) = ListState::new_with_scroll_preservation(
            move |index, _, app| match handle.upgrade(app) {
                Some(view) => view.as_ref(app).render_pr_thread_item(index, app),
                None => Empty::new().finish(),
            },
            |_, _, _| None,
        );
        ctx.spawn_stream_local(
            scrolled,
            |me, offset, ctx| {
                me.pr_mount_answers(offset.list_item_index(), ctx);
                me.comment_list_view.update(ctx, |_, ctx| ctx.notify());
            },
            |_, _| {},
        );
        list
    }

    fn pr_jump_to_doubt(&mut self, id: &str, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        let Some(doubt) = pr.doubts.iter_mut().find(|d| d.id == id) else {
            return;
        };
        doubt.seen |= !doubt.answer.is_empty();
        let doubt = doubt.clone();
        pr.save_doubt(&doubt);
        pr.open_doubts.insert(doubt.id.clone());
        self.pr_jump(doubt.path, doubt.line_start as u32, ctx);
    }

    /// Shows `line` of `path` in the whole PR's diff.
    fn pr_jump(&mut self, path: String, line: u32, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        pr.pending = Some((path, Some(line)));
        let in_commit = matches!(pr.base, Base::Commit { .. });
        if in_commit {
            self.pr_set_base(Base::Pr, ctx);
        } else {
            self.pr_after_load(ctx);
        }
    }

    /// Shown instead of the diffs while the review opens, or when it could not.
    pub(super) fn render_pr_placeholder(
        &self,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        let pr = self.pr.as_ref()?;
        if pr.review.is_some() {
            return None;
        }
        Some(match &pr.error {
            Some(err) => self.render_error_state(err, appearance),
            None => Self::render_loading_state(appearance),
        })
    }

    pub(super) fn render_pr_header(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let pr = self.pr.as_ref()?;
        let review = pr.review.as_ref()?;
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();

        let title = Text::new(
            format!("#{} {}", review.pr.number, review.title),
            appearance.ui_font_family(),
            size + 1.,
        )
        .with_style(Properties::default().weight(Weight::Semibold))
        .with_color(fg)
        .soft_wrap(false)
        .with_clip(ClipConfig::end())
        .finish();
        let sub = text(
            format!(
                "{}/{} · {} · {} ← {}",
                review.pr.owner,
                review.pr.repo,
                review.author,
                review.base_ref,
                short(&review.head_sha)
            ),
            SMALL + 1.,
            muted,
            appearance,
        );
        let left = Flex::column()
            .with_child(title)
            .with_child(Container::new(sub).with_margin_top(2.).finish())
            .finish();

        let total = review.files.len();
        let read = review.read_files.len();
        let filled = if total == 0 {
            0.
        } else {
            METER_WIDTH * read as f32 / total as f32
        };
        let bar = |width: f32, fill: warp_core::ui::theme::Fill| {
            ConstrainedBox::new(Rect::new().with_background(fill).finish())
                .with_width(width)
                .with_height(4.)
                .finish()
        };
        let meter = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(bar(filled, theme.accent()))
            .with_child(bar(METER_WIDTH - filled, theme.surface_3()))
            .with_child(
                Container::new(text(
                    format!("{read} of {total} read"),
                    size,
                    fg,
                    appearance,
                ))
                .with_margin_left(8.)
                .finish(),
            )
            .finish();

        let mut right = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.)
            .with_child(Container::new(meter).with_margin_right(6.).finish());
        if pr.description.is_some() {
            right.add_child(pr.pill(
                &["description"],
                text("Description", size, fg, appearance),
                PrAction::ToggleDescription,
                appearance,
            ));
        }
        let sync = if pr.syncing { "Syncing…" } else { "Sync" };
        right.add_child(pr.pill(
            &["sync"],
            text(sync, size, fg, appearance),
            PrAction::Sync,
            appearance,
        ));
        let changed = review.changed_since.len();
        if changed > 0 && review.prev_head_sha.is_some() {
            right.add_child(pr.pill(
                &["since"],
                text(
                    format!("{changed} changed"),
                    size,
                    theme.ui_warning_color(),
                    appearance,
                ),
                PrAction::ShowSince,
                appearance,
            ));
        }
        let unseen = pr.unseen();
        let agent = if unseen > 0 {
            format!("Agent · {unseen} new")
        } else {
            "Agent".to_string()
        };
        right.add_child(pr.pill(
            &["agent"],
            text(agent, size, fg, appearance),
            PrAction::Thread(true),
            appearance,
        ));
        right.add_child(
            ConstrainedBox::new(ChildView::new(&self.file_nav_button).finish())
                .with_height(warp_core::ui::icons::ICON_DIMENSIONS)
                .with_width(warp_core::ui::icons::ICON_DIMENSIONS)
                .finish(),
        );

        let header = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Shrinkable::new(1., Clipped::new(left).finish()).finish())
            .with_child(right.finish())
            .finish();
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Container::new(header).with_margin_bottom(8.).finish());
        if let Some(banner) = self.render_pr_banner(pr, review, appearance) {
            column.add_child(banner);
        }
        if pr.description_open
            && let Some(description) = &pr.description
        {
            column.add_child(
                Container::new(
                    ConstrainedBox::new(ChildView::new(description).finish())
                        .with_max_height(280.)
                        .finish(),
                )
                .with_uniform_padding(8.)
                .with_margin_bottom(8.)
                .with_border(Border::all(1.).with_border_fill(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)))
                .finish(),
            );
        }
        Some(
            Container::new(column.finish())
                .with_margin_top(super::CONTENT_TOP_MARGIN)
                .finish(),
        )
    }

    fn render_pr_banner(
        &self,
        pr: &PrReview,
        review: &Review,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let (label, extra) = match &pr.base {
            Base::Pr => return None,
            Base::Since => (
                format!(
                    "Changes since your read: {} → {}",
                    review.prev_head_sha.as_deref().map_or("", short),
                    short(&review.head_sha)
                ),
                None,
            ),
            Base::Commit { sha, .. } => {
                let subject = review
                    .commits
                    .iter()
                    .find(|commit| &commit.sha == sha)
                    .map_or("", |commit| commit.subject.as_str());
                (
                    format!("Commit {} {subject}", short(sha)),
                    Some(pr.pill(
                        &["banner-mark-commit"],
                        text("Mark commit read", size, fg, appearance),
                        PrAction::MarkCommit(sha.clone()),
                        appearance,
                    )),
                )
            }
        };
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.)
            .with_child(Expanded::new(1., text(label, size, fg, appearance)).finish());
        if let Some(extra) = extra {
            row.add_child(extra);
        }
        row.add_child(pr.pill(
            &["banner-back"],
            text("Back to the PR", size, fg, appearance),
            PrAction::BackToPr,
            appearance,
        ));
        Some(
            Container::new(row.finish())
                .with_horizontal_padding(8.)
                .with_vertical_padding(6.)
                .with_margin_bottom(8.)
                .with_background(theme.surface_1())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
                .finish(),
        )
    }

    /// The sidebar's dim state and tags for a changed file.
    pub(super) fn pr_file_marks(&self, path: &str) -> Option<(bool, &[&'static str])> {
        let pr = self.pr.as_ref()?;
        let tags = pr.marks.tags.get(path).map_or(&[][..], Vec::as_slice);
        Some((pr.is_read(path), tags))
    }

    /// The tabs over the sidebar, and the Commits or Doubts list in place of the files.
    pub(super) fn render_pr_sidebar(
        &self,
        files: Box<dyn Element>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let Some((pr, review)) = self
            .pr
            .as_ref()
            .and_then(|pr| Some((pr, pr.review.as_ref()?)))
        else {
            return files;
        };
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let open = pr.doubts.iter().filter(|d| !d.resolved).count();
        let mut tabs = Flex::row().with_spacing(4.);
        for (tab, label, action) in [
            (
                Some(PrTab::Files),
                format!("Files {}", review.files.len()),
                PrAction::Tab(PrTab::Files),
            ),
            (
                Some(PrTab::Commits),
                format!("Commits {}", review.commits.len()),
                PrAction::Tab(PrTab::Commits),
            ),
            (None, format!("Doubts {open}"), PrAction::Thread(true)),
        ] {
            let color = if tab == Some(pr.tab) { fg } else { muted };
            tabs.add_child(pr.row(
                &["tab", &label],
                text(label.clone(), size, color, appearance),
                action,
                appearance,
            ));
        }
        let mut column = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(tabs.finish())
                    .with_margin_bottom(6.)
                    .finish(),
            );
        match pr.tab {
            PrTab::Files => {
                let noise = pr.marks.noise_left;
                let mut counts = Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        Expanded::new(
                            1.,
                            text(
                                format!(
                                    "{} of {} read",
                                    review.read_files.len(),
                                    review.files.len()
                                ),
                                SMALL + 1.,
                                muted,
                                appearance,
                            ),
                        )
                        .finish(),
                    );
                if noise > 0 {
                    counts.add_child(pr.pill(
                        &["skip-noise"],
                        text(format!("Skip noise {noise}"), SMALL + 1., fg, appearance),
                        PrAction::SkipNoise,
                        appearance,
                    ));
                }
                column.add_child(
                    Container::new(counts.finish())
                        .with_horizontal_padding(8.)
                        .with_margin_bottom(4.)
                        .finish(),
                );
                column.add_child(Expanded::new(1., files).finish());
            }
            PrTab::Commits => {
                let commits = NewScrollable::vertical(
                    SingleAxisConfig::Clipped {
                        handle: self.ui_state_handles.sidebar_scroll_state.clone(),
                        child: self.render_pr_commits(pr, review, appearance),
                    },
                    theme.nonactive_ui_detail().into(),
                    theme.active_ui_detail().into(),
                    warpui::elements::Fill::None,
                )
                .with_vertical_scrollbar(ScrollableAppearance::new(ScrollbarWidth::Auto, false))
                .finish();
                column.add_child(Expanded::new(1., commits).finish());
            }
        }
        column.finish()
    }

    fn render_pr_commits(
        &self,
        pr: &PrReview,
        review: &Review,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let shown = match &pr.base {
            Base::Commit { sha, path } => Some((sha.as_str(), path.as_str())),
            Base::Pr | Base::Since => None,
        };
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for commit in &review.commits {
            let chunks: Vec<&Chunk> = review
                .chunks
                .iter()
                .filter(|chunk| chunk.sha == commit.sha)
                .collect();
            let all_read = chunks.iter().all(|chunk| chunk.verdict != Verdict::None);
            let open = pr.open_commits.contains(&commit.sha);
            let row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(text(
                    if open { "▾ " } else { "▸ " },
                    size,
                    muted,
                    appearance,
                ))
                .with_child(text(
                    short(&commit.sha).to_string(),
                    SMALL + 1.,
                    muted,
                    appearance,
                ))
                .with_child(
                    Expanded::new(
                        1.,
                        Container::new(text(
                            commit.subject.clone(),
                            size,
                            if all_read { muted } else { fg },
                            appearance,
                        ))
                        .with_margin_left(6.)
                        .finish(),
                    )
                    .finish(),
                )
                .with_child(text(
                    format!("{}", chunks.len()),
                    SMALL + 1.,
                    muted,
                    appearance,
                ))
                .finish();
            column.add_child(pr.row(
                &["commit", &commit.sha],
                row,
                PrAction::ToggleCommit(commit.sha.clone()),
                appearance,
            ));
            if !open {
                continue;
            }
            for chunk in chunks {
                let current = shown == Some((chunk.sha.as_str(), chunk.path.as_str()));
                let name = chunk
                    .path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&chunk.path)
                    .to_string();
                let color = if chunk.verdict != Verdict::None {
                    muted
                } else {
                    fg
                };
                let row = Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(Expanded::new(1., text(name, size, color, appearance)).finish())
                    .with_child(text(
                        format!("+{}/-{}", chunk.adds, chunk.dels),
                        SMALL + 1.,
                        muted,
                        appearance,
                    ))
                    .finish();
                let mut entry = Container::new(pr.row(
                    &["chunk", &chunk.sha, &chunk.path],
                    row,
                    PrAction::OpenCommitFile {
                        sha: chunk.sha.clone(),
                        path: chunk.path.clone(),
                    },
                    appearance,
                ))
                .with_margin_left(16.);
                if current {
                    entry = entry
                        .with_background(theme.surface_2())
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
                }
                column.add_child(entry.finish());
            }
            let label = if all_read {
                "Mark commit unread"
            } else {
                "Mark commit read"
            };
            column.add_child(
                Container::new(pr.pill(
                    &["mark-commit", &commit.sha],
                    text(label, SMALL + 1., fg, appearance),
                    PrAction::MarkCommit(commit.sha.clone()),
                    appearance,
                ))
                .with_margin_left(16.)
                .with_margin_top(4.)
                .finish(),
            );
        }
        column.finish()
    }

    /// "Mark read" on a file header.
    pub(super) fn render_pr_mark_button(
        &self,
        path: &str,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        let pr = self.pr.as_ref()?;
        let theme = appearance.theme();
        let (label, color) = if pr.is_read(path) {
            ("Read ✓", theme.nonactive_ui_text_color().into_solid())
        } else {
            ("Mark read", theme.active_ui_text_color().into_solid())
        };
        Some(pr.pill(
            &["mark", path],
            text(label, appearance.ui_font_size(), color, appearance),
            PrAction::MarkFile(path.to_string()),
            appearance,
        ))
    }

    /// "since your read" on a file that changed since it was read, "PR diff" in that view.
    pub(super) fn render_pr_since_toggle(
        &self,
        path: &str,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        let pr = self.pr.as_ref()?;
        let review = pr.review.as_ref()?;
        if review.prev_head_sha.is_none() || !review.changed_since.contains(path) {
            return None;
        }
        let theme = appearance.theme();
        let (label, color) = match pr.base {
            Base::Since => ("PR diff", theme.active_ui_text_color().into_solid()),
            Base::Pr => ("since your read", theme.ui_warning_color()),
            Base::Commit { .. } => return None,
        };
        Some(pr.pill(
            &["since", path],
            text(label, appearance.ui_font_size(), color, appearance),
            PrAction::ToggleSince(path.to_string()),
            appearance,
        ))
    }

    /// "change i/n" on the file at the top of the viewport (i is the last hunk that has reached
    /// the top), "n changes" on the others.
    pub(super) fn render_pr_change_label(
        &self,
        path: &str,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        let pr = self.pr.as_ref()?;
        let CodeReviewViewState::Loaded(state) = self.state() else {
            return None;
        };
        let file = state.file_states.get(path)?;
        let count = file.file_diff.hunks.len();
        if count == 0 {
            return None;
        }
        let label = match &pr.top_change {
            Some((top, reached)) if top == path => {
                format!("change {}/{count}", reached.min(&count))
            }
            _ => format!("{count} changes"),
        };
        Some(text(
            label,
            SMALL + 1.,
            appearance.theme().nonactive_ui_text_color().into_solid(),
            appearance,
        ))
    }

    /// The owners line and the file's signals, under its header.
    pub(super) fn render_pr_signals(
        &self,
        path: &str,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        let found = self.pr.as_ref()?.review.as_ref()?.signals.get(path)?;
        let theme = appearance.theme();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let warn = theme.ui_warning_color();
        let mut ordered: Vec<_> = found.iter().collect();
        ordered.sort_by_key(|signal| signal.kind != "owners");
        let mut line = Text::new("", appearance.ui_font_family(), SMALL + 1.)
            .soft_wrap(true)
            .with_color(muted);
        for (index, signal) in ordered.into_iter().enumerate() {
            if index > 0 {
                line.add_text_with_highlights("  ·  ", muted, Properties::default());
            }
            let label = match signals::glyph(&signal.kind) {
                Some(glyph) => format!("{glyph} {} ", signal.kind),
                None => format!("{} ", signal.kind),
            };
            line.add_text_with_highlights(label, warn, Properties::default());
            line.add_text_with_highlights(signals::line_note(signal), muted, Properties::default());
        }
        Some(
            Container::new(line.finish())
                .with_horizontal_padding(16.)
                .with_vertical_padding(4.)
                .with_background(theme.surface_1())
                .finish(),
        )
    }

    /// The asks on `path` as comment cards, collapsible.
    pub(super) fn render_pr_doubts(
        &self,
        path: &str,
        app: &AppContext,
    ) -> Option<Box<dyn Element>> {
        let pr = self.pr.as_ref()?;
        let mine: Vec<&Doubt> = pr.doubts.iter().filter(|d| d.path == path).collect();
        if mine.is_empty() {
            return None;
        }
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.);
        for doubt in mine {
            let open = pr.open_doubts.contains(&doubt.id);
            column.add_child(self.render_pr_ask(
                pr,
                doubt,
                open.then(|| pr.answers.get(&doubt.id)),
                "card",
                PrAction::ToggleDoubt(doubt.id.clone()),
                app,
            ));
        }
        Some(
            Container::new(column.finish())
                .with_uniform_padding(8.)
                .finish(),
        )
    }

    /// An ask: you → the session, the question, and the session's answer beneath it in a block
    /// marked as the agent's own text. `answer` is `None` while the card is collapsed.
    fn render_pr_ask(
        &self,
        pr: &PrReview,
        doubt: &Doubt,
        answer: Option<Option<&ViewHandle<RichTextEditorView>>>,
        key: &str,
        on_header: PrAction,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let fresh = !doubt.answer.is_empty() && !doubt.seen;
        let state = if fresh { "new answer" } else { pr.state(doubt) };
        let title = format!("you → {} · {} · {state}", doubt.title, when(doubt.at));
        let click = HeaderClickHandler {
            mouse_state: pr.mouse(&[key, &doubt.id]),
            on_click: std::rc::Rc::new(move |ctx| {
                ctx.dispatch_typed_action(CodeReviewAction::Pr(on_header.clone()))
            }),
        };
        let resolve = pr.pill(
            &[key, "resolve", &doubt.id],
            text(
                if doubt.resolved {
                    "Resolved ✓"
                } else {
                    "Resolve"
                },
                SMALL + 1.,
                fg,
                appearance,
            ),
            PrAction::Resolve(doubt.id.clone()),
            appearance,
        );
        let body = answer.map(|answer| {
            let agent: Box<dyn Element> = match answer {
                Some(editor) => ChildView::new(editor).finish(),
                None => text(pr.state(doubt), size, muted, appearance),
            };
            let agent = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(text(
                    format!("agent · {} · unverified", doubt.title),
                    SMALL + 1.,
                    muted,
                    appearance,
                ))
                .with_child(Container::new(agent).with_margin_top(4.).finish())
                .finish();
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(self.render_pr_place(
                    pr,
                    &[key, "place", &doubt.id],
                    &doubt.path,
                    doubt.line_start,
                    doubt.line_end,
                    appearance,
                ))
                .with_child(
                    Text::new(doubt.question.clone(), appearance.ui_font_family(), size)
                        .with_color(fg)
                        .finish(),
                )
                .with_child(
                    Container::new(agent)
                        .with_margin_top(8.)
                        .with_uniform_padding(8.)
                        .with_background(theme.surface_2())
                        .with_border(Border::left(2.).with_border_fill(theme.outline()))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                        .finish(),
                )
                .finish()
        });
        render_note_card(&title, Some(resolve), Some(&click), body, app)
    }

    /// `path:Lx–Ly`, jumping there on click.
    fn render_pr_place(
        &self,
        pr: &PrReview,
        key: &[&str],
        path: &str,
        start: i32,
        end: i32,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let color = appearance.theme().active_ui_text_color().into_solid();
        Container::new(pr.row(
            key,
            text(lines_label(path, start, end), SMALL + 1., color, appearance),
            PrAction::JumpTo {
                path: path.to_string(),
                line: start.max(1) as u32,
            },
            appearance,
        ))
        .with_margin_bottom(4.)
        .finish()
    }

    fn render_pr_note(&self, pr: &PrReview, entry: &Entry, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let fg = appearance.theme().active_ui_text_color().into_solid();
        let to = match entry.target.as_str() {
            "" => String::new(),
            ALL => " → all sessions (Instruct)".to_string(),
            name => format!(" → {name}"),
        };
        let title = format!("{}{to} · {}", entry.author_name, when(entry.created));
        let body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_pr_place(
                pr,
                &["note-place", &entry.entry_id],
                &entry.path,
                entry.line_start,
                entry.line_end,
                appearance,
            ))
            .with_child(
                Text::new(
                    entry.body.clone(),
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_color(fg)
                .finish(),
            )
            .finish();
        let pick = is_unsent_note(entry).then(|| {
            let picked = pr.thread.selected.contains(&entry.entry_id);
            let muted = appearance.theme().nonactive_ui_text_color().into_solid();
            pr.pill(
                &["note-pick", &entry.entry_id],
                text(
                    if picked { "Picked ✓" } else { "Pick" },
                    SMALL + 1.,
                    if picked { fg } else { muted },
                    appearance,
                ),
                PrAction::ToggleNote(entry.entry_id.clone()),
                appearance,
            )
        });
        render_note_card(&title, pick, None, Some(body), app)
    }

    /// The conversation's filter row and its cards, for the comment list in a PR review.
    pub(crate) fn render_pr_thread(
        &self,
        app: &AppContext,
    ) -> Option<(Box<dyn Element>, Box<dyn Element>)> {
        let pr = self.pr.as_ref()?;
        let review = pr.review.as_ref()?;
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let filter =
            |on: bool, label: String| text(label, size, if on { fg } else { muted }, appearance);
        let commit = pr
            .thread
            .commit
            .as_ref()
            .map_or("Commit ▾".to_string(), |sha| {
                let subject = review
                    .commits
                    .iter()
                    .find(|commit| &commit.sha == sha)
                    .map_or("", |commit| commit.subject.as_str());
                format!("{} {subject} ▾", short(sha))
            });
        let header = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.)
            .with_child(text(
                format!("Conversation {}", pr.thread_keys.len()),
                size,
                fg,
                appearance,
            ))
            .with_child(pr.pill(
                &["thread-pr"],
                filter(pr.thread.commit.is_none(), "Whole PR".to_string()),
                PrAction::ThreadCommit(None),
                appearance,
            ))
            .with_child(pr.pill(
                &["thread-commit"],
                filter(pr.thread.commit.is_some(), commit),
                PrAction::PickThreadCommit,
                appearance,
            ))
            .with_child(pr.pill(
                &["thread-asks"],
                filter(pr.thread.asks, "Asks".to_string()),
                PrAction::ThreadAsks,
                appearance,
            ))
            .with_child(pr.pill(
                &["thread-new"],
                filter(pr.composer.is_some(), "+ New".to_string()),
                PrAction::NewNote,
                appearance,
            ));
        let unsent = pr
            .entries
            .iter()
            .filter(|entry| is_unsent_note(entry))
            .count();
        let header = if unsent > 0 {
            let label = match pr.thread.selected.len() {
                0 => format!("Send {unsent} to a session ▾"),
                picked => format!("Send {picked} picked to a session ▾"),
            };
            header.with_child(pr.pill(
                &["thread-send"],
                filter(pr.thread.send_sessions.is_some(), label),
                PrAction::PickSendSession,
                appearance,
            ))
        } else {
            header
        }
        .finish();
        let mut body = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        if pr.thread.picking_commit {
            let mut picker = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(8.);
            for commit in &review.commits {
                picker.add_child(pr.row(
                    &["thread-commit", &commit.sha],
                    text(
                        format!("{} {}", short(&commit.sha), commit.subject),
                        size,
                        fg,
                        appearance,
                    ),
                    PrAction::ThreadCommit(Some(commit.sha.clone())),
                    appearance,
                ));
            }
            let picker = NewScrollable::vertical(
                SingleAxisConfig::Clipped {
                    handle: pr.thread_picker_scroll.clone(),
                    child: picker.finish(),
                },
                theme.nonactive_ui_detail().into(),
                theme.active_ui_detail().into(),
                warpui::elements::Fill::None,
            )
            .with_vertical_scrollbar(ScrollableAppearance::new(ScrollbarWidth::Auto, false))
            .finish();
            body.add_child(
                Container::new(ConstrainedBox::new(picker).with_max_height(240.).finish())
                    .with_horizontal_padding(16.)
                    .with_padding_top(16.)
                    .finish(),
            );
        }
        if let Some(composer) = &pr.composer {
            body.add_child(
                Container::new(
                    Container::new(ChildView::new(composer).finish())
                        .with_uniform_padding(8.)
                        .with_border(Border::all(1.).with_border_fill(theme.outline()))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
                        .finish(),
                )
                .with_horizontal_padding(16.)
                .with_padding_top(16.)
                .finish(),
            );
        }
        if let Some(sessions) = &pr.thread.send_sessions {
            let mut picker = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(8.);
            if sessions.is_empty() {
                picker.add_child(text(
                    "No agent session is running. Start one in a terminal, then try again.",
                    size,
                    muted,
                    appearance,
                ));
            }
            for (index, session) in sessions.iter().enumerate() {
                picker.add_child(pr.row(
                    &["thread-send", &index.to_string()],
                    text(session.title.clone(), size, fg, appearance),
                    PrAction::SendNotes(index),
                    appearance,
                ));
            }
            body.add_child(
                Container::new(picker.finish())
                    .with_horizontal_padding(16.)
                    .with_padding_top(16.)
                    .finish(),
            );
        }
        if pr.thread_keys.is_empty() {
            body.add_child(
                Container::new(text(
                    "Press + in the gutter to comment; type @ to ask a session.",
                    size,
                    muted,
                    appearance,
                ))
                .with_uniform_padding(16.)
                .finish(),
            );
        } else {
            let list = NewScrollable::vertical(
                SingleAxisConfig::Manual {
                    handle: pr.thread_scroll.clone(),
                    child: NewScrollableElement::finish_scrollable(List::new(
                        pr.thread_list.clone(),
                    )),
                },
                theme.nonactive_ui_detail().into(),
                theme.active_ui_detail().into(),
                warpui::elements::Fill::None,
            )
            .with_vertical_scrollbar(ScrollableAppearance::new(ScrollbarWidth::Auto, false))
            .with_propagate_mousewheel_if_not_handled(true)
            .finish();
            body.add_child(Expanded::new(1., list).finish());
        }
        Some((header, body.finish()))
    }

    /// One conversation card, padded as a row of the conversation list.
    fn render_pr_thread_item(&self, row: usize, app: &AppContext) -> Box<dyn Element> {
        let Some(pr) = self.pr.as_ref() else {
            return Empty::new().finish();
        };
        let card = match pr.thread_keys.get(row) {
            Some(ThreadKey::Ask(index)) => pr.doubts.get(*index).map(|doubt| {
                self.render_pr_ask(
                    pr,
                    doubt,
                    Some(pr.thread_answers.get(&doubt.id)),
                    "thread",
                    PrAction::Jump(doubt.id.clone()),
                    app,
                )
            }),
            Some(ThreadKey::Note(index)) => pr
                .entries
                .get(*index)
                .map(|entry| self.render_pr_note(pr, entry, app)),
            None => None,
        };
        let Some(card) = card else {
            return Empty::new().finish();
        };
        let last = row + 1 == pr.thread_keys.len();
        Container::new(card)
            .with_horizontal_padding(16.)
            .with_padding_top(if row == 0 { 16. } else { 8. })
            .with_padding_bottom(if last { 16. } else { 0. })
            .finish()
    }
}

#[cfg(test)]
#[path = "pr_review_tests.rs"]
mod tests;
