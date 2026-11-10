use std::path::Path;

use chrono::Utc;
use warp_core::ui::appearance::Appearance;
use warpui::elements::{
    Align, ChildView, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Flex,
    MouseStateHandle, ParentElement as _, Radius,
};
use warpui::keymap::EditableBinding;
use warpui::platform::Cursor;
use warpui::ui_components::button::ButtonVariant;
use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui::{
    AppContext, Element, Entity, ModelHandle, SingletonEntity as _, TypedActionView, View,
    ViewContext, ViewHandle,
};

use crate::editor::{EditorView, Event as EditorEvent, SingleLineEditorOptions};
use crate::pane_group::focus_state::PaneFocusHandle;
use crate::pane_group::pane::view;
use crate::pane_group::{BackingView, PaneConfiguration, PaneEvent};
use crate::projects::{ProjectId, ProjectsModel, format_last_opened};
use crate::util::bindings::{BindingGroup, CustomAction};
use crate::workspace::WorkspaceAction;

const PICKER_WIDTH: f32 = 480.;
const RECENT_LIMIT: usize = 8;

pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;

    app.register_editable_bindings([EditableBinding::new(
        "workspace:new_tab",
        "Terminal session",
        GetStartedAction::TerminalSession,
    )
    .with_context_predicate(id!("GetStartedView"))
    .with_group(BindingGroup::Terminal.as_str())
    .with_custom_action(CustomAction::NewTab)]);
}

struct RecentProject {
    id: ProjectId,
    label: String,
    mouse_state: MouseStateHandle,
}

pub struct GetStartedView {
    pane_configuration: ModelHandle<PaneConfiguration>,
    focus_handle: Option<PaneFocusHandle>,
    recent: Vec<RecentProject>,
    pr_editor: ViewHandle<EditorView>,
    open_folder_button: MouseStateHandle,
    terminal_session_button: MouseStateHandle,
}

impl GetStartedView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let pane_configuration = ctx.add_model(|_ctx| PaneConfiguration::new("Coconut"));
        let pr_editor = ctx.add_typed_action_view(|ctx| {
            let mut editor = EditorView::single_line(SingleLineEditorOptions::default(), ctx);
            editor.set_placeholder_text("Open PR URL", ctx);
            editor
        });
        ctx.subscribe_to_view(&pr_editor, |me, _, event, ctx| {
            if matches!(event, EditorEvent::Enter) {
                me.open_pr(ctx);
            }
        });
        ctx.subscribe_to_model(&ProjectsModel::handle(ctx), |me, _, _, ctx| {
            me.refresh_recent(ctx);
        });

        let mut view = Self {
            pane_configuration,
            focus_handle: None,
            recent: Vec::new(),
            pr_editor,
            open_folder_button: Default::default(),
            terminal_session_button: Default::default(),
        };
        view.refresh_recent(ctx);
        view
    }

    fn refresh_recent(&mut self, ctx: &mut ViewContext<Self>) {
        let model = ProjectsModel::as_ref(ctx);
        let now = Utc::now();
        self.recent = model
            .projects_by_last_opened()
            .into_iter()
            .filter(|(_, config)| !config.is_review())
            .take(RECENT_LIMIT)
            .map(|(id, config)| {
                let branch = config.primary_root().and_then(current_branch);
                let opened = model
                    .last_opened(id)
                    .map_or_else(|| "never opened".to_string(), |at| format_last_opened(at, now));
                let mut parts = vec![config.name.clone(), config.role.label().to_string()];
                parts.extend(branch);
                parts.push(opened);
                RecentProject {
                    id: id.clone(),
                    label: parts.join("  ·  "),
                    mouse_state: Default::default(),
                }
            })
            .collect();
        ctx.notify();
    }

    fn open_pr(&mut self, ctx: &mut ViewContext<Self>) {
        let url = self.pr_editor.as_ref(ctx).buffer_text(ctx);
        let url = url.trim();
        if url.is_empty() {
            return;
        }
        ctx.dispatch_typed_action(&WorkspaceAction::OpenReview(url.to_string()));
        self.close(ctx);
    }

    pub fn pane_configuration(&self) -> ModelHandle<PaneConfiguration> {
        self.pane_configuration.clone()
    }

    fn row(
        &self,
        label: String,
        mouse_state: MouseStateHandle,
        action: GetStartedAction,
        app: &AppContext,
    ) -> Box<dyn Element> {
        Container::new(
            Appearance::as_ref(app)
                .ui_builder()
                .button(ButtonVariant::Text, mouse_state)
                .with_text_label(label)
                .with_style(UiComponentStyles {
                    padding: Some(Coords::uniform(8.)),
                    ..Default::default()
                })
                .build()
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
                .with_cursor(Cursor::PointingHand)
                .finish(),
        )
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
        .finish()
    }

    fn heading(&self, text: &str, app: &AppContext) -> Box<dyn Element> {
        Container::new(
            Appearance::as_ref(app)
                .ui_builder()
                .paragraph(text.to_string())
                .with_style(UiComponentStyles {
                    font_size: Some(12.),
                    ..Default::default()
                })
                .build()
                .finish(),
        )
        .with_margin_top(16.)
        .with_margin_bottom(4.)
        .finish()
    }

    fn render_main_content(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(
                appearance
                    .ui_builder()
                    .paragraph("Coconut".to_string())
                    .with_style(UiComponentStyles {
                        font_size: Some(20.),
                        ..Default::default()
                    })
                    .build()
                    .finish(),
            );

        if !self.recent.is_empty() {
            column.add_child(self.heading("Recent projects", app));
            for project in &self.recent {
                column.add_child(self.row(
                    project.label.clone(),
                    project.mouse_state.clone(),
                    GetStartedAction::OpenProject(project.id.clone()),
                    app,
                ));
            }
        }

        column.add_child(self.heading("Start", app));
        column.add_child(self.row(
            "Open folder".to_string(),
            self.open_folder_button.clone(),
            GetStartedAction::OpenFolder,
            app,
        ));
        column.add_child(
            Container::new(ChildView::new(&self.pr_editor).finish())
                .with_uniform_padding(8.)
                .finish(),
        );
        column.add_child(self.row(
            "Terminal".to_string(),
            self.terminal_session_button.clone(),
            GetStartedAction::TerminalSession,
            app,
        ));

        ConstrainedBox::new(column.finish())
            .with_max_width(PICKER_WIDTH)
            .finish()
    }
}

fn current_branch(root: &Path) -> Option<String> {
    let head = std::fs::read_to_string(root.join(".git/HEAD")).ok()?;
    head.trim().strip_prefix("ref: refs/heads/").map(str::to_string)
}

impl Entity for GetStartedView {
    type Event = PaneEvent;
}

#[derive(Clone, Debug)]
pub enum GetStartedAction {
    TerminalSession,
    OpenFolder,
    OpenProject(ProjectId),
}

impl TypedActionView for GetStartedView {
    type Action = GetStartedAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            GetStartedAction::TerminalSession => {
                ctx.dispatch_typed_action(&WorkspaceAction::AddTerminalTab {
                    hide_homepage: true,
                });
                self.close(ctx);
            }
            GetStartedAction::OpenFolder => {
                ctx.dispatch_typed_action(&WorkspaceAction::NewProject);
            }
            GetStartedAction::OpenProject(id) => {
                ctx.dispatch_typed_action(&WorkspaceAction::OpenProject(id.clone()));
                self.close(ctx);
            }
        }
    }
}

impl View for GetStartedView {
    fn ui_name() -> &'static str {
        "GetStartedView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        Align::new(self.render_main_content(app)).finish()
    }
}

impl BackingView for GetStartedView {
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
        ctx.focus(&self.pr_editor);
    }

    fn render_header_content(
        &self,
        _ctx: &view::HeaderRenderContext,
        _app: &AppContext,
    ) -> view::HeaderContent {
        view::HeaderContent::simple("Coconut")
    }

    fn set_focus_handle(&mut self, focus_handle: PaneFocusHandle, _ctx: &mut ViewContext<Self>) {
        self.focus_handle = Some(focus_handle);
    }
}
