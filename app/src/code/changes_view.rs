use std::collections::HashMap;
use std::future::Future;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use pathfinder_color::ColorU;
use settings::Setting as _;
use pathfinder_geometry::vector::vec2f;
use warp_core::ui::icons::Icon;
use warp_core::ui::theme::AnsiColorIdentifier;
use warpui::elements::{
    Align, Border, ChildAnchor, ChildView, Clipped, ConstrainedBox, Container, CornerRadius,
    CrossAxisAlignment, Empty, Expanded, Flex, Hoverable, MainAxisAlignment, MainAxisSize,
    MouseStateHandle, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, Radius,
    Rect, ScrollStateHandle, Scrollable, ScrollableElement, ScrollbarWidth, Stack, Text,
    UniformList, UniformListState,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::{self, FixedBinding};
use warpui::keymap::macros::*;
use warpui::modals::{AlertDialogWithCallbacks, ModalButton};
use warpui::platform::Cursor;
use warpui::r#async::{SpawnedFutureHandle, Timer};
use warpui::ui_components::components::UiComponent as _;
use warpui::windowing::WindowManager;
use warpui::{
    AppContext, BlurContext, Element, Entity, FocusContext, ModelHandle, SingletonEntity, TypedActionView, View, ViewContext,
    ViewHandle,
};

use crate::appearance::Appearance;
use crate::code::editor_management::DiffKind;
use crate::code::active_file::ActiveFileModel;
use crate::code::agent_touch::{self, Touch};
use crate::code::edit_log::{EditNotifier, LogLocation};
use crate::code::trail::TrailStore;
use crate::code::git_stage::{self, Discard};
use crate::projects::{ProjectConfig, ProjectId, ProjectsModel, ProjectsModelEvent, root_for_path};
use crate::code::icon_from_file_path;
use crate::editor::{
    EditorOptions, EditorView, EnterAction, EnterSettings, Event as EditorEvent, TextOptions,
};
use crate::view_components::action_button::{ActionButton, AdjoinedSide, PrimaryTheme};
use crate::settings::CodeSettings;
use crate::workspace::Workspace;
use warp_errors::report_if_error;
use crate::code_review::git_repo_model::{GitRepoModels, GitRepoStatusModel};
use crate::ui_components::item_highlight::ItemHighlightState;
use warp_util::local_or_remote_path::LocalOrRemotePath;

const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(3);
const IDLE_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15);
/// Unchanged reloads in a row after which the timer slows to [`IDLE_POLL_INTERVAL`].
const IDLE_AFTER_UNCHANGED: u32 = 3;
const ITEM_FONT_SIZE: f32 = 14.;
const ITEM_PADDING: f32 = 4.;
const LETTER_COLUMN_WIDTH: f32 = 16.;
const ICON_SIZE: f32 = 16.;
const BUTTON_ICON_SIZE: f32 = 14.;
const BADGE_FONT_SIZE: f32 = 11.;
const AGENT_DOT_SIZE: f32 = 6.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Conflicts,
    Staged,
    Changes,
    Untracked,
}

impl Group {
    const ALL: [Group; 4] = [
        Group::Conflicts,
        Group::Staged,
        Group::Changes,
        Group::Untracked,
    ];

    fn title(self) -> &'static str {
        match self {
            Group::Conflicts => "Merge conflicts",
            Group::Staged => "Staged",
            Group::Changes => "Changes",
            Group::Untracked => "Untracked",
        }
    }

    fn diff_kind(self) -> DiffKind {
        match self {
            Group::Staged => DiffKind::Index,
            Group::Conflicts | Group::Changes | Group::Untracked => DiffKind::WorkingTree,
        }
    }

    fn discard(self) -> Discard {
        match self {
            Group::Staged => Discard::All,
            Group::Untracked => Discard::Untracked,
            Group::Conflicts | Group::Changes => Discard::WorkingTree,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    root: PathBuf,
    group: Group,
    path: PathBuf,
}

pub fn init(app: &mut AppContext) {
    let list = id!("ChangesList");
    app.register_fixed_bindings([
        FixedBinding::new("up", ChangesAction::SelectPrevious, list.clone()),
        FixedBinding::new("down", ChangesAction::SelectNext, list.clone()),
        FixedBinding::new("enter", ChangesAction::OpenSelected, list.clone()),
        FixedBinding::new("space", ChangesAction::StageSelected, list.clone()),
        FixedBinding::new("backspace", ChangesAction::DiscardSelected, list.clone()),
        FixedBinding::new("delete", ChangesAction::DiscardSelected, list.clone()),
        FixedBinding::new("cmd-enter", ChangesAction::OpenSelectedFile, list),
    ]);
}

const ROW_HEIGHT: f32 = 26.;

#[derive(Default, Clone)]
struct RowHandles {
    mouse_state: MouseStateHandle,
    /// Open file, discard, and stage or unstage.
    button_states: [MouseStateHandle; 3],
    dot_mouse: MouseStateHandle,
}

struct ChangeRow {
    letter: char,
    path: PathBuf,
    name: String,
    parent: String,
    handles: RowHandles,
    /// Set when an agent session changed the file since its last commit.
    agent: Option<Touch>,
}

impl ChangeRow {
    fn same(&self, other: &Self) -> bool {
        self.letter == other.letter && self.path == other.path && self.agent == other.agent
    }
}

struct GroupRow {
    root: PathBuf,
    group: Group,
    count: usize,
    by_agents: usize,
    paths: Vec<PathBuf>,
    mouse_state: MouseStateHandle,
    button_states: [MouseStateHandle; 2],
}

struct FileRow {
    selection: Selection,
    letter: char,
    name: String,
    parent: String,
    tooltip: String,
    agent: Option<Touch>,
    handles: RowHandles,
}

#[derive(Clone)]
enum Row {
    Root(Arc<str>),
    Group(Arc<GroupRow>),
    File(Arc<FileRow>),
}

#[derive(Default)]
struct RootChanges {
    root: PathBuf,
    branch: Option<String>,
    conflicts: Vec<ChangeRow>,
    staged: Vec<ChangeRow>,
    changes: Vec<ChangeRow>,
    untracked: Vec<ChangeRow>,
    /// Hover state of each group's title row and its two buttons, in `Group::ALL` order.
    header_states: [(MouseStateHandle, [MouseStateHandle; 2]); 4],
}

impl RootChanges {
    fn rows(&self, group: Group) -> &[ChangeRow] {
        match group {
            Group::Conflicts => &self.conflicts,
            Group::Staged => &self.staged,
            Group::Changes => &self.changes,
            Group::Untracked => &self.untracked,
        }
    }

    fn count(&self) -> usize {
        Group::ALL.iter().map(|g| self.rows(*g).len()).sum()
    }

    fn same(&self, other: &Self) -> bool {
        self.root == other.root
            && self.branch == other.branch
            && Group::ALL.iter().all(|group| {
                let (a, b) = (self.rows(*group), other.rows(*group));
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.same(b))
            })
    }
}

#[derive(Clone, Debug)]
pub enum ChangesAction {
    OpenFile(PathBuf),
    Stage {
        root: PathBuf,
        path: PathBuf,
        unstage: bool,
    },
    Discard {
        root: PathBuf,
        path: PathBuf,
        discard: Discard,
    },
    StageMany {
        root: PathBuf,
        paths: Vec<PathBuf>,
        unstage: bool,
    },
    DiscardMany {
        root: PathBuf,
        paths: Vec<PathBuf>,
        discard: Discard,
    },
    Commit {
        push: bool,
    },
    TogglePushMenu,
    RowClicked(Selection),
    SelectPrevious,
    SelectNext,
    OpenSelected,
    StageSelected,
    DiscardSelected,
    OpenSelectedFile,
}

pub enum ChangesEvent {
    OpenDiff(PathBuf, DiffKind),
    OpenFile(PathBuf),
    CountChanged,
}

pub struct ChangesView {
    roots: Vec<PathBuf>,
    models: Vec<ModelHandle<GitRepoStatusModel>>,
    active_file_model: Option<ModelHandle<ActiveFileModel>>,
    sections: Vec<RootChanges>,
    selected: Option<Selection>,
    selected_index: usize,
    list_focused: bool,
    generation: u64,
    scroll_state: ScrollStateHandle,
    list_state: UniformListState,
    rows: Arc<Vec<Row>>,
    row_handles: HashMap<(Group, PathBuf), RowHandles>,
    header_handles: HashMap<(PathBuf, Group), (MouseStateHandle, [MouseStateHandle; 2])>,
    message_editor: ViewHandle<EditorView>,
    commit_button: ViewHandle<ActionButton>,
    push_menu_button: ViewHandle<ActionButton>,
    push_menu_open: bool,
    push_item_mouse_state: MouseStateHandle,
    /// Whether the running commit also pushes.
    running: Option<bool>,
    error: Option<String>,
    active: bool,
    poll: Option<SpawnedFutureHandle>,
    unchanged_reloads: u32,
    /// The project whose `[git] poll` switches the timer.
    project: Option<ProjectId>,
}

impl Entity for ChangesView {
    type Event = ChangesEvent;
}

impl ChangesView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let message_editor = ctx.add_typed_action_view(|ctx| {
            let options = EditorOptions {
                text: TextOptions::ui_text(Some(ITEM_FONT_SIZE), Appearance::as_ref(ctx)),
                single_line: false,
                autogrow: true,
                soft_wrap: true,
                enter_settings: EnterSettings {
                    enter: EnterAction::InsertNewLineIfMultiLine,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut editor = EditorView::new(options, ctx);
            editor.set_placeholder_text("Message (\u{2318}Enter to commit)", ctx);
            editor
        });
        ctx.subscribe_to_view(&message_editor, |me, _, event, ctx| match event {
            EditorEvent::Edited(_) => me.update_buttons(ctx),
            EditorEvent::CmdEnter => me.commit(false, ctx),
            EditorEvent::Escape => ctx.focus_self(),
            _ => {}
        });
        let commit_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Commit", PrimaryTheme)
                .with_full_width(true)
                .with_adjoined_side(AdjoinedSide::Right)
                .on_click(|ctx| ctx.dispatch_typed_action(ChangesAction::Commit { push: false }))
        });
        let push_menu_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("", PrimaryTheme)
                .with_icon(Icon::ChevronDown)
                .with_adjoined_side(AdjoinedSide::Left)
                .on_click(|ctx| ctx.dispatch_typed_action(ChangesAction::TogglePushMenu))
        });
        let mut view = Self {
            roots: Vec::new(),
            models: Vec::new(),
            active_file_model: None,
            sections: Vec::new(),
            selected: None,
            selected_index: 0,
            list_focused: false,
            generation: 0,
            scroll_state: Default::default(),
            list_state: Default::default(),
            rows: Default::default(),
            row_handles: HashMap::new(),
            header_handles: HashMap::new(),
            message_editor,
            commit_button,
            push_menu_button,
            push_menu_open: false,
            push_item_mouse_state: Default::default(),
            running: None,
            error: None,
            active: false,
            poll: None,
            unchanged_reloads: 0,
            project: None,
        };
        view.update_buttons(ctx);
        if ctx.has_singleton_model::<EditNotifier>() {
            ctx.subscribe_to_model(&EditNotifier::handle(ctx), |me, _, event, ctx| {
                let inside = event
                    .paths
                    .iter()
                    .any(|path| root_for_path(&me.roots, path).is_some());
                if inside {
                    me.note_activity(ctx);
                }
            });
        }
        if ctx.has_singleton_model::<ProjectsModel>() {
            ctx.subscribe_to_model(&ProjectsModel::handle(ctx), |me, _, event, ctx| {
                if let ProjectsModelEvent::Updated(id) = event
                    && me.project.as_ref() == Some(id)
                {
                    me.restart_poll(ctx);
                }
            });
        }
        ctx.subscribe_to_model(&WindowManager::handle(ctx), |me, _, _, ctx| {
            if me.poll.is_none() && me.window_focused(ctx) && me.polls(ctx) {
                me.refresh(ctx);
                me.schedule_poll(ctx);
            }
        });
        view
    }

    pub fn set_project(&mut self, project: Option<ProjectId>, ctx: &mut ViewContext<Self>) {
        if self.project != project {
            self.project = project;
            self.restart_poll(ctx);
        }
    }

    fn polls(&self, ctx: &AppContext) -> bool {
        self.active
            && self
                .project
                .as_ref()
                .and_then(|id| ProjectsModel::as_ref(ctx).get(id))
                .is_none_or(ProjectConfig::git_poll)
    }

    fn window_focused(&self, ctx: &ViewContext<Self>) -> bool {
        WindowManager::as_ref(ctx).active_window() == Some(ctx.window_id())
    }

    /// Reloads now and puts the timer back to its fast interval.
    fn note_activity(&mut self, ctx: &mut ViewContext<Self>) {
        let was_idle = self.unchanged_reloads >= IDLE_AFTER_UNCHANGED;
        self.unchanged_reloads = 0;
        if was_idle && self.poll.is_some() {
            self.restart_poll(ctx);
        }
        self.refresh(ctx);
    }

    fn restart_poll(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(poll) = self.poll.take() {
            poll.abort();
        }
        self.schedule_poll(ctx);
    }

    /// While active the list reloads on a timer, because the status model's updates don't always
    /// arrive.
    pub fn set_is_active(&mut self, active: bool, ctx: &mut ViewContext<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.unchanged_reloads = 0;
            self.refresh(ctx);
        }
        self.restart_poll(ctx);
    }

    /// Pauses while the window is in the background; the window coming forward resumes it.
    fn schedule_poll(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.polls(ctx) {
            return;
        }
        let interval = if self.unchanged_reloads >= IDLE_AFTER_UNCHANGED {
            IDLE_POLL_INTERVAL
        } else {
            POLL_INTERVAL
        };
        self.poll = Some(
            ctx.spawn(async move { Timer::after(interval).await }, |me, _, ctx| {
                me.poll = None;
                if me.window_focused(ctx) {
                    me.refresh(ctx);
                    me.schedule_poll(ctx);
                }
            }),
        );
    }

    fn update_buttons(&mut self, ctx: &mut ViewContext<Self>) {
        let empty = self.message_editor.as_ref(ctx).buffer_text(ctx).trim().is_empty();
        let disabled = empty || self.running.is_some();
        let label = match self.running {
            Some(true) => "Pushing\u{2026}",
            Some(false) => "Committing\u{2026}",
            None => "Commit",
        };
        self.commit_button.update(ctx, |button, ctx| {
            button.set_disabled(disabled, ctx);
            button.set_label(label, ctx);
        });
        self.push_menu_button
            .update(ctx, |button, ctx| button.set_disabled(disabled, ctx));
        ctx.notify();
    }

    pub fn set_active_file_model(
        &mut self,
        model: ModelHandle<ActiveFileModel>,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.active_file_model.as_ref().map(|m| m.id()) == Some(model.id()) {
            return;
        }
        ctx.subscribe_to_model(&model, |_, _, _, ctx| ctx.notify());
        self.active_file_model = Some(model);
        ctx.notify();
    }

    /// The section holding the active editor's file, else the first.
    fn commit_section(&self, app: &AppContext) -> Option<&RootChanges> {
        let roots: Vec<PathBuf> = self.sections.iter().map(|s| s.root.clone()).collect();
        let index = self
            .active_file_model
            .as_ref()
            .and_then(|model| model.as_ref(app).active_file()?.to_local_path())
            .and_then(|path| root_for_path(&roots, path))
            .unwrap_or(0);
        self.sections.get(index)
    }

    fn commit(&mut self, push: bool, ctx: &mut ViewContext<Self>) {
        let message = self.message_editor.as_ref(ctx).buffer_text(ctx);
        let Some(root) = self.commit_section(ctx).map(|section| section.root.clone()) else {
            return;
        };
        if message.trim().is_empty() || self.running.is_some() {
            return;
        }
        self.push_menu_open = false;
        self.error = None;
        self.running = Some(push);
        self.update_buttons(ctx);
        ctx.spawn(
            async move {
                git_stage::commit(&root, &message).await?;
                if push {
                    git_stage::push(&root).await?;
                }
                anyhow::Ok(())
            },
            |me, result, ctx| {
                me.running = None;
                match result {
                    Ok(()) => me.message_editor.update(ctx, |editor, ctx| {
                        editor.clear_buffer_and_reset_undo_stack(ctx)
                    }),
                    Err(err) => me.error = Some(format!("{err:#}")),
                }
                me.update_buttons(ctx);
                me.note_activity(ctx);
            },
        );
    }

    pub fn total_count(&self) -> usize {
        self.sections.iter().map(RootChanges::count).sum()
    }

    pub fn set_roots(&mut self, roots: Vec<PathBuf>, ctx: &mut ViewContext<Self>) {
        if roots == self.roots {
            return;
        }
        self.roots = roots;

        let mut models = Vec::new();
        for root in &self.roots {
            let handle = GitRepoModels::handle(ctx).update(ctx, |models, ctx| {
                models.subscribe(&LocalOrRemotePath::Local(root.clone()), ctx)
            });
            let Ok(handle) = handle else { continue };
            if !self.models.iter().any(|m| m.id() == handle.id()) {
                let id = handle.id();
                ctx.subscribe_to_model(&handle, move |me, _, _, ctx| {
                    if me.models.iter().any(|m| m.id() == id) {
                        me.note_activity(ctx);
                    }
                });
            }
            models.push(handle);
        }
        self.models = models;
        self.refresh(ctx);
    }

    fn refresh(&mut self, ctx: &mut ViewContext<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let location = LogLocation::current(ctx);
        let roots = self.roots.clone();
        ctx.spawn(
            async move {
                let mut sections = Vec::new();
                for root in roots {
                    let trail = location
                        .as_ref()
                        .and_then(|location| TrailStore::for_repo(location, &root));
                    if let Ok(section) = load_root(root, trail).await {
                        sections.push(section);
                    }
                }
                sections
            },
            move |me, mut sections, ctx| {
                if me.generation != generation {
                    return;
                }
                let unchanged = me.sections.len() == sections.len()
                    && me.sections.iter().zip(&sections).all(|(a, b)| a.same(b));
                if unchanged {
                    me.unchanged_reloads += 1;
                    return;
                }
                me.unchanged_reloads = 0;
                me.adopt_handles(&mut sections);
                me.sections = sections;
                me.rebuild_rows();
                me.revalidate_selection();
                ctx.emit(ChangesEvent::CountChanged);
                ctx.notify();
            },
        );
    }

    /// Carries hover state over to rows and headers that were already on screen.
    fn adopt_handles(&mut self, sections: &mut [RootChanges]) {
        let mut row_handles = HashMap::new();
        let mut header_handles = HashMap::new();
        for section in sections {
            let lists = [
                &mut section.conflicts,
                &mut section.staged,
                &mut section.changes,
                &mut section.untracked,
            ];
            for ((group, list), header) in Group::ALL
                .into_iter()
                .zip(lists)
                .zip(&mut section.header_states)
            {
                let key = (section.root.clone(), group);
                if let Some(previous) = self.header_handles.remove(&key) {
                    *header = previous;
                }
                header_handles.insert(key, header.clone());
                for row in list {
                    let key = (group, row.path.clone());
                    if let Some(previous) = self.row_handles.remove(&key) {
                        row.handles = previous;
                    }
                    row_handles.insert(key, row.handles.clone());
                }
            }
        }
        self.row_handles = row_handles;
        self.header_handles = header_handles;
    }

    fn rebuild_rows(&mut self) {
        let multi_root = self.sections.len() > 1;
        let mut rows = Vec::new();
        for section in &self.sections {
            if section.count() == 0 {
                continue;
            }
            if multi_root {
                rows.push(Row::Root(root_name(&section.root).into()));
            }
            for (group, (mouse_state, button_states)) in
                Group::ALL.into_iter().zip(&section.header_states)
            {
                let list = section.rows(group);
                if list.is_empty() {
                    continue;
                }
                rows.push(Row::Group(Arc::new(GroupRow {
                    root: section.root.clone(),
                    group,
                    count: list.len(),
                    by_agents: list.iter().filter(|row| row.agent.is_some()).count(),
                    paths: list.iter().map(|row| row.path.clone()).collect(),
                    mouse_state: mouse_state.clone(),
                    button_states: button_states.clone(),
                })));
                for row in list {
                    rows.push(Row::File(Arc::new(FileRow {
                        selection: Selection {
                            root: section.root.clone(),
                            group,
                            path: row.path.clone(),
                        },
                        letter: row.letter,
                        name: row.name.clone(),
                        parent: row.parent.clone(),
                        tooltip: row
                            .path
                            .strip_prefix(&section.root)
                            .unwrap_or(&row.path)
                            .display()
                            .to_string(),
                        agent: row.agent.clone(),
                        handles: row.handles.clone(),
                    })));
                }
            }
        }
        self.rows = Arc::new(rows);
    }

    fn flat_rows(&self) -> Vec<Selection> {
        let mut flat = Vec::new();
        for section in &self.sections {
            for group in Group::ALL {
                for row in section.rows(group) {
                    flat.push(Selection {
                        root: section.root.clone(),
                        group,
                        path: row.path.clone(),
                    });
                }
            }
        }
        flat
    }

    /// Keeps the highlight at the same position when its row moves to another group or goes away.
    fn revalidate_selection(&mut self) {
        let Some(selected) = &self.selected else {
            return;
        };
        let flat = self.flat_rows();
        if let Some(index) = flat.iter().position(|row| row == selected) {
            self.selected_index = index;
        } else {
            self.selected_index = self.selected_index.min(flat.len().saturating_sub(1));
            self.selected = flat.get(self.selected_index).cloned();
        }
    }

    fn select(&mut self, selection: Selection, ctx: &mut ViewContext<Self>) {
        self.selected_index = self
            .flat_rows()
            .iter()
            .position(|row| *row == selection)
            .unwrap_or_default();
        if let Some(index) = self.rows.iter().position(
            |row| matches!(row, Row::File(file) if file.selection == selection),
        ) {
            self.list_state.scroll_to(index);
        }
        self.selected = Some(selection);
        ctx.notify();
    }

    fn move_selection(&mut self, forward: bool, ctx: &mut ViewContext<Self>) {
        let flat = self.flat_rows();
        let Some(last) = flat.len().checked_sub(1) else {
            return;
        };
        let index = match (&self.selected, forward) {
            (None, true) => 0,
            (None, false) => last,
            (Some(_), true) => (self.selected_index + 1).min(last),
            (Some(_), false) => self.selected_index.saturating_sub(1),
        };
        self.select(flat[index].clone(), ctx);
    }

    fn open_selection(selection: &Selection, ctx: &mut ViewContext<Self>) {
        let path = selection.path.clone();
        if selection.group == Group::Conflicts {
            ctx.emit(ChangesEvent::OpenFile(path));
        } else {
            ctx.emit(ChangesEvent::OpenDiff(path, selection.group.diff_kind()));
        }
    }

    fn render_root_header(name: &str, appearance: &Appearance) -> Box<dyn Element> {
        ConstrainedBox::new(
            Container::new(
                Text::new_inline(name.to_string(), appearance.ui_font_family(), ITEM_FONT_SIZE)
                    .with_color(appearance.theme().foreground().into())
                    .with_style(Properties::default().weight(Weight::Bold))
                    .finish(),
            )
            .with_padding_top(ITEM_PADDING)
            .with_padding_left(8.)
            .finish(),
        )
        .with_height(ROW_HEIGHT)
        .finish()
    }

    fn render_group_header(row: &GroupRow, appearance: &Appearance) -> Box<dyn Element> {
        let GroupRow {
            root,
            group,
            count,
            by_agents,
            paths,
            mouse_state,
            button_states,
        } = row;
        let (count, by_agents) = (*count, *by_agents);
        let title = group.title();
        let stage = |unstage| ChangesAction::StageMany {
            root: root.clone(),
            paths: paths.clone(),
            unstage,
        };
        let discard = |discard| ChangesAction::DiscardMany {
            root: root.clone(),
            paths: paths.clone(),
            discard,
        };
        let theme = appearance.theme();
        let color = ItemHighlightState::None.text_and_icon_color(appearance);
        let header = Hoverable::new(mouse_state.clone(), move |state| {
            let mut right = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
            if state.is_hovered() {
                let buttons = match group {
                    Group::Conflicts => vec![(Icon::Plus, stage(false))],
                    Group::Staged => vec![(Icon::Minus, stage(true))],
                    Group::Changes => vec![
                        (Icon::ReverseLeft, discard(Discard::WorkingTree)),
                        (Icon::Plus, stage(false)),
                    ],
                    Group::Untracked => vec![
                        (Icon::ReverseLeft, discard(Discard::Untracked)),
                        (Icon::Plus, stage(false)),
                    ],
                };
                for ((icon, action), mouse_state) in buttons.into_iter().zip(button_states) {
                    right.add_child(render_row_button(
                        icon,
                        action,
                        mouse_state.clone(),
                        appearance,
                    ));
                }
            }
            let badge = Container::new(
                Text::new_inline(count.to_string(), appearance.ui_font_family(), BADGE_FONT_SIZE)
                    .with_color(theme.active_ui_text_color().into_solid())
                    .finish(),
            )
            .with_horizontal_padding(6.)
            .with_vertical_padding(1.)
            .with_background(theme.surface_3())
            .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
            .finish();
            right.add_child(Container::new(badge).with_margin_left(4.).finish());
            if by_agents > 0 {
                right.add_child(
                    Container::new(
                        Text::new_inline(
                            format!("\u{b7} {by_agents} by agents"),
                            appearance.ui_font_family(),
                            BADGE_FONT_SIZE,
                        )
                        .with_color(theme.disabled_ui_text_color().into())
                        .finish(),
                    )
                    .with_margin_left(6.)
                    .finish(),
                );
            }
            Container::new(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        Text::new_inline(
                            title.to_string(),
                            appearance.ui_font_family(),
                            ITEM_FONT_SIZE,
                        )
                        .with_color(color)
                        .with_style(Properties::default().weight(Weight::Bold))
                        .finish(),
                    )
                    .with_child(right.finish())
                    .finish(),
            )
            .with_padding_top(ITEM_PADDING)
            .with_padding_left(8.)
            .with_padding_right(8.)
            .finish()
        })
        .with_defer_events_to_children()
        .finish();
        ConstrainedBox::new(header).with_height(ROW_HEIGHT).finish()
    }

    fn render_row(row: &FileRow, selected: bool, appearance: &Appearance) -> Box<dyn Element> {
        let FileRow {
            selection,
            letter,
            name,
            parent,
            tooltip,
            agent,
            handles,
        } = row;
        let (root, group, path) = (&selection.root, selection.group, &selection.path);
        let letter = *letter;
        let dot_mouse = handles.dot_mouse.clone();
        let row_element = Hoverable::new(handles.mouse_state.clone(), move |mouse_state| {
            let highlight = ItemHighlightState::new(selected, mouse_state);
            let color = highlight.text_and_icon_color(appearance);
            let dim = appearance.theme().disabled_ui_text_color();

            let icon = icon_from_file_path(&name, appearance)
                .unwrap_or_else(|| Icon::File.to_warpui_icon(color.into()).finish());
            let mut label = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    Container::new(
                        ConstrainedBox::new(icon)
                            .with_width(ICON_SIZE)
                            .with_height(ICON_SIZE)
                            .finish(),
                    )
                    .with_margin_right(8.)
                    .finish(),
                )
                .with_child(
                    Text::new_inline(name.clone(), appearance.ui_font_family(), ITEM_FONT_SIZE)
                        .with_color(color)
                        .finish(),
                );
            if !parent.is_empty() {
                label.add_child(
                    Container::new(
                        Text::new_inline(
                            parent.clone(),
                            appearance.ui_font_family(),
                            ITEM_FONT_SIZE - 1.,
                        )
                        .with_color(dim.into())
                        .finish(),
                    )
                    .with_margin_left(6.)
                    .finish(),
                );
            }
            let mut line = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Expanded::new(1., Clipped::new(label.finish()).finish()).finish());
            if mouse_state.is_hovered() {
                let unstage = group == Group::Staged;
                let discard = group.discard();
                let open = (Icon::File, ChangesAction::OpenFile(path.clone()));
                let discard_button = (
                    Icon::ReverseLeft,
                    ChangesAction::Discard {
                        root: root.clone(),
                        path: path.clone(),
                        discard,
                    },
                );
                let stage = (
                    if unstage { Icon::Minus } else { Icon::Plus },
                    ChangesAction::Stage {
                        root: root.clone(),
                        path: path.clone(),
                        unstage,
                    },
                );
                let buttons = if group == Group::Conflicts {
                    vec![open, stage]
                } else {
                    vec![open, discard_button, stage]
                };
                for ((icon, action), mouse_state) in buttons.into_iter().zip(&handles.button_states) {
                    line.add_child(render_row_button(
                        icon,
                        action,
                        mouse_state.clone(),
                        appearance,
                    ));
                }
            }
            if let Some(touch) = &agent {
                line.add_child(render_agent_dot(touch, dot_mouse.clone(), appearance));
            }
            line.add_child(
                ConstrainedBox::new(
                    Align::new(
                        Text::new_inline(
                            letter.to_string(),
                            appearance.ui_font_family(),
                            ITEM_FONT_SIZE,
                        )
                        .with_color(status_color(letter, appearance))
                        .finish(),
                    )
                    .right()
                    .finish(),
                )
                .with_width(LETTER_COLUMN_WIDTH)
                .finish(),
            );

            let mut container = Container::new(line.finish())
                .with_padding_top(ITEM_PADDING)
                .with_padding_bottom(ITEM_PADDING)
                .with_padding_left(8.)
                .with_padding_right(8.);
            if let Some(background) = highlight.background_color(appearance) {
                container = container.with_background(background);
            }
            if let Some(radius) = highlight.corner_radius() {
                container = container.with_corner_radius(radius);
            }
            let base = container.finish();

            if mouse_state.is_hovered() {
                let tooltip = appearance
                    .ui_builder()
                    .tool_tip(tooltip.clone())
                    .build()
                    .finish();
                let mut stack = Stack::new().with_child(base);
                stack.add_positioned_overlay_child(
                    tooltip,
                    OffsetPositioning::offset_from_parent(
                        vec2f(0., 4.),
                        ParentOffsetBounds::WindowByPosition,
                        ParentAnchor::BottomMiddle,
                        ChildAnchor::TopLeft,
                    ),
                );
                stack.finish()
            } else {
                base
            }
        })
        .with_defer_events_to_children()
        .with_cursor(Cursor::PointingHand)
        .on_click({
            let clicked = selection.clone();
            move |ctx, _, _| ctx.dispatch_typed_action(ChangesAction::RowClicked(clicked.clone()))
        })
        .finish();
        ConstrainedBox::new(row_element).with_height(ROW_HEIGHT).finish()
    }
}

impl View for ChangesView {
    fn ui_name() -> &'static str {
        "ChangesView"
    }

    fn keymap_context(&self, _: &AppContext) -> keymap::Context {
        let mut context = Self::default_keymap_context();
        if self.list_focused {
            context.set.insert("ChangesList");
        }
        context
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        if focus_ctx.is_self_focused() {
            self.list_focused = true;
            ctx.notify();
        }
    }

    fn on_blur(&mut self, blur_ctx: &BlurContext, ctx: &mut ViewContext<Self>) {
        if blur_ctx.is_self_blurred() {
            self.list_focused = false;
            ctx.notify();
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let started = Instant::now();
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let multi_root = self.sections.len() > 1;

        let rows = self.rows.clone();
        let selected = self.selected.clone();
        let build_items = move |range: Range<usize>, app: &AppContext| {
            let started = Instant::now();
            let appearance = Appearance::as_ref(app);
            let len = rows.len();
            let built = rows[range.start.min(len)..range.end.min(len)]
                .iter()
                .map(|row| match row {
                    Row::Root(name) => Self::render_root_header(name, appearance),
                    Row::Group(group) => Self::render_group_header(group, appearance),
                    Row::File(file) => Self::render_row(
                        file,
                        selected.as_ref() == Some(&file.selection),
                        appearance,
                    ),
                })
                .collect::<Vec<_>>();
            log::debug!(
                "[perf] ChangesView rows {range:?} built {:?} ({} items)",
                started.elapsed(),
                built.len()
            );
            built.into_iter()
        };

        let Some(target) = self.commit_section(app) else {
            return Empty::new().finish();
        };
        let root_name = multi_root.then(|| root_name(&target.root));
        let branch = target.branch.as_deref();

        let body = if self.total_count() == 0 {
            Align::new(
                Text::new_inline("No changes", appearance.ui_font_family(), ITEM_FONT_SIZE)
                    .with_color(theme.disabled_ui_text_color().into())
                    .finish(),
            )
            .finish()
        } else {
            Scrollable::vertical(
                self.scroll_state.clone(),
                UniformList::new(self.list_state.clone(), self.rows.len(), build_items)
                    .finish_scrollable(),
                ScrollbarWidth::Auto,
                theme.nonactive_ui_detail().into(),
                theme.active_ui_detail().into(),
                warpui::elements::Fill::None,
            )
            .finish()
        };

        let element = Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(self.render_commit_box(branch, root_name, app))
                .with_child(Expanded::new(1., body).finish())
                .finish(),
        )
        .with_horizontal_padding(8.)
        .with_padding_bottom(12.)
        .finish();
        log::debug!(
            "[perf] ChangesView::render {:?} ({} rows)",
            started.elapsed(),
            self.rows.len()
        );
        element
    }
}

impl ChangesView {
    fn render_commit_box(
        &self,
        branch: Option<&str>,
        root_name: Option<String>,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let dim = theme.disabled_ui_text_color();
        let line_height = self
            .message_editor
            .as_ref(app)
            .line_height(app.font_cache(), appearance);
        let editor = Container::new(
            ConstrainedBox::new(
                Clipped::new(ChildView::new(&self.message_editor).finish()).finish(),
            )
            .with_max_height(line_height * 5.)
            .finish(),
        )
        .with_uniform_padding(6.)
        .with_background(theme.surface_2())
        .with_border(Border::all(1.).with_border_fill(theme.surface_3()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
        .finish();

        let buttons = Flex::row()
            .with_child(Expanded::new(1., ChildView::new(&self.commit_button).finish()).finish())
            .with_child(ChildView::new(&self.push_menu_button).finish())
            .finish();

        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(editor)
            .with_child(Container::new(buttons).with_margin_top(6.).finish());
        if self.push_menu_open {
            column.add_child(self.render_push_item(appearance));
        }
        if let Some(branch) = branch {
            column.add_child(
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_child(
                            Container::new(
                                ConstrainedBox::new(
                                    Icon::GitBranch.to_warpui_icon(dim.into()).finish(),
                                )
                                .with_width(12.)
                                .with_height(12.)
                                .finish(),
                            )
                            .with_margin_right(4.)
                            .finish(),
                        )
                        .with_child(
                            Text::new_inline(
                                match root_name {
                                    Some(name) => format!("{branch} \u{b7} {name}"),
                                    None => branch.to_string(),
                                },
                                appearance.ui_font_family(),
                                BADGE_FONT_SIZE,
                            )
                            .with_color(dim.into())
                            .finish(),
                        )
                        .finish(),
                )
                .with_margin_top(6.)
                .finish(),
            );
        }
        if let Some(error) = &self.error {
            let mut red: ColorU = AnsiColorIdentifier::Red
                .to_ansi_color(&theme.terminal_colors().normal)
                .into();
            red.a = 190;
            column.add_child(
                Container::new(
                    Text::new(error.clone(), appearance.ui_font_family(), BADGE_FONT_SIZE)
                        .with_color(red)
                        .finish(),
                )
                .with_margin_top(4.)
                .finish(),
            );
        }
        Container::new(column.finish())
            .with_padding_top(ITEM_PADDING * 2.)
            .with_padding_bottom(ITEM_PADDING)
            .finish()
    }

    fn render_push_item(&self, appearance: &Appearance) -> Box<dyn Element> {
        Hoverable::new(self.push_item_mouse_state.clone(), |state| {
            let highlight = ItemHighlightState::new(false, state);
            let mut item = Container::new(
                Text::new_inline("Commit & Push", appearance.ui_font_family(), ITEM_FONT_SIZE)
                    .with_color(highlight.text_and_icon_color(appearance))
                    .finish(),
            )
            .with_uniform_padding(ITEM_PADDING)
            .with_margin_top(2.);
            if let Some(background) = highlight.background_color(appearance) {
                item = item.with_background(background);
            }
            item.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(|ctx, _, _| ctx.dispatch_typed_action(ChangesAction::Commit { push: true }))
        .finish()
    }
}

impl TypedActionView for ChangesView {
    type Action = ChangesAction;

    fn handle_action(&mut self, action: &ChangesAction, ctx: &mut ViewContext<Self>) {
        self.error = None;
        match action {
            ChangesAction::Commit { push } => self.commit(*push, ctx),
            ChangesAction::RowClicked(selection) => {
                ctx.focus_self();
                self.select(selection.clone(), ctx);
                Self::open_selection(selection, ctx);
            }
            ChangesAction::SelectPrevious => self.move_selection(false, ctx),
            ChangesAction::SelectNext => self.move_selection(true, ctx),
            ChangesAction::OpenSelected => {
                if let Some(selection) = self.selected.clone() {
                    Self::open_selection(&selection, ctx);
                }
            }
            ChangesAction::OpenSelectedFile => {
                if let Some(selection) = &self.selected {
                    ctx.emit(ChangesEvent::OpenFile(selection.path.clone()));
                }
            }
            ChangesAction::StageSelected => {
                if let Some(Selection { root, group, path }) = self.selected.clone() {
                    self.handle_action(
                        &ChangesAction::Stage {
                            root,
                            path,
                            unstage: group == Group::Staged,
                        },
                        ctx,
                    );
                }
            }
            ChangesAction::DiscardSelected => {
                if let Some(Selection { root, group, path }) = self.selected.clone()
                    && group != Group::Conflicts
                {
                    self.confirm_discard(root, vec![path], group.discard(), ctx);
                }
            }
            ChangesAction::TogglePushMenu => {
                self.push_menu_open = !self.push_menu_open;
                ctx.notify();
            }
            ChangesAction::OpenFile(path) => ctx.emit(ChangesEvent::OpenFile(path.clone())),
            ChangesAction::Stage {
                root,
                path,
                unstage,
            } => {
                let (root, path, unstage) = (root.clone(), path.clone(), *unstage);
                self.run_git(
                    async move { git_stage::stage_file(&root, &path, unstage).await },
                    ctx,
                );
            }
            ChangesAction::Discard {
                root,
                path,
                discard,
            } => self.confirm_discard(root.clone(), vec![path.clone()], *discard, ctx),
            ChangesAction::StageMany {
                root,
                paths,
                unstage,
            } => {
                let (root, paths, unstage) = (root.clone(), paths.clone(), *unstage);
                self.run_git(
                    async move { git_stage::stage_files(&root, &paths, unstage).await },
                    ctx,
                );
            }
            ChangesAction::DiscardMany {
                root,
                paths,
                discard,
            } => self.confirm_discard(root.clone(), paths.clone(), *discard, ctx),
        }
    }
}

impl ChangesView {
    /// Runs a git command, then reloads the list.
    fn run_git(
        &mut self,
        command: impl Future<Output = anyhow::Result<()>> + Send + 'static,
        ctx: &mut ViewContext<Self>,
    ) {
        ctx.spawn(command, |me, result, ctx| {
            if let Err(err) = result {
                log::warn!("Git command from the Changes list failed: {err:#}");
                me.error = Some(format!("{err:#}"));
                ctx.notify();
            }
            me.note_activity(ctx);
        });
    }

    fn run_discard(
        &mut self,
        root: PathBuf,
        paths: Vec<PathBuf>,
        discard: Discard,
        ctx: &mut ViewContext<Self>,
    ) {
        self.run_git(
            async move {
                for path in &paths {
                    git_stage::discard_file(&root, path, discard).await?;
                }
                Ok(())
            },
            ctx,
        );
    }

    fn confirm_discard(
        &mut self,
        root: PathBuf,
        paths: Vec<PathBuf>,
        discard: Discard,
        ctx: &mut ViewContext<Self>,
    ) {
        if discard != Discard::Untracked && *CodeSettings::as_ref(ctx).skip_discard_confirm {
            self.run_discard(root, paths, discard, ctx);
            return;
        }
        let name = match paths.as_slice() {
            [path] => path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default(),
            _ => format!("{} files", paths.len()),
        };
        let message = match discard {
            Discard::Untracked => format!("Delete {name}?"),
            Discard::WorkingTree | Discard::All => format!("Discard changes in {name}?"),
        };
        let handle = ctx.handle();
        let confirm = ModalButton::for_app("Discard", move |app| {
            if let Some(view) = handle.upgrade(app) {
                view.update(app, |view, ctx| view.run_discard(root, paths, discard, ctx));
            }
        });
        let cancel = ModalButton::for_app("Cancel", |_| {});
        let dialog = AlertDialogWithCallbacks::for_app(
            message,
            "This can't be undone.",
            vec![confirm, cancel],
            move |app| {
                if discard != Discard::Untracked {
                    CodeSettings::handle(app).update(app, |settings, ctx| {
                        report_if_error!(settings.skip_discard_confirm.set_value(true, ctx))
                    });
                }
            },
        );
        if cfg!(target_os = "macos") {
            AppContext::show_native_platform_modal(ctx, dialog);
        } else if let Some(workspace) = ctx
            .views_of_type::<Workspace>(ctx.window_id())
            .and_then(|workspaces| workspaces.first().cloned())
        {
            workspace.update(ctx, |workspace, ctx| workspace.show_native_modal(dialog, ctx));
        }
    }
}

/// A small icon button shown on a hovered row.
fn render_row_button(
    icon: Icon,
    action: ChangesAction,
    mouse_state: MouseStateHandle,
    appearance: &Appearance,
) -> Box<dyn Element> {
    Hoverable::new(mouse_state, |state| {
        let highlight = ItemHighlightState::new(false, state);
        let mut button = Container::new(
            ConstrainedBox::new(
                icon.to_warpui_icon(highlight.text_and_icon_color(appearance).into())
                    .finish(),
            )
            .with_width(BUTTON_ICON_SIZE)
            .with_height(BUTTON_ICON_SIZE)
            .finish(),
        )
        .with_uniform_padding(2.)
        .with_margin_left(2.);
        if state.is_hovered() {
            button = button
                .with_background(appearance.theme().surface_3())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)));
        }
        button.finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
    .finish()
}

fn render_agent_dot(
    touch: &Touch,
    mouse_state: MouseStateHandle,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let green = ColorU::from(appearance.theme().terminal_colors().normal.green);
    let tooltip_text = touch.tooltip();
    Hoverable::new(mouse_state, move |state| {
        let dot = Container::new(
            ConstrainedBox::new(
                Rect::new()
                    .with_background_color(green)
                    .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
                    .finish(),
            )
            .with_width(AGENT_DOT_SIZE)
            .with_height(AGENT_DOT_SIZE)
            .finish(),
        )
        .with_margin_right(6.)
        .finish();
        if !state.is_hovered() {
            return dot;
        }
        let tooltip = appearance
            .ui_builder()
            .tool_tip(tooltip_text.clone())
            .build()
            .finish();
        let mut stack = Stack::new().with_child(dot);
        stack.add_positioned_overlay_child(
            tooltip,
            OffsetPositioning::offset_from_parent(
                vec2f(0., 4.),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::BottomMiddle,
                ChildAnchor::TopRight,
            ),
        );
        stack.finish()
    })
    .finish()
}

fn root_name(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| root.display().to_string())
}

/// VS Code's colours for the status letters.
pub(crate) fn status_color(letter: char, appearance: &Appearance) -> ColorU {
    let ansi = match letter {
        'M' => AnsiColorIdentifier::Yellow,
        'A' | 'U' => AnsiColorIdentifier::Green,
        'D' | 'C' => AnsiColorIdentifier::Red,
        'R' => AnsiColorIdentifier::Blue,
        _ => return ItemHighlightState::None.text_and_icon_color(appearance),
    };
    ansi.to_ansi_color(&appearance.theme().terminal_colors().normal)
        .into()
}

fn status_letter(code: char) -> char {
    match code {
        'T' => 'M',
        'C' => 'A',
        other => other,
    }
}

fn make_row(top: &Path, rel: &str, letter: char) -> ChangeRow {
    let path = top.join(rel);
    let rel_path = Path::new(rel);
    ChangeRow {
        letter,
        name: rel_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| rel.to_string()),
        parent: rel_path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        path,
        handles: RowHandles::default(),
        agent: None,
    }
}

async fn load_root(root: PathBuf, trail: Option<Arc<TrailStore>>) -> anyhow::Result<RootChanges> {
    let top = warp_util::git::run_git_command(&root, &["rev-parse", "--show-toplevel"]).await?;
    let top = PathBuf::from(top.trim());
    let output = warp_util::git::run_git_command(
        &root,
        &["status", "--porcelain=v2", "-z", "--untracked-files=all"],
    )
    .await?;
    let mut changes = parse_status(root, &top, &output);
    changes.branch = git_stage::current_branch(&changes.root).await.ok();
    if let Some(trail) = trail {
        let relative = |row: &ChangeRow| {
            row.path
                .strip_prefix(&top)
                .ok()
                .map(|rel| rel.to_string_lossy().to_string())
        };
        let rels: Vec<String> = [
            &changes.conflicts,
            &changes.staged,
            &changes.changes,
            &changes.untracked,
        ]
        .into_iter()
        .flatten()
        .filter_map(relative)
        .collect();
        let touched = agent_touch::touched(&top, &trail, &rels).await;
        for rows in [
            &mut changes.conflicts,
            &mut changes.staged,
            &mut changes.changes,
            &mut changes.untracked,
        ] {
            for row in rows {
                row.agent = relative(row).and_then(|rel| touched.get(&rel).cloned());
            }
        }
    }
    Ok(changes)
}

fn parse_status(root: PathBuf, top: &Path, output: &str) -> RootChanges {
    let mut result = RootChanges {
        root,
        ..Default::default()
    };
    let mut entries = output.split('\0');
    while let Some(entry) = entries.next() {
        let kind = entry.chars().next();
        let (xy, rel) = match kind {
            Some('1') => {
                let mut f = entry.splitn(9, ' ');
                (f.nth(1), f.nth(6))
            }
            Some('2') => {
                let mut f = entry.splitn(10, ' ');
                let parts = (f.nth(1), f.nth(7));
                entries.next();
                parts
            }
            Some('u') => {
                let mut f = entry.splitn(11, ' ');
                (f.nth(1), f.nth(8))
            }
            Some('?') => {
                if let Some(rel) = entry.get(2..) {
                    result.untracked.push(make_row(top, rel, 'U'));
                }
                continue;
            }
            _ => continue,
        };
        let (Some(xy), Some(rel)) = (xy, rel) else {
            continue;
        };
        if kind == Some('u') {
            result.conflicts.push(make_row(top, rel, 'C'));
            continue;
        }
        let mut codes = xy.chars();
        let (x, y) = (codes.next().unwrap_or('.'), codes.next().unwrap_or('.'));
        if x != '.' {
            result.staged.push(make_row(top, rel, status_letter(x)));
        }
        if y != '.' {
            result.changes.push(make_row(top, rel, status_letter(y)));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_groups() {
        let out = "1 M. N... 100644 100644 100644 a b src/a.rs\0\
                   1 .M N... 100644 100644 100644 a b b.rs\0\
                   1 MM N... 100644 100644 100644 a b c d.rs\0\
                   2 R. N... 100644 100644 100644 a b R100 new.rs\0old.rs\0\
                   u UU N... 1 2 3 4 a b c conflict.rs\0\
                   ? u.txt\0";
        let r = parse_status("/r".into(), Path::new("/r"), out);
        assert_eq!(r.staged.len(), 3);
        assert_eq!(r.changes.len(), 2);
        assert_eq!(r.conflicts.len(), 1);
        assert_eq!(r.untracked.len(), 1);
        assert_eq!(r.staged[2].letter, 'R');
        assert_eq!(r.staged[0].parent, "src");
        assert_eq!(r.changes[1].name, "c d.rs");
    }
}
