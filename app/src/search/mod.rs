pub mod action;
pub(crate) mod async_snapshot_data_source;
pub mod binding_source;
pub mod command_palette;
pub mod command_search;
pub mod files;
mod filter_chip_renderer;
mod palette_styles;
mod search_bar;
pub mod search_results_menu;
mod workflows;

pub use data_source::QueryFilter;
use filter_chip_renderer::FilterChipRenderer;
pub use item::SearchItem;
pub use mixer::SyncDataSource;
pub use result_renderer::ItemHighlightState;
// Re-export core search types.
pub use warp_search_core::*;
pub use workflows::fuzzy_match::FuzzyMatchWorkflowResult;

use pathfinder_color::ColorU;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::color::ContrastingColor;
use warp_core::ui::color::contrast::MinimumAllowedContrast;
use warp_core::ui::theme::Fill;

/// Icon tint for a local object kind, contrast-adjusted against the palette surface.
pub(crate) fn object_icon_color(appearance: &Appearance, color: impl Into<Fill>) -> ColorU {
    let color: Fill = color.into();
    color
        .on_background(
            appearance.theme().surface_1(),
            MinimumAllowedContrast::NonText,
        )
        .into()
}
