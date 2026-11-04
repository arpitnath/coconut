//! Where each column of the editor gutter sits, from left to right: space for a breakpoint dot,
//! line numbers, change bar, button slots, then a gap before the code.

/// Room to the left of the line numbers for a breakpoint dot.
pub const BREAKPOINT_COLUMN_WIDTH: f32 = 14.;
/// Space between the line numbers and the change bar.
const BAR_GAP_BEFORE: f32 = 6.;
/// Space between the change bar and the first button slot.
const BAR_GAP_AFTER: f32 = 2.;
/// Room for the change bar at its widest, since it widens on hover.
pub const BAR_COLUMN_WIDTH: f32 = 5.;
/// Space between the last gutter column and the code.
const CODE_GAP: f32 = 3.;

/// A fixed position for a gutter button, so buttons never shift when others are hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GutterSlot {
    Revert,
    /// Kept empty for now; a copy-context button will go here.
    CopyContext,
    Comment,
}

impl GutterSlot {
    const ORDER: [Self; 3] = [Self::Revert, Self::CopyContext, Self::Comment];
}

/// Which button slots a gutter reserves space for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GutterSlots {
    pub revert: bool,
    pub copy_context: bool,
    pub comment: bool,
}

impl GutterSlots {
    fn contains(self, slot: GutterSlot) -> bool {
        match slot {
            GutterSlot::Revert => self.revert,
            GutterSlot::CopyContext => self.copy_context,
            GutterSlot::Comment => self.comment,
        }
    }

    fn count(self) -> usize {
        GutterSlot::ORDER
            .into_iter()
            .filter(|slot| self.contains(*slot))
            .count()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GutterLayout {
    /// The breakpoint column plus the largest line number. Numbers are right-aligned in it.
    pub number_width: f32,
    pub bar_x: f32,
    /// Width of one character of code.
    pub char_width: f32,
    slots_x: f32,
    slot_width: f32,
    slots: GutterSlots,
    pub width: f32,
}

impl GutterLayout {
    pub fn new(
        max_line_number: usize,
        char_width: f32,
        slots: GutterSlots,
        slot_width: f32,
    ) -> Self {
        let number_width =
            BREAKPOINT_COLUMN_WIDTH + digit_count(max_line_number) as f32 * char_width;
        let bar_x = number_width + BAR_GAP_BEFORE;
        let slots_x = bar_x + BAR_COLUMN_WIDTH + BAR_GAP_AFTER;
        let width = slots_x + slots.count() as f32 * slot_width + CODE_GAP;
        Self {
            number_width,
            bar_x,
            char_width,
            slots_x,
            slot_width,
            slots,
            width,
        }
    }

    /// The left edge of a slot, or `None` if this gutter doesn't reserve it.
    pub fn slot_x(&self, slot: GutterSlot) -> Option<f32> {
        if !self.slots.contains(slot) {
            return None;
        }
        let index = GutterSlot::ORDER
            .into_iter()
            .take_while(|other| *other != slot)
            .filter(|other| self.slots.contains(*other))
            .count();
        Some(self.slots_x + index as f32 * self.slot_width)
    }
}

fn digit_count(number: usize) -> usize {
    number.checked_ilog10().unwrap_or(0) as usize + 1
}

#[cfg(test)]
#[path = "gutter_layout_tests.rs"]
mod tests;
