//! ⌘K: every action and, as you type, files in the whole repo, this PR's first.

use pathfinder_geometry::vector::vec2f;
use warpui::elements::{
    Border, ChildAnchor, ChildView, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment,
    Expanded, Flex, Hoverable, MainAxisSize, MouseStateHandle, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, Radius, Text,
};
use warpui::platform::Cursor;
use warpui::{Element, ViewHandle};

use super::view::ReviewAction;
use crate::appearance::Appearance;
use crate::editor::EditorView;

const WIDTH: f32 = 640.;
const MAX_ROWS: usize = 25;
const FONT_SIZE: f32 = 12.;

pub struct PaletteRow {
    pub kind: String,
    pub label: String,
    /// The directory of a file row.
    pub sub: Option<String>,
    pub hint: Option<&'static str>,
    pub action: ReviewAction,
    /// Extra words an action matches on.
    pub terms: &'static str,
}

pub struct Palette {
    pub input: ViewHandle<EditorView>,
    pub index: usize,
    mouse_states: Vec<MouseStateHandle>,
}

impl Palette {
    pub fn new(input: ViewHandle<EditorView>) -> Self {
        Self {
            input,
            index: 0,
            mouse_states: (0..MAX_ROWS).map(|_| Default::default()).collect(),
        }
    }

    /// Actions matching `query`, then up to 20 files; every action when nothing is typed.
    pub fn filter(query: &str, actions: Vec<PaletteRow>, files: Vec<PaletteRow>) -> Vec<PaletteRow> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return actions;
        }
        let mut rows: Vec<PaletteRow> = actions
            .into_iter()
            .filter(|row| format!("{} {}", row.label, row.terms).to_lowercase().contains(&query))
            .take(5)
            .collect();
        rows.extend(files.into_iter().take(20));
        rows
    }

    pub fn render(
        &self,
        rows: &[PaletteRow],
        file_count: usize,
        appearance: &Appearance,
    ) -> (Box<dyn Element>, OffsetPositioning) {
        let theme = appearance.theme();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let text = theme.active_ui_text_color().into_solid();
        let accent = theme.accent().into_solid();
        let mono = appearance.monospace_font_family();
        let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        if rows.is_empty() {
            list.add_child(
                Container::new(
                    Text::new_inline(
                        format!("type a file name, or an action · {file_count} files in the repo"),
                        appearance.ui_font_family(),
                        FONT_SIZE,
                    )
                    .with_color(muted)
                    .finish(),
                )
                .with_uniform_padding(12.)
                .finish(),
            );
        }
        for (index, (row, mouse_state)) in rows.iter().zip(&self.mouse_states).enumerate() {
            let selected = index == self.index;
            let action = row.action.clone();
            let mut line = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    ConstrainedBox::new(
                        Text::new_inline(row.kind.clone(), mono, FONT_SIZE - 1.)
                            .with_color(accent)
                            .finish(),
                    )
                    .with_width(64.)
                    .finish(),
                )
                .with_child(
                    Text::new_inline(row.label.clone(), mono, FONT_SIZE)
                        .with_color(text)
                        .finish(),
                );
            let sub = row.sub.clone().unwrap_or_default();
            line.add_child(
                Expanded::new(
                    1.,
                    Container::new(
                        Text::new_inline(sub, mono, FONT_SIZE)
                            .with_color(muted)
                            .finish(),
                    )
                    .with_margin_left(10.)
                    .finish(),
                )
                .finish(),
            );
            if let Some(hint) = row.hint {
                line.add_child(kbd(hint, appearance));
            }
            list.add_child(
                Hoverable::new(mouse_state.clone(), move |state| {
                    let mut row = Container::new(line.finish())
                        .with_horizontal_padding(14.)
                        .with_vertical_padding(6.);
                    if selected || state.is_hovered() {
                        row = row.with_background(theme.background());
                    }
                    row.finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
                .finish(),
            );
        }
        let heading = Container::new(
            Text::new_inline("OPEN, SEARCH, ACTIONS", appearance.ui_font_family(), 11.)
                .with_color(muted)
                .finish(),
        )
        .with_horizontal_padding(14.)
        .with_vertical_padding(4.)
        .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
        .finish();
        let input = Container::new(ChildView::new(&self.input).finish())
            .with_horizontal_padding(14.)
            .with_vertical_padding(10.)
            .with_background(theme.background())
            .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
            .finish();
        let body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(heading)
            .with_child(input)
            .with_child(list.finish())
            .finish();
        let element = ConstrainedBox::new(
            Container::new(body)
                .with_background(theme.surface_2())
                .with_border(Border::all(1.).with_border_fill(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)))
                .finish(),
        )
        .with_width(WIDTH)
        .finish();
        let position = OffsetPositioning::offset_from_parent(
            vec2f(0., 80.),
            ParentOffsetBounds::Unbounded,
            ParentAnchor::TopMiddle,
            ChildAnchor::TopMiddle,
        );
        (element, position)
    }
}

/// A key cap.
pub fn kbd(key: &str, appearance: &Appearance) -> Box<dyn Element> {
    let theme = appearance.theme();
    Container::new(
        Text::new_inline(key.to_string(), appearance.monospace_font_family(), 11.)
            .with_color(theme.active_ui_text_color().into_solid())
            .finish(),
    )
    .with_horizontal_padding(5.)
    .with_vertical_padding(1.)
    .with_background(theme.outline())
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
    .finish()
}
