use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, DraggableState, Empty, Flex, MainAxisSize,
    MouseStateHandle, ParentElement, Shrinkable,
};
use warpui::Element;

use super::{FOLDER_INDENT, FileTreeItem, ITEM_PADDING};
use crate::appearance::Appearance;
use crate::code::icon_from_file_path;
use crate::ui_components::icons::Icon;
use crate::ui_components::item_highlight::{ImageOrIcon, ItemHighlightState};

impl FileTreeItem {
    pub(super) fn to_render_state(
        &self,
        is_expanded: Option<bool>,
        appearance: &Appearance,
    ) -> RenderState {
        match self {
            FileTreeItem::File {
                metadata,
                mouse_state_handle,
                depth,
                draggable_state,
            } => {
                let display_name = metadata
                    .path
                    .file_name()
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| String::from("File"));

                let icon_from_file_path =
                    icon_from_file_path(metadata.path.as_str(), appearance).map(ImageOrIcon::Image);

                RenderState {
                    display_name,
                    icon: icon_from_file_path.unwrap_or(ImageOrIcon::Icon(Icon::File)),
                    is_expanded,
                    depth: *depth,
                    mouse_state: mouse_state_handle.clone(),
                    draggable_state: draggable_state.clone(),
                    is_ignored: metadata.ignored,
                }
            }
            FileTreeItem::DirectoryHeader {
                directory,
                mouse_state_handle,
                depth,
                draggable_state,
            } => {
                let display_name = directory
                    .path
                    .file_name()
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| String::from("Folder"));
                RenderState {
                    display_name,
                    icon: ImageOrIcon::Icon(Icon::Folder),
                    is_expanded,
                    depth: *depth,
                    mouse_state: mouse_state_handle.clone(),
                    draggable_state: draggable_state.clone(),
                    is_ignored: directory.ignored,
                }
            }
        }
    }
}

/// One file tree row: indent, chevron, icon and `label`, then `trailing` on the right.
pub fn render_tree_row(
    icon: ImageOrIcon,
    is_expanded: Option<bool>,
    depth: usize,
    label: Box<dyn Element>,
    trailing: Vec<Box<dyn Element>>,
    highlight: ItemHighlightState,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let color = highlight.text_and_icon_color(appearance);
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center);
    if depth > 0 {
        row.add_child(
            ConstrainedBox::new(Empty::new().finish())
                .with_width(depth as f32 * FOLDER_INDENT)
                .finish(),
        );
    }
    let chevron = match is_expanded {
        Some(true) => Icon::ChevronDown.to_warpui_icon(color.into()).finish(),
        Some(false) => Icon::ChevronRight.to_warpui_icon(color.into()).finish(),
        None => Empty::new().finish(),
    };
    let icon = match icon {
        ImageOrIcon::Icon(icon) => icon.to_warpui_icon(color.into()).finish(),
        ImageOrIcon::Image(image) => image,
    };
    for (element, margin) in [(chevron, 4.), (icon, 8.)] {
        row.add_child(
            Container::new(
                ConstrainedBox::new(element)
                    .with_width(FOLDER_INDENT)
                    .with_height(FOLDER_INDENT)
                    .finish(),
            )
            .with_margin_right(margin)
            .finish(),
        );
    }
    row.add_child(Shrinkable::new(1., label).finish());
    for element in trailing {
        row.add_child(Container::new(element).with_margin_left(6.).finish());
    }
    let mut container = Container::new(row.finish())
        .with_padding_top(ITEM_PADDING)
        .with_padding_bottom(ITEM_PADDING)
        .with_padding_left(8.)
        .with_padding_right(8.);
    if let Some(background) = highlight.background_color(appearance) {
        container = container.with_background(background);
    }
    if let Some(radius) = highlight.corner_radius() {
        container = container.with_corner_radius(radius);
    }
    container.finish()
}

pub(super) struct RenderState {
    pub display_name: String,
    pub icon: ImageOrIcon,
    pub is_expanded: Option<bool>,
    pub depth: usize,
    pub mouse_state: MouseStateHandle,
    pub draggable_state: DraggableState,
    pub is_ignored: bool,
}
