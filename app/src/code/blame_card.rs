use pathfinder_color::ColorU;
use warpui::elements::{ConstrainedBox, Hoverable, MouseStateHandle, Text};
use warpui::fonts::{Properties, Style};
use warpui::text_layout::ClipConfig;
use warpui::{AppContext, Element, SingletonEntity};

use super::editor::view::CODE_EDITOR_LINE_HEIGHT_RATIO;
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
