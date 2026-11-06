use std::cell::RefCell;
use std::collections::HashMap;

use pathfinder_color::ColorU;
use warpui::elements::{
    ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Element, Flex, Hoverable,
    MainAxisSize, MouseStateHandle, ParentElement, Radius, Rect, Shrinkable, Text,
};
use warpui::platform::Cursor;
use warpui::{AppContext, SingletonEntity, ViewContext};

use super::{TabBarSlot, Workspace};
use crate::appearance::Appearance;
use crate::context_chips::display_chip::GitLineChanges;
use crate::projects::{ProjectsModel, Role};
use crate::tab::ViewKind;
use crate::themes::theme::color::internal_colors;
use crate::workspace::WorkspaceAction;
use crate::workspace::tab_group::TabGroupId;

const RAIL_WIDTH: f32 = 176.;
const VIEWS: [(ViewKind, &str); 3] = [
    (ViewKind::Terminal, "Terminal"),
    (ViewKind::Editor, "Editor"),
    (ViewKind::Review, "Review"),
];

#[derive(Default)]
pub struct ProjectRailState {
    handles: RefCell<HashMap<String, MouseStateHandle>>,
}

impl ProjectRailState {
    fn handle(&self, key: &str) -> MouseStateHandle {
        self.handles
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }
}

fn role_color(role: Role) -> ColorU {
    match role {
        Role::Develop => ColorU::new(97, 160, 235, 255),
        Role::Review => ColorU::new(176, 128, 232, 255),
        Role::Terminal => ColorU::new(214, 168, 82, 255),
    }
}

enum RailEntry {
    Project(TabGroupId),
    Terminals(Vec<usize>),
}

struct RowStyle {
    indent: f32,
    active: bool,
    dot: Option<ColorU>,
}

impl Workspace {
    fn rail_entries(&self) -> Vec<RailEntry> {
        let mut entries = Vec::new();
        let mut terminals_at = None;
        let mut terminals = Vec::new();
        for slot in self.tab_bar_slots() {
            match slot {
                TabBarSlot::Group { group_id, .. } => entries.push(RailEntry::Project(group_id)),
                TabBarSlot::Single { index } => {
                    terminals_at.get_or_insert(entries.len());
                    terminals.push(index);
                }
            }
        }
        if let Some(at) = terminals_at {
            entries.insert(at, RailEntry::Terminals(terminals));
        }
        entries
    }

    fn rail_row(
        &self,
        key: &str,
        label: String,
        style: RowStyle,
        action: WorkspaceAction,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let text_color = if style.active {
            theme.main_text_color(theme.background())
        } else {
            theme.sub_text_color(theme.background())
        };
        Hoverable::new(self.project_rail.handle(key), move |state| {
            let mut row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
            if let Some(dot) = style.dot {
                row.add_child(
                    Container::new(
                        ConstrainedBox::new(Rect::new().with_background_color(dot).finish())
                            .with_width(8.)
                            .with_height(8.)
                            .finish(),
                    )
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                    .with_margin_right(8.)
                    .finish(),
                );
            }
            row.add_child(
                Shrinkable::new(
                    1.,
                    Text::new_inline(label.clone(), font, 12.)
                        .with_color(text_color.into_solid())
                        .finish(),
                )
                .finish(),
            );
            let container = Container::new(row.finish())
                .with_padding_left(8. + style.indent)
                .with_padding_right(8.)
                .with_vertical_padding(5.)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
            if style.active {
                container
                    .with_background(internal_colors::fg_overlay_3(theme))
                    .finish()
            } else if state.is_hovered() {
                container
                    .with_background(internal_colors::fg_overlay_2(theme))
                    .finish()
            } else {
                container.finish()
            }
        })
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .with_cursor(Cursor::PointingHand)
        .finish()
    }

    fn editor_file_rows(&self, group_id: TabGroupId, app: &AppContext) -> Vec<Box<dyn Element>> {
        let Some(tab_index) = self.view_index_in_group(group_id, ViewKind::Editor) else {
            return Vec::new();
        };
        let pane_group = self.tabs[tab_index].pane_group.as_ref(app);
        let Some((_, code_view)) = pane_group.code_panes(app).next() else {
            return Vec::new();
        };
        let code_view = code_view.as_ref(app);
        let active_file = code_view.active_tab_index();
        let is_editor_active = self.active_tab_index == tab_index;
        (0..code_view.tab_count())
            .filter_map(|file_index| {
                let tab = code_view.tab_at(file_index)?;
                let name = tab
                    .local_path()
                    .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| "untitled".to_string());
                Some(self.rail_row(
                    &format!("file:{}:{file_index}", group_id.0),
                    name,
                    RowStyle {
                        indent: 28.,
                        active: is_editor_active && file_index == active_file,
                        dot: None,
                    },
                    WorkspaceAction::ActivateEditorFile {
                        tab_index,
                        file_index,
                    },
                    app,
                ))
            })
            .collect()
    }

    fn render_project_entry(
        &self,
        group_id: TabGroupId,
        active_group: Option<TabGroupId>,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let group = &self.tab_groups[&group_id];
        let config = group
            .project
            .as_ref()
            .and_then(|id| ProjectsModel::as_ref(app).get(id));
        let name = config
            .map(|config| config.name.clone())
            .or_else(|| group.name.clone())
            .unwrap_or_else(|| "Group".to_string());
        let role = config.map_or(Role::Terminal, |config| config.role);
        let is_active = active_group == Some(group_id);
        let first_index = self
            .tabs
            .iter()
            .position(|tab| tab.group_id == Some(group_id))
            .unwrap_or_default();

        let mut column = Flex::column().with_child(self.rail_row(
            &format!("project:{}", group_id.0),
            name,
            RowStyle {
                indent: 0.,
                active: is_active && self.active_view_kind().is_none(),
                dot: Some(role_color(role)),
            },
            WorkspaceAction::ActivateTab(first_index),
            app,
        ));
        if !is_active {
            return column.finish();
        }
        let active_kind = self.active_view_kind();
        for (kind, label) in VIEWS {
            column.add_child(self.rail_row(
                &format!("view:{}:{label}", group_id.0),
                label.to_string(),
                RowStyle {
                    indent: 16.,
                    active: active_kind == Some(kind),
                    dot: None,
                },
                WorkspaceAction::OpenGroupView(group_id, kind),
                app,
            ));
            if kind == ViewKind::Editor {
                for row in self.editor_file_rows(group_id, app) {
                    column.add_child(row);
                }
            }
        }
        column.finish()
    }

    fn active_view_kind(&self) -> Option<ViewKind> {
        let tab = self.tabs.get(self.active_tab_index)?;
        tab.group_id.map(|_| tab.kind)
    }

    pub(super) fn render_project_rail(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let active_group = self
            .tabs
            .get(self.active_tab_index)
            .and_then(|tab| tab.group_id);

        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for entry in self.rail_entries() {
            match entry {
                RailEntry::Project(group_id) => {
                    column.add_child(self.render_project_entry(group_id, active_group, app));
                }
                RailEntry::Terminals(indices) => {
                    let is_active = active_group.is_none()
                        && indices.contains(&self.active_tab_index);
                    let target = if is_active {
                        self.active_tab_index
                    } else {
                        indices[0]
                    };
                    column.add_child(self.rail_row(
                        "terminals",
                        "Terminal".to_string(),
                        RowStyle {
                            indent: 0.,
                            active: is_active,
                            dot: Some(role_color(Role::Terminal)),
                        },
                        WorkspaceAction::ActivateTab(target),
                        app,
                    ));
                }
            }
        }

        let add = self.rail_row(
            "add",
            "+".to_string(),
            RowStyle {
                indent: 0.,
                active: false,
                dot: None,
            },
            WorkspaceAction::AddGetStartedTab,
            app,
        );
        let content = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Shrinkable::new(1., column.finish()).finish())
            .with_child(add)
            .finish();
        ConstrainedBox::new(
            Container::new(content)
                .with_uniform_padding(6.)
                .with_background(theme.surface_1())
                .finish(),
        )
        .with_width(RAIL_WIDTH)
        .finish()
    }

    fn group_git_info(
        &self,
        group_id: TabGroupId,
        app: &AppContext,
    ) -> (Option<String>, Option<GitLineChanges>) {
        self.tabs
            .iter()
            .filter(|tab| tab.group_id == Some(group_id))
            .find_map(|tab| {
                let view = tab.pane_group.as_ref(app).active_session_view(app)?;
                let view = view.as_ref(app);
                Some((view.current_git_branch(app)?, view.current_diff_line_changes(app)))
            })
            .map_or((None, None), |(branch, diff)| (Some(branch), diff))
    }

    pub(super) fn render_top_bar_info(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let main = theme.main_text_color(theme.background()).into_solid();
        let sub = theme.sub_text_color(theme.background()).into_solid();

        let tab = self.tabs.get(self.active_tab_index);
        let group_id = tab.and_then(|tab| tab.group_id);
        let mut row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
        let Some(group_id) = group_id else {
            row.add_child(Text::new_inline("Terminal", font, 12.).with_color(main).finish());
            return row.finish();
        };

        let group = &self.tab_groups[&group_id];
        let name = group
            .project
            .as_ref()
            .and_then(|id| ProjectsModel::as_ref(app).get(id))
            .map(|config| config.name.clone())
            .or_else(|| group.name.clone())
            .unwrap_or_else(|| "Group".to_string());
        row.add_child(Text::new_inline(name, font, 12.).with_color(main).finish());

        let (branch, diff) = self.group_git_info(group_id, app);
        if let Some(branch) = branch {
            row.add_child(
                Container::new(
                    Text::new_inline(format!("·  {branch}"), font, 12.)
                        .with_color(sub)
                        .finish(),
                )
                .with_margin_left(8.)
                .finish(),
            );
        }
        if let Some(diff) = diff {
            row.add_child(
                Container::new(
                    Text::new_inline(
                        format!(
                            "·  {} files  +{} -{}",
                            diff.files_changed, diff.lines_added, diff.lines_removed
                        ),
                        font,
                        12.,
                    )
                    .with_color(sub)
                    .finish(),
                )
                .with_margin_left(8.)
                .finish(),
            );
        }

        let active_kind = tab.map(|tab| tab.kind);
        let mut switcher = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
        for (kind, label) in VIEWS {
            switcher.add_child(self.rail_row(
                &format!("segment:{label}"),
                label.to_string(),
                RowStyle {
                    indent: 0.,
                    active: active_kind == Some(kind),
                    dot: None,
                },
                WorkspaceAction::OpenGroupView(group_id, kind),
                app,
            ));
        }
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Shrinkable::new(1., row.finish()).finish())
            .with_child(switcher.finish())
            .finish()
    }

    pub(super) fn activate_editor_file(
        &mut self,
        tab_index: usize,
        file_index: usize,
        ctx: &mut ViewContext<Self>,
    ) {
        self.activate_tab(tab_index, ctx);
        let Some(tab) = self.tabs.get(tab_index) else {
            return;
        };
        let code_view = tab
            .pane_group
            .as_ref(ctx)
            .code_panes(ctx)
            .next()
            .map(|(_, view)| view);
        if let Some(code_view) = code_view {
            code_view.update(ctx, |code_view, ctx| {
                code_view.set_active_tab_index(file_index, ctx);
            });
        }
    }
}
