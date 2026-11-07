use pathfinder_color::ColorU;
use warpui::elements::{
    Border, ConstrainedBox, Container, CornerRadius, Flex, Hoverable, MouseStateHandle,
    ParentElement, Radius, Text,
};
use warpui::fonts::{Properties, Style};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{AppContext, Element, SingletonEntity};

use super::editor::view::CODE_EDITOR_LINE_HEIGHT_RATIO;
use super::local_code_editor::LocalCodeEditorAction;
use crate::appearance::Appearance;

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
        .finish()
}

/// A one-line tip over the inline text: the short sha and, for GitHub remotes, a link to the
/// commit.
pub fn render_tooltip(
    short_sha: &str,
    commit_url: Option<String>,
    mouse_state: MouseStateHandle,
    app: &AppContext,
) -> Box<dyn Element> {
    let appearance = Appearance::as_ref(app);
    let theme = appearance.theme();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let mut row = Flex::row().with_child(
        Text::new_inline(short_sha.to_string(), font, size)
            .with_color(theme.foreground().into_solid())
            .finish(),
    );
    if commit_url.is_some() {
        row.add_child(
            Container::new(
                Text::new_inline("Open on GitHub".to_string(), font, size)
                    .with_color(theme.sub_text_color(theme.background()).into_solid())
                    .finish(),
            )
            .with_margin_left(10.)
            .finish(),
        );
    }
    let tip = Container::new(row.finish())
        .with_uniform_padding(6.)
        .with_background(theme.surface_2())
        .with_border(Border::all(1.).with_border_fill(theme.surface_3()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
        .finish();
    let hoverable = Hoverable::new(mouse_state, move |_| tip).with_hover_out_delay(HOVER_OUT_DELAY);
    match commit_url {
        Some(url) => hoverable
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(LocalCodeEditorAction::OpenBlameCommitUrl(url.clone()))
            })
            .finish(),
        None => hoverable.finish(),
    }
}
