use super::{BAR_COLUMN_WIDTH, GutterLayout, GutterSlot, GutterSlots};

const CHAR: f32 = 8.;
const SLOT: f32 = 20.;

#[test]
fn the_number_column_fits_the_largest_number_plus_one_space() {
    let width = |max_line_number| {
        GutterLayout::new(max_line_number, CHAR, GutterSlots::default(), SLOT).number_width
    };
    assert_eq!(width(9), 2. * CHAR);
    assert_eq!(width(10), 3. * CHAR);
    assert_eq!(width(200), 4. * CHAR);
    assert_eq!(width(1500), 5. * CHAR);
    assert_eq!(width(0), 2. * CHAR);
}

#[test]
fn the_change_bar_sits_just_after_the_numbers() {
    let layout = GutterLayout::new(200, CHAR, GutterSlots::default(), SLOT);
    assert_eq!(layout.bar_x, 4. * CHAR + 2.);
    assert_eq!(layout.width, layout.bar_x + BAR_COLUMN_WIDTH + 2. + CHAR);
}

#[test]
fn slots_keep_their_order_and_reserve_width() {
    let slots = GutterSlots {
        revert: true,
        copy_context: true,
        comment: true,
    };
    let layout = GutterLayout::new(200, CHAR, slots, SLOT);
    let revert = layout.slot_x(GutterSlot::Revert).unwrap();
    assert_eq!(layout.slot_x(GutterSlot::CopyContext), Some(revert + SLOT));
    assert_eq!(layout.slot_x(GutterSlot::Comment), Some(revert + 2. * SLOT));
    assert_eq!(layout.width, revert + 3. * SLOT + CHAR);
}

#[test]
fn a_missing_slot_takes_no_space() {
    let slots = GutterSlots {
        revert: false,
        copy_context: true,
        comment: true,
    };
    let layout = GutterLayout::new(200, CHAR, slots, SLOT);
    assert_eq!(layout.slot_x(GutterSlot::Revert), None);
    let copy_context = layout.slot_x(GutterSlot::CopyContext).unwrap();
    assert_eq!(
        layout.slot_x(GutterSlot::Comment),
        Some(copy_context + SLOT)
    );
}
