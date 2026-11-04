//! Paints indent guides behind the code.

use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::vec2f;
use warp_core::ui::theme::Fill;
use warpui::PaintContext;

use crate::code::editor::indent_guides::IndentGuides;

const GUIDE_WIDTH: f32 = 1.;

/// One visible line of code: its buffer line and where it sits vertically.
pub(super) struct GuideRow {
    pub line: usize,
    pub y: f32,
    pub height: f32,
}

pub(super) struct GuideStyle {
    /// Where column 0 of the code is drawn, after horizontal scrolling.
    pub text_x: f32,
    pub char_width: f32,
    pub color: Fill,
    pub active_color: Fill,
}

pub(super) fn paint_indent_guides(
    guides: &IndentGuides,
    cursor_line: Option<usize>,
    rows: impl IntoIterator<Item = GuideRow>,
    style: &GuideStyle,
    ctx: &mut PaintContext,
) {
    let active = cursor_line.and_then(|line| guides.active_guide(line));
    let level_width = guides.unit_columns() as f32 * style.char_width;

    for row in rows {
        for level in 0..guides.level(row.line) {
            let is_active = active
                .as_ref()
                .is_some_and(|active| active.level == level && active.lines.contains(&row.line));
            let color = if is_active {
                style.active_color
            } else {
                style.color
            };
            let x = style.text_x + level as f32 * level_width;
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    vec2f(x, row.y),
                    vec2f(GUIDE_WIDTH, row.height),
                ))
                .with_background(color);
        }
    }
}
