#![cfg_attr(target_family = "wasm", allow(dead_code))]

mod overview;

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use pathfinder_color::ColorU;
use warp_editor::content::buffer::InitialBufferState;
use warp_editor::model::CoreEditorModel;
use warp_editor::multiline::{LF, MultilineString};
use warp_editor::render::element::VerticalExpansionBehavior;
use warp_editor::render::model::RenderState;
use warpui::elements::new_scrollable::ScrollableAppearance;
use pathfinder_geometry::vector::vec2f;
use warp_editor::render::model::{LineCount, RenderLineLocation};
use warpui::elements::{
    Align, Border, ChildAnchor, ChildView, ConstrainedBox, Container, CornerRadius,
    CrossAxisAlignment, DragBarSide, Expanded, Flex, Hoverable, MainAxisAlignment, MainAxisSize,
    MouseStateHandle, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, Radius,
    Rect, Resizable, ResizableStateHandle, SavePosition, ScrollbarWidth, Stack, Text,
    resizable_state_handle,
};
use warpui::platform::Cursor;
use warpui::units::IntoPixels;
use warpui::{
    Action, AppContext, Element, Entity, ModelHandle, SingletonEntity, TypedActionView, View,
    ViewContext, ViewHandle,
};

use self::overview::{Mark, OverviewStrip};
use super::editor::diff::{SideBySideHunk, add_color, remove_color, replace_color};
use super::editor::model::SplitPane;
use super::editor::view::{
    CodeEditorEvent, CodeEditorRenderOptions, CodeEditorView, CodeEditorViewAction,
};
use crate::appearance::Appearance;
use crate::editor::InteractionState;

const OVERVIEW_WIDTH: f32 = 10.;
const DIVIDER_WIDTH: f32 = 1.;
const FILLER_ALPHA: u8 = 18;
const DEFAULT_BASE_RATIO: f32 = 0.4;
const MIN_BASE_RATIO: f32 = 0.2;
const MAX_BASE_RATIO: f32 = 0.8;
const TOGGLE_FONT_SIZE: f32 = 12.;
const REVERT_BUTTON_SIZE: f32 = 16.;

/// What one pane of a split diff marks: its changed lines, the changed characters within them
/// as (first line of the change, characters across its lines), and the empty rows inserted
/// before a line to stay level with the other pane.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SplitSide {
    pub changed: Vec<Range<usize>>,
    pub words: Vec<(usize, Range<usize>)>,
    pub fillers: Vec<(usize, usize)>,
}

/// The base pane's and the current pane's marks for `hunks`. A change shorter than its other
/// side is padded below its last line.
pub fn split_sides(hunks: &[SideBySideHunk]) -> (SplitSide, SplitSide) {
    let mut base = SplitSide::default();
    let mut current = SplitSide::default();
    for hunk in hunks {
        let (base_len, current_len) = (hunk.base.len(), hunk.current.len());
        if base_len > 0 {
            base.changed.push(hunk.base.clone());
        }
        if current_len > 0 {
            current.changed.push(hunk.current.clone());
        }
        base.words.extend(
            hunk.base_words
                .iter()
                .map(|word| (hunk.base.start, word.clone())),
        );
        current.words.extend(
            hunk.current_words
                .iter()
                .map(|word| (hunk.current.start, word.clone())),
        );
        if current_len > base_len {
            base.fillers.push((hunk.base.end, current_len - base_len));
        } else if base_len > current_len {
            current.fillers.push((hunk.current.end, base_len - current_len));
        }
    }
    (base, current)
}

/// The colour of the empty rows that keep the two panes level.
pub(crate) fn filler_color(appearance: &Appearance) -> ColorU {
    let mut color = appearance.theme().foreground().into_solid();
    color.a = FILLER_ALPHA;
    color
}

/// Where each change sits in the aligned rows of the split view, as fractions of its height.
fn overview_marks(
    hunks: &[SideBySideHunk],
    base_lines: usize,
    agent_lines: &[bool],
    appearance: &Appearance,
) -> Vec<Mark> {
    let padding: usize = hunks
        .iter()
        .map(|hunk| hunk.current.len().saturating_sub(hunk.base.len()))
        .sum();
    let total = (base_lines + padding).max(1) as f32;
    let green = ColorU::from(appearance.theme().terminal_colors().normal.green);
    let is_agent = |line: usize| agent_lines.get(line).copied().unwrap_or(false);
    let mut padding_above = 0;
    let mut marks = Vec::new();
    for hunk in hunks {
        let top = hunk.base.start + padding_above;
        let rows = hunk.base.len().max(hunk.current.len()).max(1);
        padding_above += hunk.current.len().saturating_sub(hunk.base.len());
        let mark = |first: usize, rows: usize, color| Mark {
            top: first as f32 / total,
            bottom: (first + rows) as f32 / total,
            color,
        };
        if !hunk.current.is_empty() && hunk.current.clone().all(is_agent) {
            marks.push(mark(top, rows, green));
            continue;
        }
        let color = if hunk.base.is_empty() {
            add_color(appearance)
        } else if hunk.current.is_empty() {
            remove_color(appearance)
        } else {
            replace_color(appearance)
        };
        marks.push(mark(top, rows, color));
        let mut run_start = None;
        for line in hunk.current.clone().chain(std::iter::once(hunk.current.end)) {
            let agent = line < hunk.current.end && is_agent(line);
            match (agent, run_start) {
                (true, None) => run_start = Some(line),
                (false, Some(start)) => {
                    marks.push(mark(top + start - hunk.current.start, line - start, green));
                    run_start = None;
                }
                _ => {}
            }
        }
    }
    marks
}

/// The `Side by side | Inline` switch shown at the top right of a diff; `select` gives the action
/// a click dispatches, with whether side by side was picked.
pub fn render_layout_toggle<A: Action + Clone>(
    side_by_side: bool,
    mouse_states: &[MouseStateHandle; 2],
    select: impl Fn(bool) -> A,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let mut row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
    for (index, (label, value)) in [("Side by side", true), ("Inline", false)]
        .into_iter()
        .enumerate()
    {
        if index > 0 {
            row.add_child(
                Text::new_inline("|", appearance.ui_font_family(), TOGGLE_FONT_SIZE)
                    .with_color(theme.disabled_ui_text_color().into_solid())
                    .finish(),
            );
        }
        let active = value == side_by_side;
        let action = select(value);
        row.add_child(
            Hoverable::new(mouse_states[index].clone(), move |state| {
                let color = if active || state.is_hovered() {
                    theme.active_ui_text_color()
                } else {
                    theme.nonactive_ui_text_color()
                };
                Container::new(
                    Text::new_inline(label, appearance.ui_font_family(), TOGGLE_FONT_SIZE)
                        .with_color(color.into_solid())
                        .finish(),
                )
                .with_horizontal_padding(6.)
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
            .finish(),
        );
    }
    Container::new(
        Flex::row()
            .with_main_axis_alignment(MainAxisAlignment::End)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(row.finish())
            .finish(),
    )
    .with_vertical_padding(3.)
    .with_padding_right(OVERVIEW_WIDTH)
    .finish()
}

#[derive(Debug, Clone, PartialEq)]
pub enum SplitDiffAction {
    /// Scroll so this fraction of the document's height is in the middle of the view.
    Reveal(f32),
    /// Put back the base lines of the change at these current lines.
    RevertHunk(Range<usize>),
}

/// A live editor beside a read-only copy of its diff base, line for line: the base on the left,
/// the editor on the right, scrolled together, with an overview strip of the changes.
pub struct SplitDiffView {
    live: ViewHandle<CodeEditorView>,
    base: ViewHandle<CodeEditorView>,
    live_anchor_id: String,
    base_width: ResizableStateHandle,
    base_text: Option<Arc<MultilineString<LF>>>,
    hunks: Vec<SideBySideHunk>,
    show_revert: bool,
    revert_mouse_states: Vec<MouseStateHandle>,
    base_lines: usize,
    /// The scroll positions (top, left) of the live and base panes after the last sync.
    synced: [(f32, f32); 2],
    /// Per line of the live pane, whether an agent session wrote it.
    agent_lines: Vec<bool>,
}

impl SplitDiffView {
    pub fn set_agent_lines(&mut self, lines: Vec<bool>, ctx: &mut ViewContext<Self>) {
        self.agent_lines = lines;
        ctx.notify();
    }

    /// `live_anchor_id` names the saved position around the live pane, which the live editor's
    /// owner anchors its overlays to.
    pub fn new(
        live: ViewHandle<CodeEditorView>,
        path: Option<&Path>,
        live_anchor_id: String,
        show_revert: bool,
        ctx: &mut ViewContext<Self>,
    ) -> Self {
        let base = ctx.add_typed_action_view(|ctx| {
            let mut editor = CodeEditorView::new(
                None,
                None,
                CodeEditorRenderOptions::new(VerticalExpansionBehavior::FillMaxHeight),
                ctx,
            )
            .with_horizontal_scrollbar_appearance(ScrollableAppearance::new(
                ScrollbarWidth::Auto,
                true,
            ));
            editor.set_vertical_scrollbar_appearance(ScrollableAppearance::new(
                ScrollbarWidth::None,
                true,
            ));
            editor.set_show_nav_bar(false);
            editor.set_interaction_state(InteractionState::Selectable, ctx);
            if let Some(path) = path {
                editor.set_language_with_local_path(path, ctx);
            }
            editor
        });
        live.update(ctx, |editor, ctx| {
            editor.set_split_pane(Some(SplitPane::Live), ctx)
        });

        ctx.subscribe_to_view(&live, |me, _, event, ctx| {
            if let CodeEditorEvent::DiffUpdated = event {
                me.refresh(ctx);
            }
        });
        ctx.subscribe_to_view(&base, |me, _, event, ctx| {
            if let CodeEditorEvent::Focused = event {
                me.live.update(ctx, |_, ctx| ctx.emit(CodeEditorEvent::Focused));
            }
        });
        let live_render = render_state(&live, ctx);
        let base_render = render_state(&base, ctx);
        ctx.observe(&live_render, |me, _, ctx| {
            me.sync_scroll(ctx);
            ctx.notify();
        });
        ctx.observe(&base_render, |me, _, ctx| me.sync_scroll(ctx));

        let mut view = Self {
            live,
            base,
            live_anchor_id,
            base_width: resizable_state_handle(0.),
            base_text: None,
            hunks: Vec::new(),
            show_revert,
            revert_mouse_states: Vec::new(),
            base_lines: 0,
            synced: [(0., 0.); 2],
            agent_lines: Vec::new(),
        };
        view.refresh(ctx);
        view
    }

    /// Hands the live editor back to plain rendering, for when this view is dropped.
    pub fn detach(&self, ctx: &mut ViewContext<Self>) {
        self.live
            .update(ctx, |editor, ctx| editor.set_split_pane(None, ctx));
    }

    fn refresh(&mut self, ctx: &mut ViewContext<Self>) {
        let (base_text, hunks) = {
            let diff = self.live.as_ref(ctx).model.as_ref(ctx).diff().as_ref(ctx);
            (diff.base(), diff.diff_status().side_by_side_hunks())
        };
        let Some(base_text) = base_text else {
            return;
        };
        if !self
            .base_text
            .as_ref()
            .is_some_and(|text| Arc::ptr_eq(text, &base_text) || **text == *base_text)
        {
            self.base.update(ctx, |editor, ctx| {
                editor.reset(InitialBufferState::plain_text(base_text.as_str()), ctx)
            });
            self.base_lines = base_text.lines().count();
            self.base_text = Some(base_text);
        }
        let (base_side, _) = split_sides(&hunks);
        self.revert_mouse_states
            .resize_with(hunks.len(), Default::default);
        self.hunks = hunks;
        self.base.update(ctx, |editor, ctx| {
            editor.set_split_pane(Some(SplitPane::Base(base_side)), ctx)
        });
        ctx.notify();
    }

    /// Copies the scroll position of the pane that moved to the other. The live pane leads unless
    /// only the base pane moved while both are the same height; they differ between a base reset
    /// and its filler rows being laid out.
    fn sync_scroll(&mut self, ctx: &mut ViewContext<Self>) {
        let live = render_state(&self.live, ctx);
        let base = render_state(&self.base, ctx);
        let aligned = (live.as_ref(ctx).height() - base.as_ref(ctx).height())
            .as_f32()
            .abs()
            < 1.;
        let live_position = scroll_position(&live, ctx);
        let base_position = scroll_position(&base, ctx);
        if same_position(live_position, base_position) {
            self.synced = [live_position, base_position];
            return;
        }
        let base_moved = aligned && !same_position(base_position, self.synced[1]);
        let live_moved = !same_position(live_position, self.synced[0]);
        let (to, (top, left)) = if base_moved && !live_moved {
            (&live, base_position)
        } else {
            (&base, live_position)
        };
        to.update(ctx, |render_state, ctx| {
            let viewport = render_state.viewport();
            let dy = viewport.scroll_top().as_f32() - top;
            let dx = viewport.scroll_left().as_f32() - left;
            if dy.abs() >= 0.5 {
                render_state.scroll(dy.into_pixels(), ctx);
            }
            if dx.abs() >= 0.5 {
                render_state.scroll_horizontal(dx.into_pixels(), ctx);
            }
        });
        self.synced = [scroll_position(&live, ctx), scroll_position(&base, ctx)];
    }

    fn reveal(&mut self, fraction: f32, ctx: &mut ViewContext<Self>) {
        let live = render_state(&self.live, ctx);
        live.update(ctx, |render_state, ctx| {
            let viewport = render_state.viewport();
            let target = fraction.clamp(0., 1.) * render_state.height().as_f32()
                - viewport.height().as_f32() / 2.;
            let dy = viewport.scroll_top().as_f32() - target.max(0.);
            render_state.scroll(dy.into_pixels(), ctx);
        });
    }
}

fn render_state(editor: &ViewHandle<CodeEditorView>, app: &AppContext) -> ModelHandle<RenderState> {
    editor.as_ref(app).model.as_ref(app).render_state().clone()
}

fn same_position(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5
}

fn scroll_position(render_state: &ModelHandle<RenderState>, app: &AppContext) -> (f32, f32) {
    let viewport = render_state.as_ref(app).viewport();
    (
        viewport.scroll_top().as_f32(),
        viewport.scroll_left().as_f32(),
    )
}

impl Entity for SplitDiffView {
    type Event = ();
}

impl View for SplitDiffView {
    fn ui_name() -> &'static str {
        "SplitDiffView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let divider = ConstrainedBox::new(
            Rect::new()
                .with_background(appearance.theme().outline())
                .finish(),
        )
        .with_width(DIVIDER_WIDTH)
        .finish();
        let live_render = render_state(&self.live, app);
        let live_render = live_render.as_ref(app);
        let viewport_height = live_render.viewport().height().as_f32();
        let extent = if viewport_height > 0. {
            (live_render.height().as_f32() / viewport_height).min(1.)
        } else {
            1.
        };
        let overview = ConstrainedBox::new(
            OverviewStrip::new(
                overview_marks(&self.hunks, self.base_lines, &self.agent_lines, appearance),
                extent,
            )
            .finish(),
        )
        .with_width(OVERVIEW_WIDTH)
        .finish();
        let live = SavePosition::new(ChildView::new(&self.live).finish(), &self.live_anchor_id)
            .finish();
        let width_state = self.base_width.clone();
        let base = Resizable::new(self.base_width.clone(), ChildView::new(&self.base).finish())
            .with_dragbar_side(DragBarSide::Right)
            .on_resize(|ctx, _| ctx.notify())
            .with_bounds_callback(Box::new(move |window| {
                if let Ok(mut state) = width_state.lock()
                    && state.size() == 0.
                {
                    state.set_size(window.x() * DEFAULT_BASE_RATIO);
                }
                (window.x() * MIN_BASE_RATIO, window.x() * MAX_BASE_RATIO)
            }))
            .finish();
        let base_width = self
            .base_width
            .lock()
            .map_or(0., |state| state.size());
        let row = Flex::row()
            .with_child(base)
            .with_child(divider)
            .with_child(Expanded::new(1., live).finish())
            .with_child(overview)
            .finish();
        let mut stack = Stack::new().with_child(row);
        let base_render = render_state(&self.base, app);
        let base_render = base_render.as_ref(app);
        let line_height = live_render.styles().base_line_height().as_f32();
        for (index, hunk) in self.hunks.iter().enumerate().filter(|_| self.show_revert) {
            let top = if hunk.base.is_empty() {
                live_render.vertical_offset_at_render_location(RenderLineLocation::Current(
                    LineCount::from(hunk.current.start),
                ))
            } else {
                base_render.vertical_offset_at_render_location(RenderLineLocation::Current(
                    LineCount::from(hunk.base.start),
                ))
            };
            let Some(top) = top.map(|top| top.as_f32() + (line_height - REVERT_BUTTON_SIZE) / 2.)
            else {
                continue;
            };
            if top < 0. || top + REVERT_BUTTON_SIZE > viewport_height {
                continue;
            }
            let Some(mouse_state) = self.revert_mouse_states.get(index) else {
                continue;
            };
            stack.add_positioned_child(
                render_revert_button(hunk.current.clone(), mouse_state.clone(), appearance),
                OffsetPositioning::offset_from_parent(
                    vec2f(base_width + DIVIDER_WIDTH / 2., top),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::TopLeft,
                    ChildAnchor::TopMiddle,
                ),
            );
        }
        stack.finish()
    }
}

/// The arrow on the divider that copies a change's base lines over its current ones.
fn render_revert_button(
    current: Range<usize>,
    mouse_state: MouseStateHandle,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    Hoverable::new(mouse_state, |state| {
        let background = if state.is_hovered() {
            theme.surface_3()
        } else {
            theme.surface_2()
        };
        ConstrainedBox::new(
            Container::new(
                Align::new(
                    Text::new_inline("→", appearance.ui_font_family(), TOGGLE_FONT_SIZE)
                        .with_color(theme.active_ui_text_color().into_solid())
                        .finish(),
                )
                .finish(),
            )
            .with_background(background)
            .with_border(Border::all(1.).with_border_fill(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)))
            .finish(),
        )
        .with_width(REVERT_BUTTON_SIZE)
        .with_height(REVERT_BUTTON_SIZE)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action(SplitDiffAction::RevertHunk(current.clone()))
    })
    .finish()
}

impl TypedActionView for SplitDiffView {
    type Action = SplitDiffAction;

    fn handle_action(&mut self, action: &SplitDiffAction, ctx: &mut ViewContext<Self>) {
        match action {
            SplitDiffAction::Reveal(fraction) => self.reveal(*fraction, ctx),
            SplitDiffAction::RevertHunk(current) => {
                let action = CodeEditorViewAction::RevertDiffHunk {
                    line_range: LineCount::from(current.start)..LineCount::from(current.end),
                };
                self.live
                    .update(ctx, |editor, ctx| editor.handle_action(&action, ctx));
            }
        }
    }
}
