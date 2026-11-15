//! Paints per-line marks over the code: indent guides and trailing whitespace.

use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::{Vector2F, vec2f};
use warp_core::ui::theme::Fill;
use warpui::PaintContext;

use crate::code::editor::indent_guides::IndentGuides;
use crate::code::editor::trailing_whitespace::TrailingWhitespace;

const GUIDE_WIDTH: f32 = 1.;
const DOT_SIZE: f32 = 2.;
/// A tab's line stops short of each tab stop so neighbouring tabs read as separate.
const TAB_INSET: f32 = 2.;

/// One visible line of code: its buffer line and where it sits vertically.
pub(super) struct MarkRow {
    pub line: usize,
    pub y: f32,
    pub height: f32,
}

pub(super) struct MarkStyle {
    /// Where column 0 of the code is drawn, after horizontal scrolling.
    pub text_x: f32,
    pub char_width: f32,
    /// The height of one visual row.
    pub line_height: f32,
    pub guide_color: Fill,
    pub active_guide_color: Fill,
    pub whitespace_color: Fill,
}

impl MarkStyle {
    fn column_x(&self, column: usize) -> f32 {
        self.text_x + column as f32 * self.char_width
    }
}

pub(super) fn paint_indent_guides(
    guides: &IndentGuides,
    cursor_line: Option<usize>,
    rows: &[MarkRow],
    style: &MarkStyle,
    ctx: &mut PaintContext,
) {
    let active = cursor_line.and_then(|line| guides.active_guide(line));
    for row in rows {
        // A soft-wrapped line's continuation rows start at column 0, so its guides stay on the
        // first row instead of cutting through the wrapped text.
        let height = row.height.min(style.line_height);
        for level in 0..guides.level(row.line) {
            let is_active = active
                .as_ref()
                .is_some_and(|active| active.level == level && active.lines.contains(&row.line));
            let color = if is_active {
                style.active_guide_color
            } else {
                style.guide_color
            };
            let x = style.column_x(level * guides.unit_columns());
            draw_rect(vec2f(x, row.y), vec2f(GUIDE_WIDTH, height), color, ctx);
        }
    }
}

/// A dot for each trailing space and a short line for each trailing tab.
pub(super) fn paint_trailing_whitespace(
    whitespace: &TrailingWhitespace,
    rows: &[MarkRow],
    style: &MarkStyle,
    ctx: &mut PaintContext,
) {
    for row in rows {
        let middle = row.y + row.height / 2.;
        for mark in whitespace.marks(row.line) {
            let x = style.column_x(mark.column);
            if mark.is_tab {
                let width = (mark.width as f32 * style.char_width - 2. * TAB_INSET).max(DOT_SIZE);
                draw_rect(
                    vec2f(x + TAB_INSET, middle - GUIDE_WIDTH / 2.),
                    vec2f(width, GUIDE_WIDTH),
                    style.whitespace_color,
                    ctx,
                );
            } else {
                let centre = x + style.char_width / 2.;
                draw_rect(
                    vec2f(centre - DOT_SIZE / 2., middle - DOT_SIZE / 2.),
                    vec2f(DOT_SIZE, DOT_SIZE),
                    style.whitespace_color,
                    ctx,
                );
            }
        }
    }
}

fn draw_rect(origin: Vector2F, size: Vector2F, color: Fill, ctx: &mut PaintContext) {
    ctx.scene
        .draw_rect_without_hit_recording(RectF::new(origin, size))
        .with_background(color);
}
