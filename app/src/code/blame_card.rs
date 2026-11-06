use pathfinder_color::ColorU;
use warpui::elements::{
    Border, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Flex,
    Hoverable, MainAxisAlignment, MainAxisSize, MouseStateHandle, ParentElement, Radius, Text,
};
use warpui::fonts::{Properties, Style, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{AppContext, Element, SingletonEntity};

use super::blame::Annotation;
use super::editor::view::CODE_EDITOR_LINE_HEIGHT_RATIO;
use super::local_code_editor::LocalCodeEditorAction;
use crate::appearance::Appearance;

const CARD_WIDTH: f32 = 360.;
const CARD_FONT_SIZE: f32 = 12.;
const HOVER_OUT_DELAY: std::time::Duration = std::time::Duration::from_millis(200);
const INLINE_ALPHA: f32 = 0.6;

/// The dim italic text after the end of the cursor line, at most `max_width` wide.
pub fn render_inline(
    text: String,
    max_width: f32,
    mouse_state: MouseStateHandle,
    app: &AppContext,
) -> Box<dyn Element> {
    let appearance = Appearance::as_ref(app);
    let theme = appearance.theme();
    let mut color: ColorU = theme.sub_text_color(theme.background()).into_solid();
    color.a = (color.a as f32 * INLINE_ALPHA) as u8;
    let text = Text::new_inline(
        text,
        appearance.monospace_font_family(),
        appearance.monospace_font_size(),
    )
    .with_color(color)
    .with_style(Properties::default().style(Style::Italic))
    .with_line_height_ratio(CODE_EDITOR_LINE_HEIGHT_RATIO)
    .with_clip(ClipConfig::end())
    .finish();
    let text = ConstrainedBox::new(text).with_max_width(max_width).finish();
    Hoverable::new(mouse_state, |_| text)
        .with_hover_out_delay(HOVER_OUT_DELAY)
        .on_hover(|_, ctx, _, _| ctx.dispatch_typed_action(LocalCodeEditorAction::BlameHoverChanged))
        .finish()
}

/// Author, date, full message, short sha and an Open diff button.
pub fn render_card(
    annotation: &Annotation,
    message: &str,
    mouse_state: MouseStateHandle,
    open_mouse_state: MouseStateHandle,
    app: &AppContext,
) -> Box<dyn Element> {
    let appearance = Appearance::as_ref(app);
    let theme = appearance.theme();
    let main = theme.active_ui_text_color().into_solid();
    let sub = theme.nonactive_ui_text_color().into_solid();
    let family = appearance.ui_font_family();

    let date = annotation
        .time
        .with_timezone(&chrono::Local)
        .format("%b %-d, %Y, %-I:%M %p")
        .to_string();
    let header = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(
            Text::new_inline(annotation.author.clone(), family, CARD_FONT_SIZE)
                .with_color(main)
                .with_style(Properties::default().weight(Weight::Semibold))
                .finish(),
        )
        .with_child(
            Container::new(
                Text::new_inline(date, family, CARD_FONT_SIZE)
                    .with_color(sub)
                    .finish(),
            )
            .with_margin_left(8.)
            .finish(),
        )
        .finish();
    let body = Container::new(
        Text::new(message.to_string(), family, CARD_FONT_SIZE)
            .with_color(main)
            .finish(),
    )
    .with_vertical_padding(6.)
    .finish();

    let sha = annotation.sha().to_string();
    let open_diff = Hoverable::new(open_mouse_state, move |state| {
        let color = if state.is_hovered() { main } else { sub };
        Container::new(
            Text::new_inline("Open diff", family, CARD_FONT_SIZE)
                .with_color(color)
                .finish(),
        )
        .with_horizontal_padding(6.)
        .with_vertical_padding(2.)
        .with_border(Border::all(1.).with_border_fill(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action(LocalCodeEditorAction::OpenCommitDiff(sha.clone()))
    })
    .finish();
    let footer = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(
            Text::new_inline(
                annotation.short_sha().to_string(),
                appearance.monospace_font_family(),
                CARD_FONT_SIZE,
            )
            .with_color(sub)
            .finish(),
        )
        .with_child(open_diff)
        .finish();

    let card = Container::new(
        ConstrainedBox::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(header)
                .with_child(body)
                .with_child(footer)
                .finish(),
        )
        .with_width(CARD_WIDTH)
        .finish(),
    )
    .with_uniform_padding(8.)
    .with_background(theme.background())
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
    .with_border(Border::all(1.).with_border_fill(theme.outline()))
    .finish();
    Hoverable::new(mouse_state, |_| card)
        .with_hover_out_delay(HOVER_OUT_DELAY)
        .on_hover(|_, ctx, _, _| ctx.dispatch_typed_action(LocalCodeEditorAction::BlameHoverChanged))
        .finish()
}
