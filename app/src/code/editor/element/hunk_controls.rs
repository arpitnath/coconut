//! The buttons shown at the right edge of the selected or hovered change.

use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::vec2f;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::theme::color::internal_colors;
use warpui::elements::{
    Align, Border, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Flex, Hoverable,
    MainAxisSize, MouseStateHandle, ParentElement, Radius, Rect, Text,
};
use warpui::{Element, platform::Cursor};

use crate::code::editor::view::CodeEditorViewAction;

/// Space between the controls and the right edge of the editor.
pub(super) const EDGE_MARGIN: f32 = 12.;
/// Space between the controls and the top and bottom of the line they sit on.
const PILL_INSET: f32 = 1.;
/// Space between the controls' border and the buttons inside it.
const PILL_PADDING: f32 = 1.;
const BORDER_WIDTH: f32 = 1.;
const BUTTON_PADDING: f32 = 6.;
const DIVIDER_WIDTH: f32 = 1.;
/// How much shorter the divider is than the buttons, at each end.
const DIVIDER_INSET: f32 = 3.;
/// Thickness of the bracket showing which lines a hovered button acts on.
const BRACKET_THICKNESS: f32 = 2.;
/// How far the bracket's ends reach towards the code.
const BRACKET_REACH: f32 = 4.;

/// One button in the controls.
pub(super) struct HunkControl {
    pub label: &'static str,
    pub mouse_state: MouseStateHandle,
    pub action: CodeEditorViewAction,
}

/// The buttons joined into one bordered box, split by dividers, sized to fit on one line of code.
pub(super) fn render(
    controls: Vec<HunkControl>,
    line_height: f32,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let button_height = line_height - 2. * (PILL_INSET + BORDER_WIDTH + PILL_PADDING);
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center);
    for (index, control) in controls.into_iter().enumerate() {
        if index > 0 {
            row.add_child(render_divider(button_height, appearance));
        }
        row.add_child(render_button(control, button_height, appearance));
    }
    let pill = Container::new(row.finish())
        .with_uniform_padding(PILL_PADDING)
        .with_background(theme.surface_2())
        .with_border(Border::all(BORDER_WIDTH).with_border_fill(internal_colors::neutral_4(theme)))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
        .finish();
    Container::new(pill)
        .with_vertical_padding(PILL_INSET)
        .finish()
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
    .with_horizontal_padding(PILL_PADDING)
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
        .with_horizontal_padding(BUTTON_PADDING)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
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

/// The pieces of a `]` drawn between the controls and the editor's `right` edge over a change
/// spanning `top..bottom`: its spine, then its top and bottom ends.
pub(super) fn bracket(right: f32, top: f32, bottom: f32) -> [RectF; 3] {
    let spine_x = right - EDGE_MARGIN / 2. - BRACKET_THICKNESS / 2.;
    let end_size = vec2f(BRACKET_REACH + BRACKET_THICKNESS, BRACKET_THICKNESS);
    [
        RectF::new(vec2f(spine_x, top), vec2f(BRACKET_THICKNESS, bottom - top)),
        RectF::new(vec2f(spine_x - BRACKET_REACH, top), end_size),
        RectF::new(
            vec2f(spine_x - BRACKET_REACH, bottom - BRACKET_THICKNESS),
            end_size,
        ),
    ]
}

#[cfg(test)]
#[path = "hunk_controls_tests.rs"]
mod tests;
