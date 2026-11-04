//! The title and tab bar.
use warpui::elements::{
    Container, CornerRadius, CrossAxisAlignment, Element, Fill, Flex, Hoverable, MainAxisAlignment,
    MainAxisSize, ParentElement, Radius, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;

use super::columns::MonitorTab;
use super::{CORNER_RADIUS, ProcessMonitorView, ProcessMonitorViewAction};
use crate::appearance::Appearance;

pub(super) const TAB_HORIZONTAL_PADDING: f32 = 14.;
pub(super) const TAB_VERTICAL_PADDING: f32 = 4.;
pub(super) const TAB_BAR_PADDING: f32 = 2.;

impl ProcessMonitorView {
    pub(super) fn render_toolbar(&self, appearance: &Appearance) -> Box<dyn Element> {
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(self.render_heading(appearance))
            .with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(self.render_stop_button(appearance))
                    .with_child(
                        Container::new(self.render_tabs(appearance))
                            .with_margin_left(12.)
                            .finish(),
                    )
                    .finish(),
            )
            .finish()
    }

    fn render_heading(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let title = Text::new_inline(
            "Processes",
            appearance.ui_font_family(),
            appearance.ui_font_size() + 4.,
        )
        .with_style(Properties::default().weight(Weight::Semibold))
        .with_color(theme.active_ui_text_color().into())
        .finish();

        let count = self.sample.entries.len();
        let noun = if count == 1 { "process" } else { "processes" };
        let summary = Text::new_inline(
            format!("{count} {noun} · {} threads", self.app_totals.threads),
            appearance.ui_font_family(),
            appearance.ui_font_size(),
        )
        .with_color(theme.sub_text_color(theme.background()).into())
        .finish();

        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(title)
            .with_child(Container::new(summary).with_margin_left(12.).finish())
            .finish()
    }

    fn render_tabs(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let mut tabs = Flex::row();
        for tab in MonitorTab::ALL {
            tabs.add_child(self.render_tab(tab, appearance));
        }
        Container::new(tabs.finish())
            .with_uniform_padding(TAB_BAR_PADDING)
            .with_background(theme.surface_2())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(CORNER_RADIUS)))
            .finish()
    }

    fn render_tab(&self, tab: MonitorTab, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let is_selected = tab == self.tab;
        let family = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let mouse_state = self.tab_mouse_states.get(&tab).cloned().unwrap_or_default();

        Hoverable::new(mouse_state, |mouse| {
            let (background, text_color): (Fill, _) = if is_selected {
                (theme.accent().into(), theme.main_text_color(theme.accent()))
            } else if mouse.is_hovered() {
                (
                    theme.surface_overlay_2().into(),
                    theme.main_text_color(theme.surface_2()),
                )
            } else {
                (Fill::None, theme.sub_text_color(theme.surface_2()))
            };
            Container::new(
                Text::new_inline(tab.title(), family, size)
                    .with_color(text_color.into())
                    .finish(),
            )
            .with_horizontal_padding(TAB_HORIZONTAL_PADDING)
            .with_vertical_padding(TAB_VERTICAL_PADDING)
            .with_background(background)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(CORNER_RADIUS - 2.)))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(ProcessMonitorViewAction::SelectTab(tab));
        })
        .finish()
    }
}
