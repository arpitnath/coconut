//! The buttons shown at the right edge of the selected or hovered change.

use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::vec2f;
use warp_core::ui::appearance::Appearance;
use warpui::elements::{
    Align, Border, ConstrainedBox, Container, CornerRadius, Flex, Hoverable, MainAxisSize,
    MouseStateHandle, ParentElement, Radius, Text,
};
use warpui::{Element, platform::Cursor};

use crate::code::editor::view::CodeEditorViewAction;
use crate::view_components::action_button::{ActionButtonTheme, SecondaryTheme};

/// Space between the controls and the right edge of the editor.
pub(super) const EDGE_MARGIN: f32 = 12.;
/// Space between neighbouring buttons.
const BUTTON_SPACING: f32 = 4.;
/// Space between a button and the top and bottom of the line it sits on.
const BUTTON_INSET: f32 = 2.;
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

/// A row of buttons sized to fit on one line of code.
pub(super) fn render(
    controls: Vec<HunkControl>,
    line_height: f32,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(BUTTON_SPACING);
    for control in controls {
        row.add_child(render_button(control, line_height, appearance));
    }
    Container::new(row.finish())
        .with_vertical_padding(BUTTON_INSET)
        .finish()
}

fn render_button(
    control: HunkControl,
    line_height: f32,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let HunkControl {
        label,
        mouse_state,
        action,
    } = control;
    Hoverable::new(mouse_state, move |state| {
        let hovered = state.is_hovered();
        let background = SecondaryTheme.background(hovered, appearance);
        let text_color = SecondaryTheme.text_color(hovered, background, appearance);
        let text = Text::new_inline(
            label,
            appearance.ui_font_family(),
            appearance.ui_font_size(),
        )
        .with_color(text_color)
        .finish();
        let mut button = Container::new(
            ConstrainedBox::new(Align::new(text).finish())
                .with_height(line_height - 2. * BUTTON_INSET)
                .finish(),
        )
        .with_horizontal_padding(6.)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
        if let Some(background) = background {
            button = button.with_background(background);
        }
        if let Some(border) = SecondaryTheme.border(appearance) {
            button = button.with_border(Border::all(1.).with_border_fill(border));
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
