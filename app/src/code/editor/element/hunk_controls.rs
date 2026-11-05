//! The buttons shown at the right edge of the selected or hovered change, styled after Zed's diff
//! hunk controls: a tab hanging from the top of the change's first line.

use pathfinder_color::ColorU;
use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::vec2f;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::theme::color::internal_colors;
use warpui::elements::{
    Align, Border, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, DropShadow, Flex,
    Hoverable, MainAxisSize, MouseStateHandle, ParentElement, Radius, Rect, Text,
};
use warpui::{Element, platform::Cursor};

use crate::code::editor::view::CodeEditorViewAction;

/// Space between the controls and the right edge of the editor.
pub(super) const EDGE_MARGIN: f32 = 12.;
const BOX_PADDING_X: f32 = 2.;
const BOX_PADDING_BOTTOM: f32 = 4.;
const BOX_RADIUS: f32 = 8.;
const BORDER_WIDTH: f32 = 1.;
const BUTTON_PADDING_X: f32 = 4.;
const BUTTON_RADIUS: f32 = 4.;
/// Space on each side of the divider between two buttons.
const DIVIDER_GAP: f32 = 2.;
const DIVIDER_WIDTH: f32 = 1.;
/// How much shorter the divider is than the buttons, at each end.
const DIVIDER_INSET: f32 = 4.;
/// Width of the bar showing which lines a hovered button acts on.
const SPAN_BAR_WIDTH: f32 = 2.;
/// Space between the span bar and the right edge of the editor.
const SPAN_BAR_INSET: f32 = 2.;

/// One button in the controls.
pub(super) struct HunkControl {
    pub label: &'static str,
    pub mouse_state: MouseStateHandle,
    pub action: CodeEditorViewAction,
}

/// The buttons joined into one box one line tall, open at the top and split by dividers.
pub(super) fn render(
    controls: Vec<HunkControl>,
    line_height: f32,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let button_height = line_height - BOX_PADDING_BOTTOM - BORDER_WIDTH;
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center);
    for (index, control) in controls.into_iter().enumerate() {
        if index > 0 {
            row.add_child(render_divider(button_height, appearance));
        }
        row.add_child(render_button(control, button_height, appearance));
    }
    Container::new(row.finish())
        .with_horizontal_padding(BOX_PADDING_X)
        .with_padding_bottom(BOX_PADDING_BOTTOM)
        .with_background(theme.editor_background().unwrap_or(theme.background()))
        .with_border(
            Border::new(BORDER_WIDTH)
                .with_sides(false, true, true, true)
                .with_border_fill(internal_colors::neutral_4(theme)),
        )
        .with_corner_radius(CornerRadius::with_bottom(Radius::Pixels(BOX_RADIUS)))
        .with_drop_shadow(shadow())
        .finish()
}

fn shadow() -> DropShadow {
    DropShadow {
        color: ColorU::new(0, 0, 0, 26),
        offset: vec2f(0., 4.),
        blur_radius: 6.,
        spread_radius: 0.,
    }
}

fn render_divider(button_height: f32, appearance: &Appearance) -> Box<dyn Element> {
    Container::new(
        ConstrainedBox::new(
            Rect::new()
                .with_background(internal_colors::neutral_4(appearance.theme()))
                .finish(),
        )
        .with_width(DIVIDER_WIDTH)
        .with_height(button_height - 2. * DIVIDER_INSET)
        .finish(),
    )
    .with_horizontal_padding(DIVIDER_GAP)
    .finish()
}

fn render_button(control: HunkControl, height: f32, appearance: &Appearance) -> Box<dyn Element> {
    let HunkControl {
        label,
        mouse_state,
        action,
    } = control;
    Hoverable::new(mouse_state, move |state| {
        let theme = appearance.theme();
        let text = Text::new_inline(
            label,
            appearance.ui_font_family(),
            appearance.ui_font_size(),
        )
        .with_color(theme.foreground().into())
        .finish();
        let mut button = Container::new(
            ConstrainedBox::new(Align::new(text).finish())
                .with_height(height)
                .finish(),
        )
        .with_horizontal_padding(BUTTON_PADDING_X)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(BUTTON_RADIUS)));
        if state.is_hovered() {
            button = button.with_background(internal_colors::fg_overlay_2(theme));
        }
        button.finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event, _, _| event.dispatch_typed_action(action.clone()))
    .finish()
}

/// The top of the controls for a change spanning `top..bottom`: its first line, but kept on screen
/// while any of the change is.
pub(super) fn top(top: f32, bottom: f32, height: f32) -> f32 {
    top.max(0.).min((bottom - height).max(top))
}

/// The bar drawn against the editor's `right` edge over a change spanning `top..bottom`.
pub(super) fn span_bar(right: f32, top: f32, bottom: f32) -> RectF {
    RectF::new(
        vec2f(right - SPAN_BAR_INSET - SPAN_BAR_WIDTH, top),
        vec2f(SPAN_BAR_WIDTH, bottom - top),
    )
}

#[cfg(test)]
#[path = "hunk_controls_tests.rs"]
mod tests;
