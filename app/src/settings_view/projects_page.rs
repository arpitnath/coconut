use std::path::PathBuf;

use chrono::Utc;
use pathfinder_geometry::vector::vec2f;
use warp_core::ui::theme::Fill;
use warp_util::path::user_friendly_path;
use warpui::elements::{
    Align, ChildAnchor, ChildView, Container, CrossAxisAlignment, Element, Expanded, Flex,
    MouseStateHandle, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, Stack,
    Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::{FixedBinding, Keystroke};
use warpui::ui_components::button::ButtonVariant;
use warpui::ui_components::components::{UiComponent, UiComponentStyles};
use warpui::{AppContext, Entity, SingletonEntity, TypedActionView, View, ViewContext, ViewHandle};

use super::SettingsSection;
use super::settings_page::{
    MatchData, PageType, SettingsPageEvent, SettingsPageMeta, SettingsPageViewHandle,
    SettingsWidget,
};
use crate::appearance::Appearance;
use crate::projects::{ProjectId, ProjectsModel, Role, format_last_opened};
use crate::ui_components::dialog::{Dialog, dialog_styles};
use crate::view_components::action_button::{
    ActionButton, DangerPrimaryTheme, KeystrokeSource, NakedTheme,
};
use crate::workspace::WorkspaceAction;

const DIALOG_WIDTH: f32 = 460.;

pub(crate) fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;

    app.register_fixed_bindings([
        FixedBinding::new(
            "escape",
            DeleteProjectDialogAction::Cancel,
            id!(DeleteProjectDialog::ui_name()),
        ),
        FixedBinding::new(
            "enter",
            DeleteProjectDialogAction::Confirm,
            id!(DeleteProjectDialog::ui_name()),
        ),
    ]);
}

struct ProjectRow {
    id: ProjectId,
    name: String,
    roots: Vec<PathBuf>,
    role: Role,
    last_opened: Option<String>,
    path: PathBuf,
    open_mouse_state: MouseStateHandle,
    open_in_new_window_mouse_state: MouseStateHandle,
    reveal_mouse_state: MouseStateHandle,
    delete_mouse_state: MouseStateHandle,
}

/// Settings page listing saved projects with open, reveal and delete.
pub struct ProjectsPageView {
    page: PageType<Self>,
    rows: Vec<ProjectRow>,
    delete_dialog: ViewHandle<DeleteProjectDialog>,
    pending_delete: Option<ProjectId>,
}

#[derive(Clone, Debug)]
pub enum ProjectsPageAction {
    Delete(ProjectId),
}

impl ProjectsPageView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        ctx.observe(&ProjectsModel::handle(ctx), |me, _, ctx| {
            me.rows = Self::rows(ctx);
            ctx.notify();
        });
        let delete_dialog = ctx.add_typed_action_view(DeleteProjectDialog::new);
        ctx.subscribe_to_view(&delete_dialog, |me, _, event, ctx| {
            let pending = me.pending_delete.take();
            if let (DeleteProjectDialogEvent::Confirm, Some(id)) = (event, pending)
                && let Err(err) =
                    ProjectsModel::handle(ctx).update(ctx, |model, ctx| model.delete(&id, ctx))
            {
                log::warn!("Failed to delete project {}: {err:#}", id.as_str());
            }
            ctx.notify();
        });
        Self {
            page: PageType::new_monolith(ProjectsWidget, Some("Projects"), false),
            rows: Self::rows(ctx),
            delete_dialog,
            pending_delete: None,
        }
    }

    fn rows(app: &AppContext) -> Vec<ProjectRow> {
        let dir = ProjectsModel::config_dir(app);
        let model = ProjectsModel::as_ref(app);
        let now = Utc::now();
        model
            .projects_by_last_opened()
            .into_iter()
            .map(|(id, config)| ProjectRow {
                id: id.clone(),
                name: config.name.clone(),
                roots: config.roots.clone(),
                role: config.role,
                last_opened: model
                    .last_opened(id)
                    .map(|then| format!("Opened {}", format_last_opened(then, now))),
                path: dir.join(format!("{}.toml", id.as_str())),
                open_mouse_state: Default::default(),
                open_in_new_window_mouse_state: Default::default(),
                reveal_mouse_state: Default::default(),
                delete_mouse_state: Default::default(),
            })
            .collect()
    }
}

impl Entity for ProjectsPageView {
    type Event = SettingsPageEvent;
}

impl View for ProjectsPageView {
    fn ui_name() -> &'static str {
        "ProjectsPage"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let page = self.page.render(self, app);
        if self.pending_delete.is_none() {
            return page;
        }
        let mut stack = Stack::new();
        stack.add_child(page);
        stack.add_child(ChildView::new(&self.delete_dialog).finish());
        stack.finish()
    }
}

impl TypedActionView for ProjectsPageView {
    type Action = ProjectsPageAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            ProjectsPageAction::Delete(id) => {
                let Some(name) = ProjectsModel::as_ref(ctx).get(id).map(|c| c.name.clone()) else {
                    return;
                };
                self.pending_delete = Some(id.clone());
                self.delete_dialog
                    .update(ctx, |dialog, _| dialog.project_name = name);
                ctx.focus(&self.delete_dialog);
                ctx.notify();
            }
        }
    }
}

struct ProjectsWidget;

impl ProjectsWidget {
    fn button(
        label: &str,
        variant: ButtonVariant,
        mouse_state: MouseStateHandle,
        appearance: &Appearance,
    ) -> warpui::elements::Hoverable {
        appearance
            .ui_builder()
            .button(variant, mouse_state)
            .with_text_label(label.to_string())
            .build()
    }

    fn render_row(row: &ProjectRow, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let home = dirs::home_dir();
        let home = home.as_ref().and_then(|home| home.to_str());
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let sub_color = theme.sub_text_color(theme.background());

        let mut details = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(
                Text::new_inline(row.name.clone(), font, size + 1.)
                    .with_color(theme.main_text_color(theme.background()).into())
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
            );
        for root in &row.roots {
            details.add_child(
                Text::new_inline(
                    user_friendly_path(&root.to_string_lossy(), home).into_owned(),
                    font,
                    size,
                )
                .with_color(sub_color.into())
                .finish(),
            );
        }
        let role = match &row.last_opened {
            Some(last_opened) => format!("{} · {last_opened}", row.role.label()),
            None => row.role.label().to_string(),
        };
        details.add_child(
            Text::new_inline(role, font, size)
                .with_color(sub_color.into())
                .finish(),
        );

        let id = row.id.clone();
        let open = Self::button(
            "Open",
            ButtonVariant::Secondary,
            row.open_mouse_state.clone(),
            appearance,
        )
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(WorkspaceAction::OpenProject(id.clone()))
        })
        .finish();
        let id = row.id.clone();
        let open_in_new_window = Self::button(
            "Open in new window",
            ButtonVariant::Secondary,
            row.open_in_new_window_mouse_state.clone(),
            appearance,
        )
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(WorkspaceAction::OpenProjectInNewWindow(id.clone()))
        })
        .finish();
        let path = row.path.clone();
        let reveal = Self::button(
            "Reveal",
            ButtonVariant::Secondary,
            row.reveal_mouse_state.clone(),
            appearance,
        )
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(WorkspaceAction::OpenFileInNewTab {
                full_path: path.clone(),
                line_and_column: None,
            })
        })
        .finish();
        let id = row.id.clone();
        let delete = Self::button(
            "Delete",
            ButtonVariant::Warn,
            row.delete_mouse_state.clone(),
            appearance,
        )
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(ProjectsPageAction::Delete(id.clone()))
        })
        .finish();

        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.)
                .with_child(Expanded::new(1., details.finish()).finish())
                .with_child(open)
                .with_child(open_in_new_window)
                .with_child(reveal)
                .with_child(delete)
                .finish(),
        )
        .with_padding_top(8.)
        .with_padding_bottom(8.)
        .finish()
    }
}

impl SettingsWidget for ProjectsWidget {
    type View = ProjectsPageView;

    fn search_terms(&self) -> &str {
        "projects project roots role delete reveal open new window"
    }

    fn render(
        &self,
        view: &ProjectsPageView,
        appearance: &Appearance,
        _app: &AppContext,
    ) -> Box<dyn Element> {
        if view.rows.is_empty() {
            return appearance
                .ui_builder()
                .span("No projects yet. Create one from the + menu with New project.".to_string())
                .with_soft_wrap()
                .build()
                .finish();
        }
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for row in &view.rows {
            column.add_child(Self::render_row(row, appearance));
        }
        column.finish()
    }
}

impl SettingsPageMeta for ProjectsPageView {
    fn section() -> SettingsSection {
        SettingsSection::Projects
    }

    fn should_render(&self, _ctx: &AppContext) -> bool {
        true
    }

    fn update_filter(&mut self, query: &str, ctx: &mut ViewContext<Self>) -> MatchData {
        self.page.update_filter(query, ctx)
    }

    fn scroll_to_widget(&mut self, widget_id: &'static str) {
        self.page.scroll_to_widget(widget_id)
    }

    fn clear_highlighted_widget(&mut self) {
        self.page.clear_highlighted_widget();
    }
}

impl From<ViewHandle<ProjectsPageView>> for SettingsPageViewHandle {
    fn from(view_handle: ViewHandle<ProjectsPageView>) -> Self {
        SettingsPageViewHandle::Projects(view_handle)
    }
}

enum DeleteProjectDialogEvent {
    Confirm,
    Cancel,
}

#[derive(Debug)]
enum DeleteProjectDialogAction {
    Confirm,
    Cancel,
}

struct DeleteProjectDialog {
    cancel_button: ViewHandle<ActionButton>,
    confirm_button: ViewHandle<ActionButton>,
    project_name: String,
}

impl DeleteProjectDialog {
    fn new(ctx: &mut ViewContext<Self>) -> Self {
        let cancel_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Cancel", NakedTheme).on_click(|ctx| {
                ctx.dispatch_typed_action(DeleteProjectDialogAction::Cancel);
            })
        });
        let enter_keystroke = Keystroke::parse("enter").expect("Valid keystroke");
        let confirm_button = ctx.add_typed_action_view(|ctx| {
            ActionButton::new("Delete", DangerPrimaryTheme)
                .with_keybinding(KeystrokeSource::Fixed(enter_keystroke), ctx)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(DeleteProjectDialogAction::Confirm);
                })
        });
        Self {
            cancel_button,
            confirm_button,
            project_name: String::new(),
        }
    }
}

impl Entity for DeleteProjectDialog {
    type Event = DeleteProjectDialogEvent;
}

impl View for DeleteProjectDialog {
    fn ui_name() -> &'static str {
        "DeleteProjectDialog"
    }

    fn on_focus(&mut self, _focus_ctx: &warpui::FocusContext, ctx: &mut ViewContext<Self>) {
        ctx.focus_self();
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let cancel_button = Container::new(ChildView::new(&self.cancel_button).finish())
            .with_margin_right(12.)
            .finish();
        let dialog = Dialog::new(
            format!("Delete project {}?", self.project_name),
            Some("Its config file is removed; the repository is untouched.".into()),
            UiComponentStyles {
                width: Some(DIALOG_WIDTH),
                ..dialog_styles(appearance)
            },
        )
        .with_bottom_row_child(cancel_button)
        .with_bottom_row_child(ChildView::new(&self.confirm_button).finish())
        .build()
        .finish();

        let mut stack = Stack::new();
        stack.add_positioned_child(
            dialog,
            OffsetPositioning::offset_from_parent(
                vec2f(0., 0.),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::Center,
                ChildAnchor::Center,
            ),
        );
        Container::new(Align::new(stack.finish()).finish())
            .with_background_color(Fill::blur().into())
            .with_corner_radius(app.windows().window_corner_radius())
            .finish()
    }
}

impl TypedActionView for DeleteProjectDialog {
    type Action = DeleteProjectDialogAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            DeleteProjectDialogAction::Confirm => ctx.emit(DeleteProjectDialogEvent::Confirm),
            DeleteProjectDialogAction::Cancel => ctx.emit(DeleteProjectDialogEvent::Cancel),
        }
    }
}
