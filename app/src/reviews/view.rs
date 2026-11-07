//! The review screen: top bar, the Changes, Commits, Repo and Doubts tabs, and the diff.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use pathfinder_geometry::vector::vec2f;
use warp_editor::content::buffer::InitialBufferState;
use warp_editor::render::element::VerticalExpansionBehavior;
use warpui::elements::new_scrollable::{NewScrollable, ScrollableAppearance, SingleAxisConfig};
use warpui::elements::{
    Align, Border, ChildAnchor, ChildView, Clipped, ClippedScrollStateHandle, ConstrainedBox,
    Container, CornerRadius, CrossAxisAlignment, Empty, Expanded, Fill, Flex,
    FormattedTextElement, HighlightedHyperlink, Hoverable, MainAxisSize, MouseStateHandle,
    OffsetPositioning, Padding, ParentAnchor, ParentElement, ParentOffsetBounds, Radius, Rect,
    ScrollbarWidth, Stack, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::{EditableBinding, FixedBinding};
use warpui::platform::Cursor;
use warpui::r#async::{SpawnedFutureHandle, Timer};
use warpui::{
    AppContext, Element, Entity, ModelHandle, SingletonEntity, TypedActionView, View, ViewContext,
    ViewHandle,
};

use super::signals;
use super::git::{self, Auth};
use super::store::ReviewStore;
use super::tree::{RowKind, Tree};
use super::{
    Chunk, LineBarProvider, LineSelection, Opened, PrRef, Review, Verdict, is_noise, log_event,
    reading_order,
};
use crate::appearance::Appearance;
use crate::code::changes_view::status_color;
use crate::code::file_tree::{ITEM_FONT_SIZE, render_tree_row};
use crate::code::icon_from_file_path;
use crate::ui_components::blended_colors;
use crate::ui_components::icons::Icon;
use crate::ui_components::item_highlight::{ImageOrIcon, ItemHighlightState};
use crate::view_components::action_button::{ActionButtonTheme, SecondaryTheme};
use warp_core::ui::theme::color::internal_colors;
use crate::code::editor::view::{CodeEditorEvent, CodeEditorRenderOptions, CodeEditorView};
use crate::code::split_diff::SplitDiffView;
use crate::editor::InteractionState;
use crate::pane_group::focus_state::PaneFocusHandle;
use crate::pane_group::pane::view;
use crate::pane_group::{BackingView, PaneConfiguration, PaneEvent};
use crate::projects::ProjectsModel;
#[cfg(feature = "local_tty")]
use crate::terminal::local_shell::LocalShellState;

#[path = "agent_panel.rs"]
mod agent_panel;
use agent_panel::{Ask, AskAction, AskBar};

const SIDEBAR_WIDTH: f32 = 320.;
/// The editor footer's and toolbar's font size.
const FONT_SIZE: f32 = 12.;
/// The Changes tool's badge font size.
const SMALL: f32 = 11.;
/// The editor tab strip's spacing.
const TAB_MARGIN: f32 = 8.;
const TAB_INTERNAL_MARGIN: f32 = 4.;
const TAB_PADDING: f32 = 2.;
const BUTTON_PADDING: f32 = 4.;
const FOOTER_HEIGHT: f32 = 24.;
const METER_WIDTH: f32 = 120.;
const LETTER_COLUMN_WIDTH: f32 = 16.;
const CONTEXT_LINES: usize = 3;
const TOAST_TIME: Duration = Duration::from_millis(1800);
const LINE_BAR_ITEMS: usize = 8;

#[path = "hover.rs"]
mod hover;
#[path = "lookup.rs"]
mod lookup;

pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;

    let keys = id!("ReviewView") & !id!("ReviewTyping");
    app.register_fixed_bindings([
        FixedBinding::new("j", ReviewAction::Move(true), keys.clone()),
        FixedBinding::new("k", ReviewAction::Move(false), keys.clone()),
        FixedBinding::new("space", ReviewAction::Hunk(true), keys.clone()),
        FixedBinding::new("shift-space", ReviewAction::Hunk(false), keys.clone()),
        FixedBinding::new("u", ReviewAction::MarkRead, keys),
        FixedBinding::new("escape", ReviewAction::Escape, id!("ReviewView")),
    ]);
    let commands = [
        ("review:mark_read", "Review: Mark read, open the next unread", ReviewAction::MarkRead),
        ("review:next_file", "Review: Next file", ReviewAction::Move(true)),
        ("review:previous_file", "Review: Previous file", ReviewAction::Move(false)),
        ("review:next_change", "Review: Next change", ReviewAction::Hunk(true)),
        ("review:skip_noise", "Review: Skip noise files", ReviewAction::SkipNoise),
        ("review:show_unified", "Review: Show unified", ReviewAction::SetSplit(false)),
        ("review:show_split", "Review: Show split", ReviewAction::SetSplit(true)),
        ("review:show_whole_file", "Review: Show the whole file", ReviewAction::SetWholeFile(true)),
        ("review:show_changes", "Review: Show the changes only", ReviewAction::SetWholeFile(false)),
        ("review:sync", "Review: Sync with GitHub", ReviewAction::Sync),
        ("review:description", "Review: Toggle the PR description", ReviewAction::ToggleDescription),
        ("review:agent", "Review: Toggle the agent panel", ReviewAction::Agent),
        ("review:doubts", "Review: Go to Doubts", ReviewAction::Tab(Tab::Doubts)),
    ];
    app.register_editable_bindings(commands.map(|(name, description, action)| {
        EditableBinding::new(name, description, action).with_context_predicate(id!("ReviewView"))
    }));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Changes,
    Commits,
    Repo,
    Doubts,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::Changes, Tab::Commits, Tab::Repo, Tab::Doubts];

    fn label(self) -> &'static str {
        match self {
            Tab::Changes => "Changes",
            Tab::Commits => "Commits",
            Tab::Repo => "Repo",
            Tab::Doubts => "Doubts",
        }
    }
}

/// What the centre shows: a changed file against the merge-base, one commit's change to a file,
/// or a file at the head that the PR does not change.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Focus {
    File(String),
    Chunk { sha: String, path: String },
    Repo(String),
}

impl Focus {
    fn path(&self) -> &str {
        match self {
            Focus::File(path) | Focus::Repo(path) | Focus::Chunk { path, .. } => path,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ReviewAction {
    Tab(Tab),
    OpenPath(String),
    OpenChunk { sha: String, path: String },
    OpenCommit(String),
    ToggleDir { repo: bool, key: String },
    Move(bool),
    Hunk(bool),
    MarkRead,
    SkipNoise,
    SetSplit(bool),
    SetWholeFile(bool),
    SetSince(bool),
    ToggleDescription,
    Sync,
    Agent,
    LineBar { provider: usize, item: usize },
    CardRow(usize),
    Ask(AskAction),
    Escape,
}

enum Status {
    Opening,
    Failed(String),
    Ready,
}

struct Shown {
    focus: Focus,
    /// The revision the right side shows.
    rev: String,
    editor: ViewHandle<CodeEditorView>,
    split: Option<ViewHandle<SplitDiffView>>,
}

#[derive(Default)]
struct Mice {
    tabs: [MouseStateHandle; 4],
    description: MouseStateHandle,
    sync: MouseStateHandle,
    agent: MouseStateHandle,
    prev: MouseStateHandle,
    next: MouseStateHandle,
    since: [MouseStateHandle; 2],
    layout: [MouseStateHandle; 2],
    scope: [MouseStateHandle; 2],
    mark: MouseStateHandle,
    noise: MouseStateHandle,
    line_bar: Vec<MouseStateHandle>,
    /// Sidebar rows by key: `c:` changes tree, `r:` repo tree, `k:` commit, `h:` chunk.
    rows: HashMap<String, MouseStateHandle>,
}

pub struct ReviewView {
    pr: PrRef,
    store: Option<ReviewStore>,
    status: Status,
    review: Option<Review>,
    auth: Auth,
    tree: Vec<String>,
    changes_tree: Option<Tree>,
    repo_tree: Option<Tree>,
    toggled_changes: HashSet<String>,
    toggled_repo: HashSet<String>,
    tab: Tab,
    focus: Option<Focus>,
    shown: Option<Shown>,
    load: Option<SpawnedFutureHandle>,
    syncing: bool,
    split: bool,
    whole_file: bool,
    since: bool,
    show_description: bool,
    hunk: Option<usize>,
    toast: Option<String>,
    toast_timer: Option<SpawnedFutureHandle>,
    /// Actions on selected lines, added by other features.
    line_bar: Vec<Box<dyn LineBarProvider>>,
    card: Option<lookup::Card>,
    pending_line: Option<usize>,
    hover: hover::HoverState,
    ask: Ask,
    mice: Mice,
    sidebar_scroll: ClippedScrollStateHandle,
    description_scroll: ClippedScrollStateHandle,
    pane_configuration: ModelHandle<PaneConfiguration>,
    focus_handle: Option<PaneFocusHandle>,
}

impl ReviewView {
    /// `db` is the review project's trail database.
    pub fn new(pr: PrRef, db: PathBuf, ctx: &mut ViewContext<Self>) -> Self {
        let title = format!("#{} {}/{}", pr.number, pr.owner, pr.repo);
        let pane_configuration = ctx.add_model(|_| PaneConfiguration::new(title));
        let mut view = Self {
            store: ReviewStore::at(&db),
            pr,
            status: Status::Opening,
            review: None,
            auth: Auth::default(),
            tree: Vec::new(),
            changes_tree: None,
            repo_tree: None,
            toggled_changes: HashSet::new(),
            toggled_repo: HashSet::new(),
            tab: Tab::Changes,
            focus: None,
            shown: None,
            load: None,
            syncing: false,
            split: true,
            whole_file: false,
            since: false,
            show_description: false,
            hunk: None,
            toast: None,
            toast_timer: None,
            line_bar: vec![Box::new(lookup::Intel)],
            card: None,
            pending_line: None,
            hover: Default::default(),
            ask: Ask::new(ctx),
            mice: Mice {
                line_bar: (0..LINE_BAR_ITEMS).map(|_| Default::default()).collect(),
                ..Default::default()
            },
            sidebar_scroll: Default::default(),
            description_scroll: Default::default(),
            pane_configuration,
            focus_handle: None,
        };
        view.line_bar.push(Box::new(AskBar));
        view.load_doubts();
        view.open(false, ctx);
        view
    }

    pub fn pane_configuration(&self) -> ModelHandle<PaneConfiguration> {
        self.pane_configuration.clone()
    }

    fn sensitive_terms(&self, app: &AppContext) -> Vec<String> {
        ProjectsModel::as_ref(app)
            .projects_by_last_opened()
            .into_iter()
            .filter_map(|(_, config)| config.review.as_ref())
            .filter(|review| review.pr.as_deref().and_then(PrRef::parse).as_ref() == Some(&self.pr))
            .flat_map(|review| review.sensitive.clone())
            .collect()
    }

    /// The user's own clone of the repo, from the projects they have.
    fn local_clone(&self, app: &AppContext) -> Option<PathBuf> {
        let needles = [
            format!("github.com/{}/{}", self.pr.owner, self.pr.repo).to_lowercase(),
            format!("github.com:{}/{}", self.pr.owner, self.pr.repo).to_lowercase(),
        ];
        ProjectsModel::as_ref(app)
            .projects_by_last_opened()
            .into_iter()
            .filter(|(_, config)| !config.is_review())
            .flat_map(|(_, config)| config.canonical_roots().to_vec())
            .find(|root| {
                std::fs::read_to_string(root.join(".git/config")).is_ok_and(|config| {
                    let config = config.to_lowercase();
                    needles.iter().any(|needle| {
                        config.contains(&format!("{needle}.git")) || config.contains(&format!("{needle}\n"))
                    })
                })
            })
    }

    fn open(&mut self, sync: bool, ctx: &mut ViewContext<Self>) {
        let Some(store) = self.store.clone() else {
            self.status = Status::Failed("could not open the project's trail database".into());
            return;
        };
        self.syncing = true;
        let pr = self.pr.clone();
        let local_clone = self.local_clone(ctx);
        let sensitive = self.sensitive_terms(ctx);
        #[cfg(feature = "local_tty")]
        let path_env = LocalShellState::handle(ctx)
            .update(ctx, |shell, ctx| shell.get_interactive_path_env_var(ctx));
        #[cfg(not(feature = "local_tty"))]
        let path_env = futures::future::ready(None);
        ctx.spawn(
            async move { super::open(pr, store, local_clone, path_env.await, sensitive).await },
            move |me, result, ctx| {
                me.syncing = false;
                match result {
                    Ok(opened) => me.opened(opened, sync, ctx),
                    Err(err) if me.review.is_some() => me.show_toast(format!("{err:#}"), ctx),
                    Err(err) => me.status = Status::Failed(format!("{err:#}")),
                }
                ctx.notify();
            },
        );
    }

    fn opened(&mut self, opened: Opened, sync: bool, ctx: &mut ViewContext<Self>) {
        let Opened {
            review,
            tree,
            auth,
            head_changed,
        } = opened;
        self.auth = auth;
        self.status = Status::Ready;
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
        if sync && !head_changed {
            self.show_toast("head unchanged".to_string(), ctx);
            return;
        }
        if !sync {
            log_event("open", &review.pr, serde_json::json!({ "head": review.head_sha }));
        }
        let changed: HashSet<&str> = review.files.iter().map(|f| f.path.as_str()).collect();
        let paths: Vec<String> = review.files.iter().map(|f| f.path.clone()).collect();
        self.changes_tree = Some(Tree::new(&paths, &changed, false));
        self.repo_tree = Some(Tree::new(&tree, &changed, true));
        let mut rows = HashMap::new();
        for (prefix, paths) in [("c:", &paths), ("r:", &tree)] {
            for path in paths.iter() {
                rows.insert(format!("{prefix}{path}"), MouseStateHandle::default());
                let mut end = 0;
                while let Some(slash) = path[end..].find('/') {
                    end += slash + 1;
                    rows.entry(format!("{prefix}{}", &path[..end]))
                        .or_default();
                }
            }
        }
        for commit in &review.commits {
            rows.insert(format!("k:{}", commit.sha), Default::default());
        }
        for chunk in &review.chunks {
            rows.insert(format!("h:{}:{}", chunk.sha, chunk.path), Default::default());
        }
        self.mice.rows = rows;
        self.tree = tree;
        let first = if sync {
            let first = reading_order(&review.files)
                .into_iter()
                .find(|file| review.changed_since.contains(&file.path))
                .map(|file| file.path.clone());
            let read = review.read_files.len();
            let changed = review.changed_since.len();
            let plural = if changed == 1 { "" } else { "s" };
            let head = short(&review.head_sha);
            self.show_toast(
                format!("new head {head}: {changed} file{plural} changed, {read} still read"),
                ctx,
            );
            self.since = true;
            first
        } else {
            let order = reading_order(&review.files);
            order
                .iter()
                .find(|file| !review.is_read(&file.path) && !is_noise(file))
                .or_else(|| order.iter().find(|file| !review.is_read(&file.path)))
                .or(order.first())
                .map(|file| file.path.clone())
        };
        self.review = Some(review);
        match first {
            Some(path) => self.show(Focus::File(path), ctx),
            None => self.reshow(ctx),
        }
    }

    fn show_toast(&mut self, text: String, ctx: &mut ViewContext<Self>) {
        self.toast = Some(text);
        self.toast_timer = Some(ctx.spawn(Timer::after(TOAST_TIME), |me, _, ctx| {
            me.toast = None;
            ctx.notify();
        }));
        ctx.notify();
    }

    fn touch(&self) {
        if let Some(store) = &self.store {
            store.touch(&self.pr);
        }
    }

    /// Shows `focus` in the centre, loading both sides of its diff.
    fn show(&mut self, focus: Focus, ctx: &mut ViewContext<Self>) {
        let Some(review) = &self.review else {
            return;
        };
        if let Some(load) = self.load.take() {
            load.abort();
        }
        if let Some(Shown { split: Some(split), .. }) = self.shown.take() {
            split.update(ctx, |split, ctx| split.detach(ctx));
        }
        self.hunk = None;
        self.card = None;
        self.hover.clear();
        self.focus = Some(focus.clone());
        let fallback = review.base_sha.clone();
        let (before, after) = match &focus {
            Focus::File(path) => {
                let file = review.file(path);
                let old_path = file
                    .and_then(|file| file.old_path.clone())
                    .unwrap_or_else(|| path.clone());
                let since = self.since && review.changed_since.contains(path);
                let base = match (&review.prev_head_sha, since) {
                    (Some(_), true) => git::prev_head_ref(&review.pr),
                    _ => review.base_sha.clone(),
                };
                log_event("view", &review.pr, serde_json::json!({ "path": path }));
                (Some((base, old_path)), (review.head_sha.clone(), path.clone()))
            }
            Focus::Chunk { sha, path } => {
                log_event(
                    "view",
                    &review.pr,
                    serde_json::json!({ "chunk": format!("{}:{path}", short(sha)) }),
                );
                (
                    Some((format!("{sha}^"), path.clone())),
                    (sha.clone(), path.clone()),
                )
            }
            Focus::Repo(path) => (None, (review.head_sha.clone(), path.clone())),
        };
        self.touch();
        let dir = review.dir.clone();
        let auth = self.auth.clone();
        let load = async move {
            let before = match before {
                Some((rev, path)) => {
                    let rev = git::rev_or(&dir, &rev, &fallback, &auth).await;
                    Some(git::file_at(&dir, &rev, &path, &auth).await)
                }
                None => None,
            };
            let after = git::file_at(&dir, &after.0, &after.1, &auth).await;
            (before, after)
        };
        let path = review.dir.join(focus.path());
        let rev = match &focus {
            Focus::Chunk { sha, .. } => sha.clone(),
            Focus::File(_) | Focus::Repo(_) => review.head_sha.clone(),
        };
        self.load = Some(ctx.spawn(load, move |me, (before, after), ctx| {
            me.load = None;
            let changes_only = before.is_some() && !me.split && !me.whole_file;
            let editor = ctx.add_typed_action_view(|ctx| {
                let editor = CodeEditorView::new(
                    None,
                    None,
                    CodeEditorRenderOptions::new(VerticalExpansionBehavior::FillMaxHeight),
                    ctx,
                );
                let mut editor = editor.with_horizontal_scrollbar_appearance(
                    ScrollableAppearance::new(ScrollbarWidth::Auto, true),
                );
                editor.set_show_nav_bar(false);
                editor.set_interaction_state(InteractionState::Selectable, ctx);
                editor.set_language_with_local_path(&path, ctx);
                if changes_only {
                    editor.hide_lines_outside_of_active_diff(CONTEXT_LINES, ctx);
                }
                editor
            });
            editor.update(ctx, |editor, ctx| {
                editor.reset(InitialBufferState::plain_text(&after), ctx);
                if let Some(before) = &before {
                    editor.set_base(before, true, ctx);
                    editor.expand_diffs(ctx);
                }
            });
            if let Some(line) = me.pending_line.take() {
                editor.update(ctx, |editor, ctx| editor.go_to_line(line, ctx));
            }
            ctx.subscribe_to_view(&editor, |me, _, event, ctx| match event {
                CodeEditorEvent::DiffUpdated | CodeEditorEvent::SelectionChanged => ctx.notify(),
                CodeEditorEvent::MouseHovered {
                    offset,
                    cmd,
                    clamped,
                    is_covered,
                } => me.hovered(*offset, *cmd || *clamped || *is_covered, ctx),
                _ => {}
            });
            let split = (before.is_some() && me.split && !me.whole_file).then(|| {
                let live = editor.clone();
                let anchor = format!("review_diff_{}", ctx.view_id());
                ctx.add_typed_action_view(|ctx| {
                    SplitDiffView::new(live, Some(&path), anchor, false, ctx)
                })
            });
            me.shown = Some(Shown {
                focus: focus.clone(),
                rev: rev.clone(),
                editor,
                split,
            });
            me.after_shown(ctx);
            ctx.notify();
        }));
        ctx.notify();
    }

    fn reshow(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(focus) = self.focus.clone() {
            self.show(focus, ctx);
        }
    }

    /// Opens any path: a changed file shows its diff, anything else the file at the head.
    fn open_path(&mut self, path: String, ctx: &mut ViewContext<Self>) {
        let Some(review) = &self.review else {
            return;
        };
        if review.file(&path).is_some() {
            if self.tab == Tab::Commits {
                self.tab = Tab::Changes;
            }
            self.show(Focus::File(path), ctx);
        } else {
            self.tab = Tab::Repo;
            self.show(Focus::Repo(path), ctx);
        }
    }

    fn switch_tab(&mut self, tab: Tab, ctx: &mut ViewContext<Self>) {
        let Some(review) = &self.review else {
            return;
        };
        self.tab = tab;
        match tab {
            Tab::Commits => {
                let first = review
                    .chunks
                    .iter()
                    .find(|chunk| chunk.verdict == Verdict::None)
                    .or(review.chunks.first());
                if let Some(chunk) = first {
                    let focus = Focus::Chunk {
                        sha: chunk.sha.clone(),
                        path: chunk.path.clone(),
                    };
                    self.show(focus, ctx);
                }
            }
            Tab::Changes if !matches!(self.focus, Some(Focus::File(_))) => {
                let current = self
                    .focus
                    .as_ref()
                    .map(|focus| focus.path().to_string())
                    .filter(|path| review.file(path).is_some());
                let order = reading_order(&review.files);
                let first = current.or_else(|| {
                    order
                        .iter()
                        .find(|file| !review.is_read(&file.path))
                        .or(order.first())
                        .map(|file| file.path.clone())
                });
                if let Some(path) = first {
                    self.show(Focus::File(path), ctx);
                }
            }
            Tab::Changes | Tab::Repo | Tab::Doubts => {}
        }
        ctx.notify();
    }

    fn move_by(&mut self, forward: bool, ctx: &mut ViewContext<Self>) {
        let (Some(review), Some(focus)) = (&self.review, &self.focus) else {
            return;
        };
        let step = |index: usize, len: usize| {
            if forward {
                (index + 1 < len).then_some(index + 1)
            } else {
                index.checked_sub(1)
            }
        };
        let next = match focus {
            Focus::File(path) => {
                let order = reading_order(&review.files);
                order
                    .iter()
                    .position(|file| &file.path == path)
                    .and_then(|index| step(index, order.len()))
                    .map(|index| Focus::File(order[index].path.clone()))
            }
            Focus::Chunk { sha, path } => review
                .chunks
                .iter()
                .position(|chunk| &chunk.sha == sha && &chunk.path == path)
                .and_then(|index| step(index, review.chunks.len()))
                .map(|index| chunk_focus(&review.chunks[index])),
            Focus::Repo(_) => None,
        };
        if let Some(next) = next {
            self.show(next, ctx);
        }
    }

    fn step_hunk(&mut self, forward: bool, ctx: &mut ViewContext<Self>) {
        let Some(shown) = &self.shown else {
            return;
        };
        let count = shown.editor.as_ref(ctx).diff_hunk_count(ctx);
        if count == 0 {
            return;
        }
        let next = match (self.hunk, forward) {
            (None, _) => 0,
            (Some(index), true) => (index + 1).min(count - 1),
            (Some(index), false) => index.saturating_sub(1),
        };
        self.hunk = Some(next);
        shown
            .editor
            .update(ctx, |editor, ctx| editor.jump_to_diff_hunk(next, ctx));
        ctx.notify();
    }

    fn shown_read(&self) -> bool {
        let (Some(review), Some(focus)) = (&self.review, &self.focus) else {
            return false;
        };
        match focus {
            Focus::File(path) => review.is_read(path),
            Focus::Chunk { sha, path } => review
                .chunks
                .iter()
                .any(|chunk| &chunk.sha == sha && &chunk.path == path && chunk.verdict != Verdict::None),
            Focus::Repo(_) => false,
        }
    }

    /// Marks what is shown read and opens the next unread, or marks it unread again.
    fn judge(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(focus) = self.focus.clone() else {
            return;
        };
        if matches!(focus, Focus::Repo(_)) {
            return;
        }
        let verdict = if self.shown_read() {
            Verdict::None
        } else {
            Verdict::Understood
        };
        let Some(review) = &mut self.review else {
            return;
        };
        let target = |chunk: &Chunk| match &focus {
            Focus::File(path) => &chunk.path == path,
            Focus::Chunk { sha, path } => &chunk.sha == sha && &chunk.path == path,
            Focus::Repo(_) => false,
        };
        let count = review.set_verdict(target, verdict);
        if let Some(store) = &self.store
            && let Err(err) = store.save_verdicts(review, target)
        {
            log::warn!("Failed to save a review verdict: {err:#}");
        }
        let (kind, path) = match &focus {
            Focus::File(path) => ("file", Some(path.clone())),
            Focus::Chunk { .. } | Focus::Repo(_) => ("chunk", None),
        };
        log_event(
            "verdict",
            &review.pr,
            serde_json::json!({
                "verdict": verdict.as_str(),
                "target": kind,
                "count": count,
                "path": path,
            }),
        );
        if verdict == Verdict::Understood {
            let next = match &focus {
                Focus::File(path) => next_unread(review, path).map(Focus::File),
                Focus::Chunk { sha, path } => {
                    let index = review
                        .chunks
                        .iter()
                        .position(|chunk| &chunk.sha == sha && &chunk.path == path)
                        .unwrap_or(0);
                    review.chunks[index + 1..]
                        .iter()
                        .chain(&review.chunks[..index])
                        .find(|chunk| chunk.verdict == Verdict::None)
                        .map(chunk_focus)
                }
                Focus::Repo(_) => None,
            };
            if let Some(next) = next {
                self.show(next, ctx);
            }
        }
        ctx.notify();
    }

    fn skip_noise(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(review) = &mut self.review else {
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
        let target = |chunk: &Chunk| paths.contains(&chunk.path);
        let count = review.set_verdict(target, Verdict::Understood);
        if let Some(store) = &self.store
            && let Err(err) = store.save_verdicts(review, target)
        {
            log::warn!("Failed to save review verdicts: {err:#}");
        }
        log_event(
            "verdict",
            &review.pr,
            serde_json::json!({ "verdict": "understood", "target": "files", "count": count }),
        );
        if let Some(Focus::File(path)) = &self.focus
            && paths.contains(path)
            && let Some(next) = next_unread(review, path)
        {
            self.show(Focus::File(next), ctx);
        }
        ctx.notify();
    }

    /// Shows `path`, an absolute path inside the checkout; false for any other path.
    pub fn open_absolute(&mut self, path: &std::path::Path, ctx: &mut ViewContext<Self>) -> bool {
        let Some(relative) = self
            .review
            .as_ref()
            .and_then(|review| path.strip_prefix(&review.dir).ok())
        else {
            return false;
        };
        self.open_path(relative.to_string_lossy().into_owned(), ctx);
        ctx.notify();
        true
    }

    fn selection(&self, app: &AppContext) -> Option<LineSelection> {
        let shown = self.shown.as_ref()?;
        let (start, end) = shown.editor.as_ref(app).selected_lines(app)?;
        Some(LineSelection {
            path: shown.focus.path().to_string(),
            rev: shown.rev.clone(),
            start,
            end,
        })
    }
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

fn chunk_focus(chunk: &Chunk) -> Focus {
    Focus::Chunk {
        sha: chunk.sha.clone(),
        path: chunk.path.clone(),
    }
}

fn noise_left(review: &Review) -> usize {
    review
        .files
        .iter()
        .filter(|file| is_noise(file) && !review.is_read(&file.path))
        .count()
}

/// The next unread file after `from` in reading order, wrapping around.
fn next_unread(review: &Review, from: &str) -> Option<String> {
    let order = reading_order(&review.files);
    let index = order.iter().position(|file| file.path == from).unwrap_or(0);
    order[index + 1..]
        .iter()
        .chain(&order[..index])
        .find(|file| !review.is_read(&file.path) && file.path != from)
        .map(|file| file.path.clone())
}

impl Entity for ReviewView {
    type Event = PaneEvent;
}

impl TypedActionView for ReviewView {
    type Action = ReviewAction;

    fn handle_action(&mut self, action: &ReviewAction, ctx: &mut ViewContext<Self>) {
        match action {
            ReviewAction::Tab(tab) => self.switch_tab(*tab, ctx),
            ReviewAction::OpenPath(path) => self.open_path(path.clone(), ctx),
            ReviewAction::OpenChunk { sha, path } => {
                let focus = Focus::Chunk {
                    sha: sha.clone(),
                    path: path.clone(),
                };
                self.show(focus, ctx);
            }
            ReviewAction::OpenCommit(sha) => {
                let first = self.review.as_ref().and_then(|review| {
                    let mine = || review.chunks.iter().filter(|chunk| &chunk.sha == sha);
                    mine()
                        .find(|chunk| chunk.verdict == Verdict::None)
                        .or_else(|| mine().next())
                        .map(chunk_focus)
                });
                if let Some(focus) = first {
                    self.show(focus, ctx);
                }
            }
            ReviewAction::ToggleDir { repo, key } => {
                let toggled = if *repo {
                    &mut self.toggled_repo
                } else {
                    &mut self.toggled_changes
                };
                if !toggled.remove(key) {
                    toggled.insert(key.clone());
                }
                ctx.notify();
            }
            ReviewAction::Move(forward) => self.move_by(*forward, ctx),
            ReviewAction::Hunk(forward) => self.step_hunk(*forward, ctx),
            ReviewAction::MarkRead => self.judge(ctx),
            ReviewAction::SkipNoise => self.skip_noise(ctx),
            ReviewAction::SetSplit(split) => {
                self.split = *split;
                if *split {
                    self.whole_file = false;
                }
                self.reshow(ctx);
            }
            ReviewAction::SetWholeFile(whole) => {
                self.whole_file = *whole;
                self.reshow(ctx);
            }
            ReviewAction::SetSince(since) => {
                self.since = *since;
                self.reshow(ctx);
            }
            ReviewAction::ToggleDescription => {
                self.show_description = !self.show_description;
                ctx.notify();
            }
            ReviewAction::Sync => {
                if !self.syncing {
                    self.show_toast("syncing…".to_string(), ctx);
                    self.open(true, ctx);
                }
            }
            ReviewAction::Agent => self.toggle_agent(ctx),
            ReviewAction::Ask(action) => self.handle_ask(action, ctx),
            ReviewAction::LineBar { provider, item } => {
                let (Some(selection), Some(provider)) =
                    (self.selection(ctx), self.line_bar.get(*provider))
                else {
                    return;
                };
                provider.run(*item, &selection, ctx);
            }
            ReviewAction::CardRow(index) => self.pick_card_row(*index, ctx),
            ReviewAction::Escape => {
                self.card = None;
                self.hover.clear();
                if let Some(shown) = &self.shown {
                    shown.editor.update(ctx, |editor, ctx| editor.clear_selection(ctx));
                }
                ctx.notify();
            }
        }
    }
}

// ---- rendering ----------------------------------------------------------------------------------

fn text(
    content: impl Into<std::borrow::Cow<'static, str>>,
    size: f32,
    color: pathfinder_color::ColorU,
    appearance: &Appearance,
) -> Box<dyn Element> {
    Text::new_inline(content, appearance.ui_font_family(), size)
        .with_color(color)
        .finish()
}

fn mono(
    content: impl Into<std::borrow::Cow<'static, str>>,
    color: pathfinder_color::ColorU,
    appearance: &Appearance,
) -> Box<dyn Element> {
    Text::new_inline(content, appearance.monospace_font_family(), SMALL)
        .with_color(color)
        .finish()
}

/// The small secondary action button, as the Changes tool draws Commit's neighbours; `on` marks
/// the active half of a segmented pair.
fn button(
    label: Box<dyn Element>,
    on: bool,
    mouse_state: &MouseStateHandle,
    action: ReviewAction,
    appearance: &Appearance,
) -> Box<dyn Element> {
    Hoverable::new(mouse_state.clone(), move |state| {
        let mut container = Container::new(label)
            .with_horizontal_padding(8.)
            .with_vertical_padding(BUTTON_PADDING)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
        if let Some(border) = SecondaryTheme.border(appearance) {
            container = container.with_border(Border::all(1.).with_border_fill(border));
        }
        if let Some(background) = SecondaryTheme.background(on || state.is_hovered(), appearance) {
            container = container.with_background(background);
        }
        container.finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
    .finish()
}

/// A button's label in the secondary button's text style.
fn button_text(content: impl Into<std::borrow::Cow<'static, str>>, appearance: &Appearance) -> Box<dyn Element> {
    Text::new_inline(content, appearance.ui_font_family(), FONT_SIZE)
        .with_color(SecondaryTheme.text_color(false, None, appearance))
        .with_style(Properties::default().weight(Weight::Semibold))
        .finish()
}

/// What a sidebar row shows before its trailing marks.
struct TreeLabel {
    icon: ImageOrIcon,
    is_expanded: Option<bool>,
    depth: usize,
    name: String,
    /// Shown dim after the name, as the Changes tool shows a file's directory.
    parent: Option<String>,
    /// Read, noise, or not changed by the PR.
    dim: bool,
}

/// Counts and badges, in the Changes tool's small badge style.
fn small(
    content: impl Into<std::borrow::Cow<'static, str>>,
    color: pathfinder_color::ColorU,
    appearance: &Appearance,
) -> Box<dyn Element> {
    text(content, SMALL, color, appearance)
}

/// The status letter column of the Changes tool.
fn status_letter(status: &str, appearance: &Appearance) -> Box<dyn Element> {
    let letter = status.chars().next().unwrap_or(' ');
    ConstrainedBox::new(
        Align::new(
            Text::new_inline(letter.to_string(), appearance.ui_font_family(), ITEM_FONT_SIZE)
                .with_color(status_color(letter, appearance))
                .finish(),
        )
        .right()
        .finish(),
    )
    .with_width(LETTER_COLUMN_WIDTH)
    .finish()
}

fn file_icon(path: &str, appearance: &Appearance) -> ImageOrIcon {
    icon_from_file_path(path, appearance)
        .map(ImageOrIcon::Image)
        .unwrap_or(ImageOrIcon::Icon(Icon::File))
}

fn gap(width: f32) -> Box<dyn Element> {
    ConstrainedBox::new(Empty::new().finish())
        .with_width(width)
        .finish()
}

impl ReviewView {
    fn render_top(&self, review: &Review, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = blended_colors::text_main(theme, theme.background());
        let muted = blended_colors::text_sub(theme, theme.background());
        let total = review.files.len();
        let read = review.read_files.len();
        let fraction = if total == 0 {
            0.
        } else {
            read as f32 / total as f32
        };
        let meter = ConstrainedBox::new(
            Container::new(
                Flex::row()
                    .with_child(
                        ConstrainedBox::new(
                            Rect::new().with_background(theme.accent()).finish(),
                        )
                        .with_width(METER_WIDTH * fraction)
                        .with_height(4.)
                        .finish(),
                    )
                    .finish(),
            )
            .with_background(theme.outline())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.)))
            .finish(),
        )
        .with_width(METER_WIDTH)
        .with_height(4.)
        .finish();
        let meta = format!(
            "{}/{} · {} · {} ← {}",
            review.pr.owner,
            review.pr.repo,
            review.author,
            review.base_ref,
            short(&review.head_sha)
        );
        let sync = if review.changed_since.is_empty() {
            "Sync".to_string()
        } else {
            format!("Sync · {} changed", review.changed_since.len())
        };
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Expanded::new(1., Clipped::new(text(meta, FONT_SIZE, muted, appearance)).finish())
                    .finish(),
            )
            .with_child(meter)
            .with_child(gap(TAB_MARGIN))
            .with_child(
                Text::new_inline(read.to_string(), appearance.ui_font_family(), FONT_SIZE)
                    .with_color(fg)
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
            )
            .with_child(text(format!(" of {total} read"), FONT_SIZE, muted, appearance))
            .with_child(gap(TAB_MARGIN))
            .with_child(button(
                button_text("Description", appearance),
                self.show_description,
                &self.mice.description,
                ReviewAction::ToggleDescription,
                appearance,
            ))
            .with_child(gap(TAB_INTERNAL_MARGIN))
            .with_child(button(
                button_text(sync, appearance),
                false,
                &self.mice.sync,
                ReviewAction::Sync,
                appearance,
            ))
            .with_child(gap(TAB_INTERNAL_MARGIN))
            .with_child(button(
                self.agent_label(appearance),
                self.ask_panel_open(),
                &self.mice.agent,
                ReviewAction::Agent,
                appearance,
            ))
            .finish();
        Container::new(row)
            .with_horizontal_padding(TAB_MARGIN)
            .with_vertical_padding(TAB_PADDING)
            .with_background(theme.background())
            .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
            .finish()
    }

    fn render_sidebar(&self, review: &Review, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let mut tabs = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
        for (tab, mouse_state) in Tab::ALL.into_iter().zip(&self.mice.tabs) {
            let on = tab == self.tab;
            let action = ReviewAction::Tab(tab);
            let name = self.tab_label(tab);
            tabs.add_child(
                Hoverable::new(mouse_state.clone(), move |state| {
                    let color = if on || state.is_hovered() {
                        blended_colors::text_main(theme, theme.surface_1())
                    } else {
                        blended_colors::text_sub(theme, theme.surface_1())
                    };
                    let mut label = Container::new(
                        Text::new_inline(name, appearance.ui_font_family(), appearance.ui_font_size())
                            .with_color(color)
                            .with_style(Properties::default().weight(Weight::Semibold))
                            .finish(),
                    )
                    .with_vertical_padding(TAB_PADDING + TAB_INTERNAL_MARGIN)
                    .with_horizontal_padding(TAB_PADDING + TAB_MARGIN);
                    if on {
                        label = label.with_background(theme.background());
                    }
                    label.finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
                .finish(),
            );
        }
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(tabs.finish())
                    .with_background(theme.surface_1())
                    .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
                    .finish(),
            );
        let noise = noise_left(review);
        if self.tab == Tab::Changes && noise > 0 {
            let plural = if noise == 1 { "" } else { "s" };
            column.add_child(
                Container::new(
                    Align::new(button(
                        button_text(format!("Skip {noise} noise file{plural}"), appearance),
                        false,
                        &self.mice.noise,
                        ReviewAction::SkipNoise,
                        appearance,
                    ))
                    .left()
                    .finish(),
                )
                .with_horizontal_padding(10.)
                .with_vertical_padding(6.)
                .finish(),
            );
        }
        let body = match self.tab {
            Tab::Changes => self.render_tree(review, false, appearance),
            Tab::Repo => self.render_tree(review, true, appearance),
            Tab::Commits => self.render_commits(review, appearance),
            Tab::Doubts => self.render_doubts(appearance),
        };
        column.add_child(
            Expanded::new(
                1.,
                NewScrollable::vertical(
                    SingleAxisConfig::Clipped {
                        handle: self.sidebar_scroll.clone(),
                        child: Container::new(body).with_padding_bottom(20.).finish(),
                    },
                    theme.nonactive_ui_detail().into(),
                    theme.active_ui_detail().into(),
                    Fill::None,
                )
                .with_vertical_scrollbar(ScrollableAppearance::new(ScrollbarWidth::Auto, false))
                .finish(),
            )
            .finish(),
        );
        ConstrainedBox::new(
            Container::new(column.finish())
                .with_background(theme.background())
                .with_border(Border::right(1.).with_border_fill(theme.outline()))
                .finish(),
        )
        .with_width(SIDEBAR_WIDTH)
        .finish()
    }

    fn row_mouse(&self, key: &str) -> MouseStateHandle {
        self.mice.rows.get(key).cloned().unwrap_or_default()
    }

    fn render_tree(&self, review: &Review, repo: bool, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let green = theme.ui_green_color();
        let (tree, toggled, prefix) = if repo {
            (&self.repo_tree, &self.toggled_repo, "r:")
        } else {
            (&self.changes_tree, &self.toggled_changes, "c:")
        };
        let Some(tree) = tree else {
            return text("loading tree…", FONT_SIZE, muted, appearance);
        };
        let read: HashMap<&str, bool> = review
            .files
            .iter()
            .map(|file| (file.path.as_str(), review.is_read(&file.path)))
            .collect();
        let current = match &self.focus {
            Some(Focus::File(path) | Focus::Repo(path)) => Some(path.as_str()),
            Some(Focus::Chunk { .. }) | None => None,
        };
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for row in tree.rows(toggled, &read) {
            let mouse_state = self.row_mouse(&format!("{prefix}{}", row.key));
            let element = match &row.kind {
                RowKind::Dir {
                    name,
                    open,
                    changed,
                    read,
                } => {
                    let done = *changed > 0 && read == changed;
                    let mut trailing = Vec::new();
                    if *changed > 0 {
                        let count = if done {
                            "✓".to_string()
                        } else {
                            (changed - read).to_string()
                        };
                        trailing.push(small(count, muted, appearance));
                    }
                    self.tree_row(
                        TreeLabel {
                            icon: ImageOrIcon::Icon(Icon::Folder),
                            is_expanded: Some(*open),
                            depth: row.depth,
                            name: name.clone(),
                            parent: None,
                            dim: done || (repo && *changed == 0),
                        },
                        trailing,
                        false,
                        mouse_state,
                        ReviewAction::ToggleDir {
                            repo,
                            key: row.key.clone(),
                        },
                        appearance,
                    )
                }
                RowKind::File { path } => {
                    let file = review.file(path);
                    let is_read = file.is_some() && review.is_read(path);
                    let mut trailing = Vec::new();
                    if let Some(file) = file {
                        let mut badges: Vec<String> = Vec::new();
                        if review.changed_since.contains(path) {
                            badges.push("new".to_string());
                        }
                        badges.extend(
                            review
                                .signals
                                .get(path)
                                .into_iter()
                                .flatten()
                                .filter_map(|signal| signals::glyph(&signal.kind))
                                .map(str::to_string),
                        );
                        if file.ws_only {
                            badges.push("ws".to_string());
                        } else if let Some(badge) = file.kind.badge() {
                            badges.push(badge.to_string());
                        }
                        trailing.extend(badges.into_iter().map(|badge| small(badge, muted, appearance)));
                        if is_read {
                            trailing.push(small("✓", green, appearance));
                        }
                        trailing.push(small(format!("+{}/-{}", file.adds, file.dels), muted, appearance));
                        trailing.push(status_letter(&file.status, appearance));
                    }
                    self.tree_row(
                        TreeLabel {
                            icon: file_icon(path, appearance),
                            is_expanded: None,
                            depth: row.depth,
                            name: path.rsplit('/').next().unwrap_or(path).to_string(),
                            parent: None,
                            dim: file.is_none_or(|file| is_read || is_noise(file)),
                        },
                        trailing,
                        current == Some(path.as_str()),
                        mouse_state,
                        ReviewAction::OpenPath(path.clone()),
                        appearance,
                    )
                }
            };
            column.add_child(element);
        }
        column.finish()
    }

    /// A row drawn with the editor file tree's row element.
    #[allow(clippy::too_many_arguments)]
    fn tree_row(
        &self,
        label: TreeLabel,
        trailing: Vec<Box<dyn Element>>,
        is_current: bool,
        mouse_state: MouseStateHandle,
        action: ReviewAction,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        Hoverable::new(mouse_state, move |state| {
            let highlight = ItemHighlightState::new(is_current, state);
            let theme = appearance.theme();
            let color = if label.dim {
                theme.disabled_ui_text_color().into_solid()
            } else {
                highlight.text_and_icon_color(appearance)
            };
            let mut name = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    Text::new_inline(label.name, appearance.ui_font_family(), ITEM_FONT_SIZE)
                        .with_color(color)
                        .finish(),
                );
            if let Some(parent) = label.parent.filter(|parent| !parent.is_empty()) {
                name.add_child(
                    Container::new(
                        Text::new_inline(parent, appearance.ui_font_family(), ITEM_FONT_SIZE - 1.)
                            .with_color(theme.disabled_ui_text_color().into_solid())
                            .finish(),
                    )
                    .with_margin_left(6.)
                    .finish(),
                );
            }
            render_tree_row(
                label.icon,
                label.is_expanded,
                label.depth,
                Clipped::new(name.finish()).finish(),
                trailing,
                highlight,
                appearance,
            )
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish()
    }

    fn render_commits(&self, review: &Review, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let green = theme.ui_green_color();
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for commit in &review.commits {
            let mine: Vec<&Chunk> = review
                .chunks
                .iter()
                .filter(|chunk| chunk.sha == commit.sha)
                .collect();
            let open = mine.iter().filter(|chunk| chunk.verdict == Verdict::None).count();
            let done = !mine.is_empty() && open == 0;
            let is_current =
                matches!(&self.focus, Some(Focus::Chunk { sha, .. }) if sha == &commit.sha);
            let subject = format!(
                "{}{}",
                if commit.is_merge() { "⎇ " } else { "" },
                commit.subject
            );
            let count = if done {
                "✓".to_string()
            } else {
                format!("{open}/{}", mine.len())
            };
            column.add_child(self.tree_row(
                TreeLabel {
                    icon: ImageOrIcon::Icon(Icon::GitCommit),
                    is_expanded: None,
                    depth: 0,
                    name: subject,
                    parent: Some(short(&commit.sha).to_string()),
                    dim: done,
                },
                vec![small(count, muted, appearance)],
                is_current,
                self.row_mouse(&format!("k:{}", commit.sha)),
                ReviewAction::OpenCommit(commit.sha.clone()),
                appearance,
            ));
            for chunk in mine {
                let current = matches!(&self.focus, Some(Focus::Chunk { sha, path }) if sha == &chunk.sha && path == &chunk.path);
                let read = chunk.verdict != Verdict::None;
                let (parent, name) = chunk.path.rsplit_once('/').unwrap_or(("", &chunk.path));
                let mut trailing = Vec::new();
                if read {
                    trailing.push(small("✓", green, appearance));
                }
                trailing.push(small(format!("+{}/-{}", chunk.adds, chunk.dels), muted, appearance));
                trailing.push(status_letter(&chunk.status, appearance));
                column.add_child(self.tree_row(
                    TreeLabel {
                        icon: file_icon(&chunk.path, appearance),
                        is_expanded: None,
                        depth: 1,
                        name: name.to_string(),
                        parent: Some(parent.to_string()),
                        dim: read,
                    },
                    trailing,
                    current,
                    self.row_mouse(&format!("h:{}:{}", chunk.sha, chunk.path)),
                    ReviewAction::OpenChunk {
                        sha: chunk.sha.clone(),
                        path: chunk.path.clone(),
                    },
                    appearance,
                ));
            }
        }
        column.finish()
    }

    fn render_bar(&self, review: &Review, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);
        let path_text = |path: String| {
            Text::new_inline(path, appearance.monospace_font_family(), FONT_SIZE)
                .with_color(fg)
                .finish()
        };
        let Some(focus) = &self.focus else {
            row.add_child(text("every file read", FONT_SIZE, muted, appearance));
            return self.bar_container(row.finish(), appearance);
        };
        if !matches!(focus, Focus::Repo(_)) {
            row.add_child(button(
                button_text("‹", appearance),
                false,
                &self.mice.prev,
                ReviewAction::Move(false),
                appearance,
            ));
            row.add_child(gap(4.));
            row.add_child(button(
                button_text("›", appearance),
                false,
                &self.mice.next,
                ReviewAction::Move(true),
                appearance,
            ));
            row.add_child(gap(12.));
        }
        let changed_here = matches!(focus, Focus::File(path) if review.changed_since.contains(path));
        let meta = match focus {
            Focus::Repo(_) => "at PR head · not changed by this PR".to_string(),
            Focus::File(path) => {
                let against = match &review.prev_head_sha {
                    Some(prev) if self.since && changed_here => format!("since {}", short(prev)),
                    _ => "vs merge-base".to_string(),
                };
                review.file(path).map_or(against.clone(), |file| {
                    format!("{against} · {} · +{}/-{}", file.status, file.adds, file.dels)
                })
            }
            Focus::Chunk { sha, path } => review
                .chunks
                .iter()
                .find(|chunk| &chunk.sha == sha && &chunk.path == path)
                .map_or_else(String::new, |chunk| {
                    format!("{} · {} · +{}/-{}", short(sha), chunk.status, chunk.adds, chunk.dels)
                }),
        };
        row.add_child(
            Expanded::new(1., Clipped::new(path_text(focus.path().to_string())).finish()).finish(),
        );
        row.add_child(text(meta, FONT_SIZE, muted, appearance));
        if matches!(focus, Focus::Repo(_)) {
            return self.bar_container(row.finish(), appearance);
        }
        let hunks = self
            .shown
            .as_ref()
            .map_or(0, |shown| shown.editor.as_ref(app).diff_hunk_count(app));
        if hunks > 0 {
            row.add_child(gap(12.));
            row.add_child(mono(
                format!("change {}/{hunks}", self.hunk.map_or(0, |hunk| hunk + 1)),
                muted,
                appearance,
            ));
        }
        let segment = |row: &mut Flex,
                           labels: [&'static str; 2],
                           first_on: bool,
                           mice: &[MouseStateHandle; 2],
                           actions: [ReviewAction; 2]| {
            row.add_child(gap(TAB_MARGIN));
            for (index, (label, action)) in labels.into_iter().zip(actions).enumerate() {
                let on = (index == 0) == first_on;
                row.add_child(button(
                    button_text(label, appearance),
                    on,
                    &mice[index],
                    action,
                    appearance,
                ));
            }
        };
        if changed_here && review.prev_head_sha.is_some() {
            segment(
                &mut row,
                ["Whole diff", "Since your read"],
                !self.since,
                &self.mice.since,
                [ReviewAction::SetSince(false), ReviewAction::SetSince(true)],
            );
        }
        let split_shown = self.split && !self.whole_file;
        segment(
            &mut row,
            ["Unified", "Split"],
            !split_shown,
            &self.mice.layout,
            [ReviewAction::SetSplit(false), ReviewAction::SetSplit(true)],
        );
        segment(
            &mut row,
            ["Changes", "Whole file"],
            !self.whole_file,
            &self.mice.scope,
            [ReviewAction::SetWholeFile(false), ReviewAction::SetWholeFile(true)],
        );
        let read = self.shown_read();
        row.add_child(gap(12.));
        let green = theme.ui_green_color();
        row.add_child(button(
            text(
                if read { "✓ Read" } else { "Mark read" },
                FONT_SIZE,
                if read { muted } else { green },
                appearance,
            ),
            false,
            &self.mice.mark,
            ReviewAction::MarkRead,
            appearance,
        ));
        self.bar_container(row.finish(), appearance)
    }

    fn bar_container(&self, row: Box<dyn Element>, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        Container::new(row)
            .with_horizontal_padding(TAB_MARGIN)
            .with_vertical_padding(TAB_PADDING + TAB_INTERNAL_MARGIN)
            .with_background(theme.background())
            .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
            .finish()
    }

    fn render_line_bar(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let selection = self.selection(app)?;
        let appearance = Appearance::as_ref(app);
        let mut row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
        let mut index = 0;
        for (provider_index, provider) in self.line_bar.iter().enumerate() {
            for (item, label) in provider.labels(&selection, app).into_iter().enumerate() {
                let Some(mouse_state) = self.mice.line_bar.get(index).cloned() else {
                    break;
                };
                index += 1;
                row.add_child(button(
                    button_text(label, appearance),
                    false,
                    &mouse_state,
                    ReviewAction::LineBar {
                        provider: provider_index,
                        item,
                    },
                    appearance,
                ));
                row.add_child(gap(6.));
            }
        }
        (index > 0).then(|| {
            Container::new(row.finish())
                .with_horizontal_padding(12.)
                .with_vertical_padding(6.)
                .finish()
        })
    }

    fn render_main(&self, review: &Review, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_bar(review, app));
        if let Some(focus) = &self.focus
            && let Some(signals) = review.signals.get(focus.path())
            && !signals.is_empty()
        {
            let line = signals
                .iter()
                .map(|signal| format!("{} {}", signal.kind, signals::line_note(signal)))
                .collect::<Vec<_>>()
                .join("   ");
            column.add_child(
                Container::new(text(line, FONT_SIZE, muted, appearance))
                    .with_horizontal_padding(12.)
                    .with_vertical_padding(4.)
                    .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
                    .finish(),
            );
        }
        if let Some(composer) = self.render_composer(app) {
            column.add_child(composer);
        } else if let Some(line_bar) = self.render_line_bar(app) {
            column.add_child(line_bar);
        }
        if let Some(card) = self.render_card(app) {
            column.add_child(card);
        }
        if let Some(answers) = self.render_answers(app) {
            column.add_child(answers);
        }
        if self.show_description {
            let body = if review.body.trim().is_empty() {
                text("this PR has no description", FONT_SIZE, muted, appearance)
            } else {
                match markdown_parser::parse_markdown(&review.body) {
                    Ok(formatted) => FormattedTextElement::new(
                        formatted,
                        appearance.ui_font_size(),
                        appearance.ui_font_family(),
                        appearance.monospace_font_family(),
                        theme.active_ui_text_color().into(),
                        HighlightedHyperlink::default(),
                    )
                    .finish(),
                    Err(_) => text(review.body.clone(), FONT_SIZE, muted, appearance),
                }
            };
            column.add_child(
                ConstrainedBox::new(
                    Container::new(
                        NewScrollable::vertical(
                            SingleAxisConfig::Clipped {
                                handle: self.description_scroll.clone(),
                                child: Container::new(body).with_uniform_padding(14.).finish(),
                            },
                            theme.nonactive_ui_detail().into(),
                            theme.active_ui_detail().into(),
                            Fill::None,
                        )
                        .finish(),
                    )
                    .with_background(theme.surface_1())
                    .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
                    .finish(),
                )
                .with_max_height(280.)
                .finish(),
            );
        }
        let diff: Box<dyn Element> = match &self.shown {
            Some(shown) if self.load.is_none() => match &shown.split {
                Some(split) => ChildView::new(split).finish(),
                None => ChildView::new(&shown.editor).finish(),
            },
            _ => Align::new(text(
                match &self.focus {
                    Some(focus) => format!("loading {}…", focus.path()),
                    None => "every file read".to_string(),
                },
                FONT_SIZE,
                muted,
                appearance,
            ))
            .finish(),
        };
        column.add_child(Expanded::new(1., diff).finish());
        let main = blended_colors::text_main(theme, theme.background());
        let sub = blended_colors::text_sub(theme, theme.background());
        let mut hints = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
        for (keys, label) in [
            ("j k", "next / previous"),
            ("space", "next change"),
            ("u", "mark read"),
            ("⌘K", "everything else"),
            ("esc", "close"),
        ] {
            hints.add_child(text(keys, FONT_SIZE, main, appearance));
            hints.add_child(gap(4.));
            hints.add_child(text(label, FONT_SIZE, sub, appearance));
            hints.add_child(gap(16.));
        }
        column.add_child(
            Container::new(
                ConstrainedBox::new(
                    Container::new(hints.finish())
                        .with_padding(Padding::uniform(4.))
                        .finish(),
                )
                .with_height(FOOTER_HEIGHT)
                .finish(),
            )
            .with_background(theme.background())
            .with_border(Border::top(2.).with_border_fill(internal_colors::neutral_2(theme)))
            .finish(),
        );
        column.finish()
    }
}

impl View for ReviewView {
    fn ui_name() -> &'static str {
        "ReviewView"
    }

    fn keymap_context(&self, app: &AppContext) -> warpui::keymap::Context {
        let mut context = Self::default_keymap_context();
        if self.ask_typing(app) {
            context.set.insert("ReviewTyping");
        }
        context
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let Some(review) = &self.review else {
            let message = match &self.status {
                Status::Opening => format!(
                    "Opening PR #{} {}/{}…",
                    self.pr.number, self.pr.owner, self.pr.repo
                ),
                Status::Failed(err) => err.clone(),
                Status::Ready => String::new(),
            };
            return Container::new(Align::new(text(message, FONT_SIZE, muted, appearance)).finish())
                .with_background(theme.background())
                .finish();
        };
        let mut body = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_sidebar(review, appearance))
            .with_child(Expanded::new(1., self.render_main(review, app)).finish());
        if let Some(panel) = self.render_agent_panel(app) {
            body.add_child(panel);
        }
        let body = body.finish();
        let screen = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_top(review, app))
            .with_child(Expanded::new(1., body).finish())
            .finish();
        let mut stack = Stack::new().with_child(
            Container::new(screen)
                .with_background(theme.background())
                .finish(),
        );
        if let Some(card) = self.render_hover(app) {
            stack.add_positioned_overlay_child(
                card,
                OffsetPositioning::offset_from_parent(
                    vec2f(-16., 96.),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::TopRight,
                    ChildAnchor::TopRight,
                ),
            );
        }
        if let Some(toast) = &self.toast {
            stack.add_positioned_overlay_child(
                Container::new(text(
                    toast.clone(),
                    FONT_SIZE,
                    theme.active_ui_text_color().into_solid(),
                    appearance,
                ))
                .with_horizontal_padding(14.)
                .with_vertical_padding(8.)
                .with_background(theme.surface_2())
                .with_border(Border::all(1.).with_border_fill(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)))
                .finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(0., -18.),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::BottomMiddle,
                    ChildAnchor::BottomMiddle,
                ),
            );
        }
        stack.finish()
    }
}

impl BackingView for ReviewView {
    type PaneHeaderOverflowMenuAction = ();
    type CustomAction = ();
    type AssociatedData = ();

    fn handle_pane_header_overflow_menu_action(
        &mut self,
        _action: &Self::PaneHeaderOverflowMenuAction,
        _ctx: &mut ViewContext<Self>,
    ) {
    }

    fn close(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.emit(PaneEvent::Close);
    }

    fn focus_contents(&mut self, ctx: &mut ViewContext<Self>) {
        self.touch();
        ctx.focus_self();
    }

    fn render_header_content(
        &self,
        _ctx: &view::HeaderRenderContext,
        _app: &AppContext,
    ) -> view::HeaderContent {
        view::HeaderContent::simple(format!("#{} {}", self.pr.number, self.pr.repo))
    }

    fn set_focus_handle(&mut self, focus_handle: PaneFocusHandle, _ctx: &mut ViewContext<Self>) {
        self.focus_handle = Some(focus_handle);
    }
}
