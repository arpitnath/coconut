use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::{Vector2F, vec2f};

use crate::elements::Point;
use crate::event::DispatchedEvent;
use crate::presenter::PositionCache;
use crate::{
    AfterLayoutContext, AppContext, ClipBounds, Element, EventContext, LayoutContext, PaintContext,
    SizeConstraint,
};

/// The side of its anchor an [`Anchored`] element prefers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchoredPlacement {
    /// Below the anchor, left edges aligned.
    BelowStart,
    /// Above the anchor, left edges aligned.
    AboveStart,
    /// Right of the anchor, top edges aligned.
    RightOf,
    /// Left of the anchor, top edges aligned.
    LeftOf,
}

impl AnchoredPlacement {
    fn is_vertical(self) -> bool {
        matches!(self, Self::BelowStart | Self::AboveStart)
    }
}

/// Where an [`Anchored`] child lands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchoredPosition {
    pub origin: Vector2F,
    /// Whether the chosen side holds the child without overlapping the anchor.
    pub fits: bool,
}

/// The largest size a child placed against `anchor` can take on the roomier side of the
/// placement's axis, keeping `margin` from the window edges.
pub fn anchored_max_size(
    anchor: RectF,
    window: Vector2F,
    placement: AnchoredPlacement,
    margin: f32,
) -> Vector2F {
    let lo = Vector2F::splat(margin);
    let hi = window - lo;
    let size = if placement.is_vertical() {
        vec2f(
            hi.x() - lo.x(),
            (hi.y() - anchor.max_y()).max(anchor.min_y() - lo.y()),
        )
    } else {
        vec2f(
            (hi.x() - anchor.max_x()).max(anchor.min_x() - lo.x()),
            hi.y() - lo.y(),
        )
    };
    size.max(Vector2F::zero())
}

/// Places a child of `size` against `anchor`: on the preferred side when it fits, on the
/// opposite side when only that one fits or it has more room, then snapped inside the window
/// with `margin`.
pub fn anchored_position(
    anchor: RectF,
    size: Vector2F,
    window: Vector2F,
    placement: AnchoredPlacement,
    margin: f32,
) -> AnchoredPosition {
    let lo = Vector2F::splat(margin);
    let hi = window - lo;
    let choose = |after_space: f32, before_space: f32, extent: f32, prefer_after: bool| {
        let (fits_after, fits_before) = (extent <= after_space, extent <= before_space);
        let after = if prefer_after {
            fits_after || (!fits_before && after_space >= before_space)
        } else {
            !(fits_before || (!fits_after && before_space >= after_space))
        };
        (after, if after { fits_after } else { fits_before })
    };

    let (origin, fits) = if placement.is_vertical() {
        let (below, fits) = choose(
            hi.y() - anchor.max_y(),
            anchor.min_y() - lo.y(),
            size.y(),
            placement == AnchoredPlacement::BelowStart,
        );
        let y = if below {
            anchor.max_y()
        } else {
            anchor.min_y() - size.y()
        };
        (vec2f(anchor.min_x(), y), fits)
    } else {
        let (right, fits) = choose(
            hi.x() - anchor.max_x(),
            anchor.min_x() - lo.x(),
            size.x(),
            placement == AnchoredPlacement::RightOf,
        );
        let x = if right {
            anchor.max_x()
        } else {
            anchor.min_x() - size.x()
        };
        (vec2f(x, anchor.min_y()), fits)
    };

    AnchoredPosition {
        origin: origin.min(hi - size).max(lo),
        fits,
    }
}

/// An overlay laid out against an anchor rect: measured with the space the window leaves on
/// the roomier side, flipped per axis, snapped to the window with a margin and painted in an
/// unclipped overlay layer. Reports zero size to its parent.
///
/// An optional side child sits right of the placed child, flips left, and is dropped when
/// neither side has room.
pub struct Anchored {
    child: Box<dyn Element>,
    side: Option<Box<dyn Element>>,
    side_gap: f32,
    anchor: RectF,
    relative_to: Option<String>,
    placement: AnchoredPlacement,
    margin: f32,
    height_bounds: Option<(f32, f32)>,
    child_size: Vector2F,
    side_painted: bool,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl Anchored {
    /// `anchor` is relative to this element's paint origin unless [`Self::relative_to`] names a
    /// saved position.
    pub fn new(child: Box<dyn Element>, anchor: RectF, placement: AnchoredPlacement) -> Self {
        Self {
            child,
            side: None,
            side_gap: 0.,
            anchor,
            relative_to: None,
            placement,
            margin: 8.,
            height_bounds: None,
            child_size: Vector2F::zero(),
            side_painted: false,
            size: None,
            origin: None,
        }
    }

    /// Measures `anchor` from the origin of the element saved under `position_id`, read from
    /// this frame when it is painted earlier and from the last frame during layout.
    pub fn relative_to(mut self, position_id: impl Into<String>) -> Self {
        self.relative_to = Some(position_id.into());
        self
    }

    /// Space kept between the child and the window edges.
    pub fn with_margin(mut self, margin: f32) -> Self {
        self.margin = margin;
        self
    }

    /// Bounds the child's height: at most `max`, shrunk to the room left by the window but never
    /// below `min`.
    pub fn with_height_bounds(mut self, min: f32, max: f32) -> Self {
        self.height_bounds = Some((min, max));
        self
    }

    /// Adds a child `gap` pixels beside the placed one: right of it, flipping left, dropped when
    /// neither side has room.
    pub fn with_side_child(mut self, side: Box<dyn Element>, gap: f32) -> Self {
        self.side = Some(side);
        self.side_gap = gap;
        self
    }

    fn window_anchor(&self, origin: Vector2F, position_cache: &PositionCache) -> RectF {
        let base = self
            .relative_to
            .as_ref()
            .and_then(|id| position_cache.get_position(id))
            .map_or(origin, |rect| rect.origin());
        self.anchor + base
    }
}

impl Element for Anchored {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let window = ctx.window_size;
        let anchor = self.window_anchor(Vector2F::zero(), ctx.position_cache);
        let mut max = anchored_max_size(anchor, window, self.placement, self.margin);
        if let Some((min, max_height)) = self.height_bounds {
            max.set_y(max.y().min(max_height).max(min));
        }
        let child_size = self
            .child
            .layout(SizeConstraint::new(Vector2F::zero(), max), ctx, app);
        self.child_size = child_size.min(max);

        if let Some(side) = &mut self.side {
            let side_max = (window - Vector2F::splat(2. * self.margin)).max(Vector2F::zero());
            side.layout(SizeConstraint::new(Vector2F::zero(), side_max), ctx, app);
        }
        self.size = Some(constraint.min);
        constraint.min
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
        if let Some(side) = &mut self.side {
            side.after_layout(ctx, app);
        }
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        let window = ctx.window_size;
        let anchor = self.window_anchor(origin, ctx.position_cache);
        let placed =
            anchored_position(anchor, self.child_size, window, self.placement, self.margin);
        let child_rect = RectF::new(placed.origin, self.child_size);

        ctx.scene.start_overlay_layer(ClipBounds::None);
        ctx.scene
            .start_layer(ClipBounds::BoundedBy(child_rect.dilate(1.)));
        self.child.paint(placed.origin, ctx, app);
        ctx.scene.stop_layer();

        self.side_painted = false;
        if let Some(side) = &mut self.side
            && let Some(side_size) = side.size()
        {
            let beside = anchored_position(
                child_rect.dilate(vec2f(self.side_gap, 0.)),
                side_size,
                window,
                AnchoredPlacement::RightOf,
                self.margin,
            );
            if beside.fits {
                side.paint(beside.origin, ctx, app);
                self.side_painted = true;
            }
        }
        ctx.scene.stop_layer();
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        let mut handled = self.child.dispatch_event(event, ctx, app);
        if self.side_painted
            && let Some(side) = &mut self.side
        {
            handled |= side.dispatch_event(event, ctx, app);
        }
        handled
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }

    #[cfg(any(test, feature = "test-util"))]
    fn debug_text_content(&self) -> Option<String> {
        self.child.debug_text_content()
    }
}

#[cfg(test)]
#[path = "anchored_tests.rs"]
mod tests;
