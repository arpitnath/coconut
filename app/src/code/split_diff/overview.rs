use pathfinder_color::ColorU;
use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::{Vector2F, vec2f};
use warpui::elements::Point;
use warpui::event::{DispatchedEvent, Event};
use warpui::{
    AfterLayoutContext, AppContext, Element, EventContext, LayoutContext, PaintContext,
    SizeConstraint,
};

use super::SplitDiffAction;

const MIN_MARK_HEIGHT: f32 = 2.;

/// A change's place in the strip, as fractions of the aligned document's height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub top: f32,
    pub bottom: f32,
    pub color: ColorU,
}

/// The narrow column beside the split view marking where changes are; a click scrolls there.
pub struct OverviewStrip {
    marks: Vec<Mark>,
    /// The share of the strip's height the document spans, below 1 when it fits in the view.
    extent: f32,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl OverviewStrip {
    pub fn new(marks: Vec<Mark>, extent: f32) -> Self {
        Self {
            marks,
            extent: extent.clamp(0., 1.),
            size: None,
            origin: None,
        }
    }
}

impl Element for OverviewStrip {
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
        let document_height = size.y() * self.extent;
        for mark in &self.marks {
            let top = mark.top * document_height;
            let height = ((mark.bottom - mark.top) * document_height).max(MIN_MARK_HEIGHT);
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    vec2f(origin.x(), origin.y() + top),
                    vec2f(size.x(), height),
                ))
                .with_background(mark.color);
        }
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        _app: &AppContext,
    ) -> bool {
        let (Some(z_index), Some(bounds)) = (self.z_index(), self.bounds()) else {
            return false;
        };
        match event.at_z_index(z_index, ctx) {
            Some(Event::LeftMouseDown { position, .. }) if bounds.contains_point(*position) => {
                let document_height = (bounds.height() * self.extent).max(1.);
                let fraction = ((position.y() - bounds.min_y()) / document_height).min(1.);
                ctx.dispatch_typed_action(SplitDiffAction::Reveal(fraction));
                true
            }
            _ => false,
        }
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}
