//! The striped table background.
use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::{Vector2F, vec2f};
use warpui::elements::{Fill, Point, UniformListState};
use warpui::event::DispatchedEvent;
use warpui::{
    AfterLayoutContext, AppContext, Element, EventContext, LayoutContext, PaintContext,
    SizeConstraint,
};

/// Alternating bands behind a scrolling list, continuing below the last row.
pub struct StripedRows {
    child: Box<dyn Element>,
    list_state: UniformListState,
    row_height: f32,
    stripe: Fill,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

/// The visible stripes as (top, height), clipped because the list scrolls by fractions of a row.
fn stripe_bands(scroll_top: f32, row_height: f32, viewport_height: f32) -> Vec<(f32, f32)> {
    let first_row = scroll_top.floor() as usize;
    let offset = scroll_top.fract() * row_height;
    let mut bands = Vec::new();
    let mut row = first_row;
    loop {
        let top = (row - first_row) as f32 * row_height - offset;
        if top >= viewport_height {
            return bands;
        }
        if row % 2 == 1 {
            let visible_top = top.max(0.);
            let visible_bottom = (top + row_height).min(viewport_height);
            bands.push((visible_top, visible_bottom - visible_top));
        }
        row += 1;
    }
}

impl StripedRows {
    pub fn new(
        child: Box<dyn Element>,
        list_state: UniformListState,
        row_height: f32,
        stripe: Fill,
    ) -> Self {
        Self {
            child,
            list_state,
            row_height,
            stripe,
            size: None,
            origin: None,
        }
    }
}

impl Element for StripedRows {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        self.child.layout(constraint, ctx, app);
        self.size = Some(constraint.max);
        constraint.max
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        if let Some(size) = self.size {
            let scroll_top = self.list_state.scroll_top().as_f64() as f32;
            for (top, height) in stripe_bands(scroll_top, self.row_height, size.y()) {
                ctx.scene
                    .draw_rect_without_hit_recording(RectF::new(
                        vec2f(origin.x(), origin.y() + top),
                        vec2f(size.x(), height),
                    ))
                    .with_background(self.stripe);
            }
        }
        self.child.paint(origin, ctx, app);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}

#[cfg(test)]
#[path = "striped_rows_tests.rs"]
mod tests;
