use std::path::{Path, PathBuf};

use warp_util::path::user_friendly_path;
use warpui::elements::{
    Border, ChildView, Container, CornerRadius, CrossAxisAlignment, Element, Expanded,
    Fill as ElementFill, Flex, Hoverable, MainAxisAlignment, MainAxisSize, MouseStateHandle,
    Padding, ParentElement, Radius, Text,
};
use warpui::fonts::Weight;
use warpui::platform::{Cursor, FilePickerConfiguration};
use warpui::ui_components::button::ButtonVariant;
use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui::{AppContext, Entity, SingletonEntity, TypedActionView, View, ViewContext, ViewHandle};

use super::config::{ProjectConfig, Role, slugify};
use super::{ProjectId, ProjectsModel};
use crate::code::lsp_workspace::PersistedWorkspace;
use crate::appearance::Appearance;
use crate::workspace::WorkspaceAction;
use crate::editor::{EditorView, Event as EditorEvent, SingleLineEditorOptions};
use crate::tab_configs::repo_picker::{RepoPicker, RepoPickerEvent};
use crate::ui_components::blended_colors;

const SECTION_GAP: f32 = 16.;
const LABEL_GAP: f32 = 4.;
const HORIZONTAL_PADDING: f32 = 24.;

/// Body of the "New project" modal: name, roots and role.
pub struct NewProjectModal {
    name_editor: ViewHandle<EditorView>,
    /// A pull request to review; shown for the review role and opened as a review instead of a
    /// project when filled.
    pr_editor: ViewHandle<EditorView>,
    repo_picker: ViewHandle<RepoPicker>,
    primary_root: Option<PathBuf>,
    extra_roots: Vec<PathBuf>,
    role: Role,
    role_mouse_states: [MouseStateHandle; 3],
    add_root_mouse_state: MouseStateHandle,
    cancel_mouse_state: MouseStateHandle,
    create_mouse_state: MouseStateHandle,
}

pub enum NewProjectModalEvent {
    Close,
    Create(ProjectConfig),
}

#[derive(Clone, Debug)]
pub enum NewProjectModalAction {
    SelectRole(Role),
    AddRoot,
    PrimaryRootPicked(PathBuf),
    ExtraRootPicked(PathBuf),
    Cancel,
    Create,
}

impl NewProjectModal {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let name_editor = ctx.add_typed_action_view(|ctx| {
            let mut editor = EditorView::single_line(SingleLineEditorOptions::default(), ctx);
            editor.set_placeholder_text("Project name", ctx);
            editor
        });
        ctx.subscribe_to_view(&name_editor, |me, _, event, ctx| match event {
            EditorEvent::Enter => me.create(ctx),
            EditorEvent::Escape => ctx.emit(NewProjectModalEvent::Close),
            EditorEvent::Edited(_) => ctx.notify(),
            _ => {}
        });
        let pr_editor = ctx.add_typed_action_view(|ctx| {
            let mut editor = EditorView::single_line(SingleLineEditorOptions::default(), ctx);
            editor.set_placeholder_text("https://github.com/owner/repo/pull/123", ctx);
            editor
        });
        ctx.subscribe_to_view(&pr_editor, |me, _, event, ctx| match event {
            EditorEvent::Enter => me.create(ctx),
            EditorEvent::Escape => ctx.emit(NewProjectModalEvent::Close),
            EditorEvent::Edited(_) => ctx.notify(),
            _ => {}
        });
        Self {
            name_editor,
            pr_editor,
            repo_picker: Self::build_repo_picker(None, ctx),
            primary_root: None,
            extra_roots: Vec::new(),
            role: Role::default(),
            role_mouse_states: Default::default(),
            add_root_mouse_state: Default::default(),
            cancel_mouse_state: Default::default(),
            create_mouse_state: Default::default(),
        }
    }

    fn build_repo_picker(
        default: Option<String>,
        ctx: &mut ViewContext<Self>,
    ) -> ViewHandle<RepoPicker> {
        let picker = ctx.add_typed_action_view(|ctx| RepoPicker::new(default, ctx));
        ctx.subscribe_to_view(&picker, |me, _, event, ctx| match event {
            RepoPickerEvent::Selected(path) => me.set_primary_root(PathBuf::from(path), ctx),
            RepoPickerEvent::RequestAddRepo => Self::pick_folder(true, ctx),
        });
        picker
    }

    /// Resets the form, preselecting `cwd` as the primary root.
    pub fn on_open(&mut self, cwd: Option<PathBuf>, ctx: &mut ViewContext<Self>) {
        self.extra_roots.clear();
        self.role = Role::default();
        self.primary_root = None;
        self.name_editor.update(ctx, |editor, ctx| {
            editor.clear_buffer_and_reset_undo_stack(ctx)
        });
        self.pr_editor.update(ctx, |editor, ctx| {
            editor.clear_buffer_and_reset_undo_stack(ctx)
        });
        let default = cwd.as_ref().map(|path| path.to_string_lossy().into_owned());
        self.repo_picker = Self::build_repo_picker(default, ctx);
        if let Some(cwd) = cwd {
            self.set_primary_root(cwd, ctx);
        }
        ctx.focus(&self.name_editor);
        ctx.notify();
    }

    fn set_primary_root(&mut self, root: PathBuf, ctx: &mut ViewContext<Self>) {
        let folder_name = |path: &PathBuf| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let current_name = self.name_editor.as_ref(ctx).buffer_text(ctx);
        let name_is_derived = current_name.trim().is_empty()
            || self.primary_root.as_ref().map(folder_name) == Some(current_name);
        if name_is_derived {
            let name = folder_name(&root);
            self.name_editor
                .update(ctx, |editor, ctx| editor.set_buffer_text(&name, ctx));
        }
        self.primary_root = Some(root);
        ctx.notify();
    }

    fn pick_folder(primary: bool, ctx: &mut ViewContext<Self>) {
        ctx.open_file_picker(
            move |result, ctx| {
                let Some(path) = result.ok().and_then(|paths| paths.into_iter().next()) else {
                    return;
                };
                let path = PathBuf::from(path);
                let action = if primary {
                    NewProjectModalAction::PrimaryRootPicked(path)
                } else {
                    NewProjectModalAction::ExtraRootPicked(path)
                };
                ctx.dispatch_typed_action(&action);
            },
            FilePickerConfiguration::new().folders_only(),
        );
    }

    fn name(&self, app: &AppContext) -> String {
        self.name_editor
            .as_ref(app)
            .buffer_text(app)
            .trim()
            .to_string()
    }

    fn pr_url(&self, app: &AppContext) -> Option<String> {
        if self.role != Role::Review {
            return None;
        }
        let url = self.pr_editor.as_ref(app).buffer_text(app).trim().to_string();
        (!url.is_empty()).then_some(url)
    }

    fn validation_error(&self, app: &AppContext) -> Option<String> {
        if self.pr_url(app).is_some() {
            return None;
        }
        let config_dir = ProjectsModel::config_dir(app);
        let projects = ProjectsModel::as_ref(app);
        validation_error(&self.name(app), self.primary_root.as_deref(), |slug| {
            projects.get(&ProjectId(slug.to_string())).is_some()
                || config_dir.join(format!("{slug}.toml")).exists()
        })
    }

    fn config(&self, app: &AppContext) -> Option<ProjectConfig> {
        if self.validation_error(app).is_some() {
            return None;
        }
        let name = self.name(app);
        let primary = self.primary_root.clone()?;
        let roots = std::iter::once(primary)
            .chain(self.extra_roots.iter().cloned())
            .collect();
        Some(ProjectConfig::new(name, roots, self.role))
    }

    fn create(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(url) = self.pr_url(ctx) {
            ctx.dispatch_typed_action(&WorkspaceAction::OpenReview(url));
            ctx.emit(NewProjectModalEvent::Close);
            return;
        }
        if let Some(config) = self.config(ctx) {
            ctx.emit(NewProjectModalEvent::Create(config));
        }
    }

    fn label(text: &str, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        Container::new(
            Text::new_inline(
                text.to_string(),
                appearance.ui_font_family(),
                appearance.ui_font_size(),
            )
            .with_color(theme.sub_text_color(theme.background()).into())
            .finish(),
        )
        .with_margin_bottom(LABEL_GAP)
        .finish()
    }

    fn render_roles(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let mut row = Flex::row().with_spacing(8.);
        for (role, mouse_state) in Role::ALL.into_iter().zip(&self.role_mouse_states) {
            let selected = role == self.role;
            let (text_color, border_color) = if selected {
                (
                    blended_colors::text_main(theme, theme.background()),
                    theme.accent().into_solid(),
                )
            } else {
                (
                    blended_colors::text_sub(theme, theme.background()),
                    blended_colors::neutral_4(theme),
                )
            };
            let description_color = blended_colors::text_sub(theme, theme.background());
            let pill = Hoverable::new(mouse_state.clone(), move |_| {
                let mut pill = Container::new(
                    Flex::row()
                        .with_main_axis_size(MainAxisSize::Max)
                        .with_main_axis_alignment(MainAxisAlignment::Center)
                        .with_constrain_horizontal_bounds_to_parent(true)
                        .with_child(
                            Flex::column()
                                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                                .with_child(
                                    Text::new_inline(
                                        role.label().to_string(),
                                        appearance.ui_font_family(),
                                        14.,
                                    )
                                    .with_color(text_color)
                                    .finish(),
                                )
                                .with_child(
                                    Container::new(
                                        Text::new(
                                            role.description().to_string(),
                                            appearance.ui_font_family(),
                                            11.,
                                        )
                                        .with_color(description_color)
                                        .with_clip(warpui::text_layout::ClipConfig::end())
                                        .finish(),
                                    )
                                    .with_margin_top(2.)
                                    .finish(),
                                )
                                .finish(),
                        )
                        .finish(),
                )
                .with_vertical_padding(8.)
                .with_horizontal_padding(6.)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                .with_border(Border::all(1.).with_border_color(border_color));
                if selected {
                    pill = pill.with_background(blended_colors::accent_overlay_1(theme));
                }
                pill.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(NewProjectModalAction::SelectRole(role));
            })
            .finish();
            row.add_child(Expanded::new(1., pill).finish());
        }
        row.finish()
    }

    fn text_button(
        &self,
        label: &str,
        mouse_state: MouseStateHandle,
        action: Option<NewProjectModalAction>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let color = if action.is_some() {
            theme.main_text_color(theme.background())
        } else {
            theme.disabled_text_color(theme.background())
        };
        let button = appearance
            .ui_builder()
            .button(ButtonVariant::Text, mouse_state)
            .with_text_label(label.to_string())
            .with_style(UiComponentStyles {
                font_size: Some(appearance.ui_font_size() + 2.),
                font_weight: Some(Weight::Semibold),
                font_color: Some(color.into()),
                height: Some(32.),
                padding: Some(Coords::uniform(0.).left(12.).right(12.)),
                background: Some(ElementFill::None),
                border_width: Some(0.),
                ..Default::default()
            })
            .build();
        match action {
            Some(action) => button
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
                .finish(),
            None => button.disable().finish(),
        }
    }
}

impl Entity for NewProjectModal {
    type Event = NewProjectModalEvent;
}

impl View for NewProjectModal {
    fn ui_name() -> &'static str {
        "NewProjectModal"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let home = dirs::home_dir();
        let home = home.as_ref().and_then(|home| home.to_str());

        let mut body = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        // A review takes its name and checkout from the pull request.
        let project_fields = self.role != Role::Review;
        if project_fields {
            body.add_child(Self::label("Name", appearance));
            body.add_child(ChildView::new(&self.name_editor).finish());
            body.add_child(
                Container::new(Self::label("Roots", appearance))
                    .with_margin_top(SECTION_GAP)
                    .finish(),
            );
            body.add_child(ChildView::new(&self.repo_picker).finish());
        }
        for root in self.extra_roots.iter().filter(|_| project_fields) {
            body.add_child(
                Container::new(
                    Text::new_inline(
                        user_friendly_path(&root.to_string_lossy(), home).into_owned(),
                        appearance.ui_font_family(),
                        appearance.ui_font_size(),
                    )
                    .with_color(theme.main_text_color(theme.background()).into())
                    .finish(),
                )
                .with_margin_top(LABEL_GAP)
                .finish(),
            );
        }
        if project_fields {
            body.add_child(
                Container::new(self.text_button(
                    "+ Add root",
                    self.add_root_mouse_state.clone(),
                    Some(NewProjectModalAction::AddRoot),
                    appearance,
                ))
                .with_margin_top(LABEL_GAP)
                .finish(),
            );
        }
        body.add_child(
            Container::new(Self::label("Role", appearance))
                .with_margin_top(if project_fields { SECTION_GAP } else { 0. })
                .finish(),
        );
        body.add_child(self.render_roles(appearance));
        if self.role == Role::Review {
            body.add_child(
                Container::new(Self::label("Pull request to review", appearance))
                    .with_margin_top(SECTION_GAP)
                    .finish(),
            );
            body.add_child(ChildView::new(&self.pr_editor).finish());
        }
        if let Some(error) = self.validation_error(app) {
            body.add_child(
                Container::new(
                    Text::new(
                        error,
                        appearance.ui_font_family(),
                        appearance.ui_font_size(),
                    )
                    .with_color(theme.ui_error_color())
                    .finish(),
                )
                .with_margin_top(SECTION_GAP)
                .finish(),
            );
        }

        let footer = Container::new(
            Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_main_axis_alignment(MainAxisAlignment::End)
                .with_spacing(8.)
                .with_child(self.text_button(
                    "Cancel",
                    self.cancel_mouse_state.clone(),
                    Some(NewProjectModalAction::Cancel),
                    appearance,
                ))
                .with_child(self.text_button(
                    "Create",
                    self.create_mouse_state.clone(),
                    self.config(app).map(|_| NewProjectModalAction::Create),
                    appearance,
                ))
                .finish(),
        )
        .with_padding(
            Padding::uniform(12.)
                .with_left(HORIZONTAL_PADDING)
                .with_right(HORIZONTAL_PADDING),
        )
        .with_border(Border::top(1.).with_border_fill(theme.outline()))
        .finish();

        Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(body.finish())
                    .with_padding(
                        Padding::uniform(0.)
                            .with_left(HORIZONTAL_PADDING)
                            .with_right(HORIZONTAL_PADDING)
                            .with_bottom(SECTION_GAP),
                    )
                    .finish(),
            )
            .with_child(footer)
            .finish()
    }
}

impl TypedActionView for NewProjectModal {
    type Action = NewProjectModalAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            NewProjectModalAction::SelectRole(role) => {
                self.role = *role;
                ctx.notify();
            }
            NewProjectModalAction::AddRoot => Self::pick_folder(false, ctx),
            NewProjectModalAction::PrimaryRootPicked(path) => {
                PersistedWorkspace::handle(ctx).update(ctx, |persisted, ctx| {
                    persisted.user_added_workspace(path.clone(), ctx);
                });
                self.repo_picker.update(ctx, |picker, ctx| {
                    picker.refresh_and_select(path.clone(), ctx)
                });
                self.set_primary_root(path.clone(), ctx);
            }
            NewProjectModalAction::ExtraRootPicked(path) => {
                if self.primary_root.as_ref() != Some(path) && !self.extra_roots.contains(path) {
                    self.extra_roots.push(path.clone());
                }
                ctx.notify();
            }
            NewProjectModalAction::Cancel => ctx.emit(NewProjectModalEvent::Close),
            NewProjectModalAction::Create => self.create(ctx),
        }
    }
}

/// Why the form cannot be submitted yet, or `None` when it can.
fn validation_error(
    name: &str,
    primary_root: Option<&Path>,
    slug_taken: impl Fn(&str) -> bool,
) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return Some("Enter a project name".to_string());
    }
    let Some(root) = primary_root else {
        return Some("Pick a primary root".to_string());
    };
    if !root.is_dir() {
        return Some(format!("{} is not a directory", root.display()));
    }
    let slug = slugify(name);
    slug_taken(&slug).then(|| format!("A project with the id \"{slug}\" already exists"))
}

#[cfg(test)]
#[path = "new_project_modal_tests.rs"]
mod tests;
