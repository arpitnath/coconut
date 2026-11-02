use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::vec2f;

use super::{AnchoredPlacement, anchored_max_size, anchored_position};

const WINDOW: (f32, f32) = (800., 600.);
const MARGIN: f32 = 8.;

fn line_at(x: f32, y: f32) -> RectF {
    RectF::new(vec2f(x, y), vec2f(10., 20.))
}

fn place(anchor: RectF, size: (f32, f32), placement: AnchoredPlacement) -> (f32, f32, bool) {
    let placed = anchored_position(
        anchor,
        vec2f(size.0, size.1),
        vec2f(WINDOW.0, WINDOW.1),
        placement,
        MARGIN,
    );
    (placed.origin.x(), placed.origin.y(), placed.fits)
}

#[test]
fn below_stays_below_when_it_fits() {
    assert_eq!(
        place(
            line_at(100., 100.),
            (300., 200.),
            AnchoredPlacement::BelowStart
        ),
        (100., 120., true)
    );
}

#[test]
fn below_flips_above_near_the_bottom() {
    assert_eq!(
        place(
            line_at(100., 500.),
            (300., 200.),
            AnchoredPlacement::BelowStart
        ),
        (100., 300., true)
    );
}

#[test]
fn above_flips_below_near_the_top() {
    assert_eq!(
        place(
            line_at(100., 40.),
            (300., 100.),
            AnchoredPlacement::AboveStart
        ),
        (100., 60., true)
    );
}

#[test]
fn neither_side_fits_picks_the_roomier_one_and_snaps() {
    let (x, y, fits) = place(
        line_at(100., 250.),
        (300., 400.),
        AnchoredPlacement::BelowStart,
    );
    assert!(!fits);
    assert_eq!(x, 100.);
    assert_eq!(y, WINDOW.1 - MARGIN - 400.);
}

#[test]
fn right_flips_left_and_is_marked_unfit_when_neither_fits() {
    let menu = RectF::new(vec2f(500., 100.), vec2f(250., 200.));
    assert_eq!(
        place(menu, (360., 200.), AnchoredPlacement::RightOf),
        (140., 100., true)
    );

    let wide_menu = RectF::new(vec2f(200., 100.), vec2f(420., 200.));
    let (_, _, fits) = place(wide_menu, (360., 200.), AnchoredPlacement::RightOf);
    assert!(!fits);
}

#[test]
fn snaps_horizontally_inside_the_window() {
    let (x, _, _) = place(
        line_at(700., 100.),
        (300., 100.),
        AnchoredPlacement::BelowStart,
    );
    assert_eq!(x, WINDOW.0 - MARGIN - 300.);

    let (x, _, _) = place(
        line_at(0., 100.),
        (900., 100.),
        AnchoredPlacement::BelowStart,
    );
    assert_eq!(x, MARGIN);
}

#[test]
fn max_size_uses_the_roomier_side() {
    let window = vec2f(WINDOW.0, WINDOW.1);
    let size = anchored_max_size(
        line_at(100., 400.),
        window,
        AnchoredPlacement::BelowStart,
        MARGIN,
    );
    assert_eq!(size, vec2f(WINDOW.0 - 2. * MARGIN, 400. - MARGIN));

    let size = anchored_max_size(
        line_at(100., 100.),
        window,
        AnchoredPlacement::AboveStart,
        MARGIN,
    );
    assert_eq!(size.y(), WINDOW.1 - MARGIN - 120.);

    let size = anchored_max_size(
        line_at(100., 100.),
        window,
        AnchoredPlacement::RightOf,
        MARGIN,
    );
    assert_eq!(
        size,
        vec2f(WINDOW.0 - MARGIN - 110., WINDOW.1 - 2. * MARGIN)
    );
}
