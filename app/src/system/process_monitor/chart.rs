//! The resource history chart.
use pathfinder_color::ColorU;
use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::{Vector2F, vec2f};
use warpui::elements::{Border, CornerRadius, Fill, Point, Radius};
use warpui::event::DispatchedEvent;
use warpui::{
    AfterLayoutContext, AppContext, Element, EventContext, LayoutContext, PaintContext,
    SizeConstraint,
};

use super::history::{ChartPoint, HISTORY_CAPACITY};

const CORNER_RADIUS: f32 = 4.;
const GRID_LINES: [f32; 3] = [0.25, 0.5, 0.75];

pub struct ChartColors {
    pub app: ColorU,
    pub other: ColorU,
    pub background: Fill,
    pub grid: Fill,
    pub border: Fill,
}

/// History bars, newest on the right: Coconut at the bottom, the rest of the system above it.
pub struct ResourceChart {
    points: Vec<ChartPoint>,
    colors: ChartColors,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

/// A bar's left and right edges. Whole pixels stop neighbouring bars leaving hairline gaps.
fn bar_span(index: usize, count: usize, width: f32) -> (f32, f32) {
    let bar_width = width / HISTORY_CAPACITY as f32;
    let edge = |bars_from_right: usize| (width - bars_from_right as f32 * bar_width).round();
    (edge(count - index), edge(count - index - 1))
}

impl ResourceChart {
    pub fn new(points: Vec<ChartPoint>, colors: ChartColors) -> Self {
        Self {
            points,
            colors,
            size: None,
            origin: None,
        }
    }

    fn paint_grid(&self, origin: Vector2F, size: Vector2F, ctx: &mut PaintContext) {
        for line in GRID_LINES {
            let y = origin.y() + (size.y() * line).round();
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    vec2f(origin.x(), y),
                    vec2f(size.x(), 1.),
                ))
                .with_background(self.colors.grid);
        }
    }

    fn paint_bars(&self, origin: Vector2F, size: Vector2F, ctx: &mut PaintContext) {
        let bottom = origin.y() + size.y();
        for (index, point) in self.points.iter().enumerate() {
            let (left, right) = bar_span(index, self.points.len(), size.x());
            if right <= left {
                continue;
            }
            let x = origin.x() + left;
            let width = right - left;
            let app_height = (point.app * size.y()).round();
            let other_height = (point.other * size.y()).round();
            if app_height > 0. {
                ctx.scene
                    .draw_rect_without_hit_recording(RectF::new(
                        vec2f(x, bottom - app_height),
                        vec2f(width, app_height),
                    ))
                    .with_background(self.colors.app);
            }
            if other_height > 0. {
                ctx.scene
                    .draw_rect_without_hit_recording(RectF::new(
                        vec2f(x, bottom - app_height - other_height),
                        vec2f(width, other_height),
                    ))
                    .with_background(self.colors.other);
            }
        }
    }
}

impl Element for ResourceChart {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        _ctx: &mut LayoutContext,
        _app: &AppContext,
    ) -> Vector2F {
        self.size = Some(constraint.max);
        constraint.max
    }

    fn after_layout(&mut self, _ctx: &mut AfterLayoutContext, _app: &AppContext) {}

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, _app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        let Some(size) = self.size else {
            return;
        };
        let corners = CornerRadius::with_all(Radius::Pixels(CORNER_RADIUS));

        ctx.scene
            .draw_rect_without_hit_recording(RectF::new(origin, size))
            .with_background(self.colors.background)
            .with_corner_radius(corners);
        self.paint_grid(origin, size, ctx);
        self.paint_bars(origin, size, ctx);
        ctx.scene
            .draw_rect_without_hit_recording(RectF::new(origin, size))
            .with_border(Border::all(1.).with_border_fill(self.colors.border))
            .with_corner_radius(corners);
    }

    fn dispatch_event(
        &mut self,
        _event: &DispatchedEvent,
        _ctx: &mut EventContext,
        _app: &AppContext,
    ) -> bool {
        false
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}

#[cfg(test)]
#[path = "chart_tests.rs"]
mod tests;
