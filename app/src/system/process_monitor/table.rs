//! The sortable, grouped process table.
use std::ops::Range;

use warp_core::ui::color::blend::Blend;
use warp_core::ui::theme::Fill as ThemeFill;
use warpui::elements::{
    Align, Border, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Element, Empty,
    Expanded, Fill, Flex, Hoverable, MainAxisAlignment, MainAxisSize, ParentElement, Radius,
    Scrollable, ScrollableElement, ScrollbarWidth, Shrinkable, Text, UniformList,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{AppContext, SingletonEntity};

use super::columns::ColumnId;
use super::ports::port_badge;
use super::rows::MonitorRow;
use super::striped_rows::StripedRows;
use super::{
    DISCLOSURE_SIZE, ProcessMonitorView, ProcessMonitorViewAction, RowMouseStates, SMALL_ICON_SIZE,
};
use crate::appearance::Appearance;
use crate::ui_components::icons::Icon;

const ROW_HEIGHT: f32 = 26.;
const HEADER_HEIGHT: f32 = 28.;
const CELL_PADDING: f32 = 12.;
const INDENT_PER_LEVEL: f32 = 16.;
const NAME_GAP: f32 = 8.;
const BADGE_HORIZONTAL_PADDING: f32 = 6.;
const BADGE_VERTICAL_PADDING: f32 = 1.;
const BADGE_CORNER_RADIUS: f32 = 4.;

impl ProcessMonitorView {
    pub(super) fn render_table(&self, appearance: &Appearance) -> Box<dyn Element> {
        let striped = StripedRows::new(
            self.render_rows(appearance),
            self.list_state.clone(),
            ROW_HEIGHT,
            appearance.theme().surface_overlay_1().into(),
        )
        .finish();

        let table = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_table_header(appearance))
            .with_child(Shrinkable::new(1., striped).finish())
            .finish();
        self.render_section(table, appearance)
    }

    fn render_table_header(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let mut header = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for column in self.tab.columns() {
            header.add_child(self.render_header_cell(*column, appearance));
        }
        Container::new(
            ConstrainedBox::new(header.finish())
                .with_height(HEADER_HEIGHT)
                .finish(),
        )
        .with_background(theme.surface_1())
        .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
        .finish()
    }

    /// Wide enough for the column's longest value, with a cell's padding either side.
    fn column_width(&self, column: ColumnId) -> Option<f32> {
        let value_width = self.value_widths.get(&column).copied().unwrap_or_default();
        column
            .width()
            .map(|narrowest| narrowest.max(value_width + 2. * CELL_PADDING))
    }

    fn render_header_cell(&self, column: ColumnId, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let surface = theme.surface_1();
        let sort = self.sort();
        let is_sorted = sort.column == column;
        let mouse_state = self
            .header_mouse_states
            .get(&column)
            .cloned()
            .unwrap_or_default();

        let (weight, color) = if is_sorted {
            (Weight::Semibold, theme.main_text_color(surface))
        } else {
            (Weight::Normal, theme.sub_text_color(surface))
        };
        let label = Text::new_inline(
            column.title(),
            appearance.ui_font_family(),
            appearance.ui_font_size() - 1.,
        )
        .with_style(Properties::default().weight(weight))
        .with_color(color.into())
        .finish();

        let alignment = if column == ColumnId::ProcessName {
            MainAxisAlignment::Start
        } else {
            MainAxisAlignment::End
        };
        let mut content = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(alignment)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(label);
        if is_sorted {
            let arrow = if sort.descending {
                Icon::ArrowDown
            } else {
                Icon::ArrowUp
            };
            content.add_child(
                Container::new(render_small_icon(arrow, theme.accent()))
                    .with_margin_left(4.)
                    .finish(),
            );
        }

        let cell = Hoverable::new(mouse_state, move |mouse| {
            let background: Fill = if mouse.is_hovered() {
                theme.surface_overlay_1().into()
            } else {
                Fill::None
            };
            Container::new(content.finish())
                .with_horizontal_padding(CELL_PADDING)
                .with_background(background)
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(ProcessMonitorViewAction::SortBy(column));
        })
        .finish();

        match self.column_width(column) {
            Some(width) => ConstrainedBox::new(cell).with_width(width).finish(),
            None => Expanded::new(1., cell).finish(),
        }
    }

    fn render_rows(&self, appearance: &Appearance) -> Box<dyn Element> {
        if self.rows.is_empty() {
            return Empty::new().finish();
        }
        let theme = appearance.theme();
        let view_handle = self.view_handle.clone();
        let list = UniformList::new(
            self.list_state.clone(),
            self.rows.len(),
            move |range: Range<usize>, app: &AppContext| {
                let appearance = Appearance::as_ref(app);
                let rendered: Vec<_> = view_handle
                    .upgrade(app)
                    .map(|view| {
                        let view = view.as_ref(app);
                        view.rows
                            .get(range)
                            .unwrap_or_default()
                            .iter()
                            .map(|row| view.render_row(row, appearance))
                            .collect()
                    })
                    .unwrap_or_default();
                rendered.into_iter()
            },
        )
        .finish_scrollable();

        Scrollable::vertical(
            self.scroll_state.clone(),
            list,
            ScrollbarWidth::Auto,
            theme.nonactive_ui_detail().into(),
            theme.active_ui_detail().into(),
            Fill::None,
        )
        .with_overlayed_scrollbar()
        .finish()
    }

    fn render_row(&self, row: &MonitorRow, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let is_selected = self.selected == Some(row.pid);
        let mouse_states = self
            .row_mouse_states
            .get(&row.pid)
            .cloned()
            .unwrap_or_default();

        let mut cells = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);
        for column in self.tab.columns() {
            cells.add_child(match self.column_width(*column) {
                Some(width) => render_number_cell(row.cell(*column), width, appearance),
                None => render_name_cell(row, &mouse_states, appearance),
            });
        }
        let cells = ConstrainedBox::new(cells.finish())
            .with_height(ROW_HEIGHT)
            .finish();

        let pid = row.pid;
        let has_children = row.has_children;
        Hoverable::new(mouse_states.row, move |mouse| {
            // Solid colours, so a highlight looks the same on either stripe.
            let background: Fill = if is_selected {
                theme.background().blend(&theme.accent_overlay()).into()
            } else if mouse.is_hovered() {
                theme.background().blend(&theme.surface_overlay_2()).into()
            } else {
                Fill::None
            };
            Container::new(cells).with_background(background).finish()
        })
        .with_defer_events_to_children()
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(ProcessMonitorViewAction::SelectRow(pid));
        })
        .on_double_click(move |ctx, _, _| {
            if has_children {
                ctx.dispatch_typed_action(ProcessMonitorViewAction::ToggleGroup(pid));
            }
        })
        .finish()
    }
}

fn render_small_icon(icon: Icon, color: ThemeFill) -> Box<dyn Element> {
    ConstrainedBox::new(icon.to_warpui_icon(color).finish())
        .with_width(SMALL_ICON_SIZE)
        .with_height(SMALL_ICON_SIZE)
        .finish()
}

fn render_port_badge(text: String, appearance: &Appearance) -> Box<dyn Element> {
    let theme = appearance.theme();
    let label = Text::new_inline(
        text,
        appearance.monospace_font_family(),
        value_font_size(appearance),
    )
    .with_color(theme.main_text_color(theme.background()).into())
    .finish();
    Container::new(label)
        .with_horizontal_padding(BADGE_HORIZONTAL_PADDING)
        .with_vertical_padding(BADGE_VERTICAL_PADDING)
        .with_background(theme.accent_overlay())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(BADGE_CORNER_RADIUS)))
        .with_margin_left(NAME_GAP)
        .finish()
}

pub(super) fn value_font_size(appearance: &Appearance) -> f32 {
    appearance.ui_font_size() - 1.
}

fn render_number_cell(text: String, width: f32, appearance: &Appearance) -> Box<dyn Element> {
    let theme = appearance.theme();
    let text = Text::new_inline(
        text,
        appearance.monospace_font_family(),
        value_font_size(appearance),
    )
    .with_color(theme.main_text_color(theme.background()).into())
    .finish();

    ConstrainedBox::new(
        Container::new(Align::new(text).right().finish())
            .with_padding_right(CELL_PADDING)
            .finish(),
    )
    .with_width(width)
    .finish()
}

fn render_disclosure(
    row: &MonitorRow,
    mouse_states: &RowMouseStates,
    color: ThemeFill,
) -> Box<dyn Element> {
    if !row.has_children {
        return Empty::new().finish();
    }
    let icon = if row.is_collapsed {
        Icon::ChevronRight
    } else {
        Icon::ChevronDown
    };
    let pid = row.pid;
    Hoverable::new(mouse_states.disclosure.clone(), move |_| {
        Align::new(render_small_icon(icon, color)).finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action(ProcessMonitorViewAction::ToggleGroup(pid));
    })
    .finish()
}

fn render_name_cell(
    row: &MonitorRow,
    mouse_states: &RowMouseStates,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let background = theme.background();
    let family = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let weight = if row.depth == 0 {
        Weight::Semibold
    } else {
        Weight::Normal
    };

    let mut name = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(
            Container::new(
                ConstrainedBox::new(render_disclosure(
                    row,
                    mouse_states,
                    theme.sub_text_color(background),
                ))
                .with_width(DISCLOSURE_SIZE)
                .with_height(DISCLOSURE_SIZE)
                .finish(),
            )
            .with_margin_right(4.)
            .finish(),
        )
        .with_child(
            Text::new_inline(row.name.clone(), family, size)
                .with_style(Properties::default().weight(weight))
                .with_color(theme.main_text_color(background).into())
                .with_clip(ClipConfig::end())
                .finish(),
        );
    if let Some(badge) = port_badge(&row.ports) {
        name.add_child(render_port_badge(badge, appearance));
    }

    let trailing = if row.is_collapsed {
        Some(format!("+{}", row.hidden_count))
    } else {
        row.subtitle.clone()
    };
    if let Some(trailing) = trailing {
        name.add_child(
            Shrinkable::new(
                1.,
                Container::new(
                    Text::new_inline(trailing, family, size - 1.)
                        .with_color(theme.sub_text_color(background).into())
                        .with_clip(ClipConfig::end())
                        .finish(),
                )
                .with_margin_left(NAME_GAP)
                .finish(),
            )
            .finish(),
        );
    }

    let content = Container::new(name.finish())
        .with_margin_left(CELL_PADDING + INDENT_PER_LEVEL * row.depth as f32)
        .with_margin_right(CELL_PADDING)
        .finish();
    Expanded::new(1., content).finish()
}
