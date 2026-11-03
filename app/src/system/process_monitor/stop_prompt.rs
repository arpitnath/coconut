//! The Stop button and the confirmation shown before stopping a process.
use warp_core::ui::theme::Fill as ThemeFill;
use warpui::elements::{
    Container, CornerRadius, CrossAxisAlignment, Element, Expanded, Fill, Flex, Hoverable,
    MainAxisSize, MouseStateHandle, ParentElement, Radius, Text,
};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;

use super::rows::ProcessEntry;
use super::stop::StopMode;
use super::toolbar::{TAB_BAR_PADDING, TAB_HORIZONTAL_PADDING, TAB_VERTICAL_PADDING};
use super::{CORNER_RADIUS, ProcessMonitorView, ProcessMonitorViewAction, SECTION_GAP};
use crate::appearance::Appearance;

const BUTTON_GAP: f32 = 8.;
/// A destructive button softens slightly under the mouse.
const DESTRUCTIVE_HOVER_OPACITY: u8 = 85;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ButtonStyle {
    Destructive,
    Plain,
    Disabled,
}

fn render_button(
    label: &'static str,
    style: ButtonStyle,
    mouse_state: MouseStateHandle,
    action: ProcessMonitorViewAction,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let surface = theme.surface_2();
    let red = ThemeFill::from(theme.ui_error_color());
    let family = appearance.ui_font_family();
    let size = appearance.ui_font_size();

    let button = Hoverable::new(mouse_state, move |mouse| {
        let (background, text_color): (Fill, _) = match style {
            ButtonStyle::Destructive if mouse.is_hovered() => (
                red.with_opacity(DESTRUCTIVE_HOVER_OPACITY).into(),
                theme.main_text_color(red),
            ),
            ButtonStyle::Destructive => (red.into(), theme.main_text_color(red)),
            ButtonStyle::Plain if mouse.is_hovered() => (
                theme.surface_overlay_2().into(),
                theme.main_text_color(surface),
            ),
            ButtonStyle::Plain => (surface.into(), theme.main_text_color(surface)),
            ButtonStyle::Disabled => (surface.into(), theme.disabled_text_color(surface)),
        };
        Container::new(
            Text::new_inline(label, family, size)
                .with_color(text_color.into())
                .finish(),
        )
        .with_horizontal_padding(TAB_HORIZONTAL_PADDING)
        .with_vertical_padding(TAB_VERTICAL_PADDING + TAB_BAR_PADDING)
        .with_background(background)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(CORNER_RADIUS)))
        .finish()
    });
    if style == ButtonStyle::Disabled {
        return button.finish();
    }
    button
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish()
}

impl ProcessMonitorView {
    pub(super) fn render_stop_button(&self, appearance: &Appearance) -> Box<dyn Element> {
        let can_stop = self
            .selected_entry()
            .is_some_and(ProcessEntry::can_be_stopped);
        let style = if can_stop {
            ButtonStyle::Destructive
        } else {
            ButtonStyle::Disabled
        };
        render_button(
            "Stop",
            style,
            self.stop_mouse_states.stop.clone(),
            ProcessMonitorViewAction::RequestStop,
            appearance,
        )
    }

    pub(super) fn render_stop_prompt(
        &self,
        entry: &ProcessEntry,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let message = Text::new_inline(
            format!(
                "Stop {} (PID {})? Quit lets it exit cleanly. Force Quit ends it immediately.",
                entry.name, entry.pid
            ),
            appearance.ui_font_family(),
            appearance.ui_font_size(),
        )
        .with_color(theme.main_text_color(theme.surface_1()).into())
        .with_clip(ClipConfig::end())
        .finish();

        let gap = |button| Container::new(button).with_margin_left(BUTTON_GAP).finish();
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Expanded::new(1., message).finish())
            .with_child(gap(render_button(
                "Cancel",
                ButtonStyle::Plain,
                self.stop_mouse_states.cancel.clone(),
                ProcessMonitorViewAction::CancelStop,
                appearance,
            )))
            .with_child(gap(render_button(
                "Force Quit",
                ButtonStyle::Plain,
                self.stop_mouse_states.force_quit.clone(),
                ProcessMonitorViewAction::ConfirmStop(StopMode::ForceQuit),
                appearance,
            )))
            .with_child(gap(render_button(
                "Quit",
                ButtonStyle::Destructive,
                self.stop_mouse_states.quit.clone(),
                ProcessMonitorViewAction::ConfirmStop(StopMode::Quit),
                appearance,
            )))
            .finish();

        Container::new(row)
            .with_margin_top(SECTION_GAP)
            .with_uniform_padding(8.)
            .with_background(theme.surface_1())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(CORNER_RADIUS)))
            .finish()
    }
}
