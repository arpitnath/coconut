//! The outline of the active file: its symbols nested, the one under the cursor highlighted,
//! filtered by a fuzzy query. Symbols come from the language server when one serves the file,
//! else from the tree-sitter outline. Rows jump to their symbol and can show its callers or
//! callees.
use std::ops::Range;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use fuzzy_match::scored::{Candidate, match_candidates};
use warp_core::ui::appearance::Appearance;
use warp_core::ui::theme::Fill as ThemeFill;
use warpui::r#async::{SpawnedFutureHandle, Timer};
use warpui::elements::{
    ChildView, ConstrainedBox, Container, CrossAxisAlignment, Empty, Fill, Flex, Highlight,
    Hoverable, MouseStateHandle, ParentElement, ScrollStateHandle, Scrollable, ScrollableElement,
    ScrollbarWidth, Shrinkable, Text, UniformList, UniformListState,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text::point::Point;
use warpui::{
    AppContext, Element, Entity, ModelHandle, SingletonEntity, TypedActionView, View, ViewContext,
    ViewHandle, WeakViewHandle,
};

use crate::code::active_file::{ActiveFileEvent, ActiveFileModel};
use crate::code::editor::view::CodeEditorEvent;
use crate::code::local_code_editor::{LocalCodeEditorEvent, LocalCodeEditorView};
use crate::code::symbols::{self, Symbol};
use crate::editor::{EditorOptions, EditorView, Event as EditorEvent, TextOptions};

const REFRESH_DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Debug, Clone)]
pub enum OutlinePanelAction {
    Jump(usize),
    CallHierarchy { symbol: usize, incoming: bool },
}

/// The active file's symbols, following the cursor.
pub struct OutlinePanel {
    active_file_model: Option<ModelHandle<ActiveFileModel>>,
    editor: Option<WeakViewHandle<LocalCodeEditorView>>,
    symbols: Vec<Symbol>,
    candidates: Vec<Candidate>,
    /// Indices into `symbols` shown, with the matched chars of each name.
    rows: Vec<(usize, Vec<usize>)>,
    row_mouse: Vec<[MouseStateHandle; 3]>,
    current: Option<usize>,
    filter_editor: ViewHandle<EditorView>,
    list_state: UniformListState,
    scroll_state: ScrollStateHandle,
    refresh: Option<SpawnedFutureHandle>,
    handle: WeakViewHandle<Self>,
}

impl OutlinePanel {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let filter_editor = ctx.add_typed_action_view(|ctx| {
            let appearance = Appearance::as_ref(ctx);
            let options = EditorOptions {
                text: TextOptions::ui_text(Some(12.), appearance),
                single_line: true,
                ..Default::default()
            };
            let mut editor = EditorView::new(options, ctx);
            editor.set_placeholder_text("Filter symbols", ctx);
            editor
        });
        ctx.subscribe_to_view(&filter_editor, |me, _, event, ctx| {
            if let EditorEvent::Edited(_) = event {
                me.refilter(ctx);
            }
        });
        Self {
            active_file_model: None,
            editor: None,
            symbols: Vec::new(),
            candidates: Vec::new(),
            rows: Vec::new(),
            row_mouse: Vec::new(),
            current: None,
            filter_editor,
            list_state: UniformListState::new(),
            scroll_state: ScrollStateHandle::default(),
            refresh: None,
            handle: ctx.handle(),
        }
    }

    /// Follows the active file of the pane group that owns `model`.
    pub fn set_active_file_model(
        &mut self,
        model: ModelHandle<ActiveFileModel>,
        ctx: &mut ViewContext<Self>,
    ) {
        if self
            .active_file_model
            .as_ref()
            .is_some_and(|current| current.id() == model.id())
        {
            return;
        }
        if let Some(previous) = self.active_file_model.take() {
            ctx.unsubscribe_to_model(&previous);
        }
        ctx.subscribe_to_model(&model, |me, model, event, ctx| {
            let ActiveFileEvent::ActiveFileChanged { .. } = event;
            let editor = model.as_ref(ctx).active_editor().cloned();
            me.set_editor(editor, ctx);
        });
        let editor = model.as_ref(ctx).active_editor().cloned();
        self.active_file_model = Some(model);
        self.set_editor(editor, ctx);
    }

    /// Whether there is a file to outline.
    pub fn has_editor(&self, app: &AppContext) -> bool {
        self.live_editor(app).is_some()
    }

    fn live_editor(&self, app: &AppContext) -> Option<ViewHandle<LocalCodeEditorView>> {
        self.editor.as_ref()?.upgrade(app)
    }

    fn set_editor(
        &mut self,
        editor: Option<WeakViewHandle<LocalCodeEditorView>>,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Some(previous) = self.live_editor(ctx) {
            let inner = previous.as_ref(ctx).editor().clone();
            ctx.unsubscribe_to_view(&previous);
            ctx.unsubscribe_to_view(&inner);
        }
        self.editor = editor;
        self.symbols.clear();
        self.candidates.clear();
        self.rows.clear();
        self.current = None;
        if let Some(editor) = self.live_editor(ctx) {
            ctx.subscribe_to_view(&editor, |me, _, event, ctx| match event {
                LocalCodeEditorEvent::FileLoaded | LocalCodeEditorEvent::UserEdited => {
                    me.schedule_refresh(ctx)
                }
                _ => {}
            });
            let inner = editor.as_ref(ctx).editor().clone();
            ctx.subscribe_to_view(&inner, |me, _, event, ctx| {
                if let CodeEditorEvent::SelectionChanged = event {
                    me.update_current(ctx);
                }
            });
            self.refresh_now(ctx);
        }
        ctx.notify();
    }

    fn schedule_refresh(&mut self, ctx: &mut ViewContext<Self>) {
        self.refresh = Some(ctx.spawn(Timer::after(REFRESH_DEBOUNCE), |me, _, ctx| {
            me.refresh_now(ctx);
        }));
    }

    fn refresh_now(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(editor) = self.live_editor(ctx) else {
            return;
        };
        let editor_ref = editor.as_ref(ctx);
        let Some(path) = editor_ref.file_path().map(|path| path.to_path_buf()) else {
            return;
        };
        let text = editor_ref.editor().as_ref(ctx).text(ctx).into_string();
        let request = editor_ref.document_symbols(ctx);
        let weak = editor.downgrade();
        self.refresh = Some(ctx.spawn(
            async move {
                let from_server = match request {
                    Some(request) => request.await.ok().flatten(),
                    None => None,
                };
                match from_server {
                    Some(response) => symbols::from_document_symbols(&path, response),
                    None => symbols::outline_symbols(&path, &text),
                }
            },
            move |me, symbols, ctx| {
                if me.editor.as_ref().map(WeakViewHandle::id) != Some(weak.id()) {
                    return;
                }
                me.candidates = symbols
                    .iter()
                    .enumerate()
                    .map(|(index, symbol)| Candidate::new(index, &symbol.name))
                    .collect();
                me.symbols = symbols;
                me.refilter(ctx);
                me.update_current(ctx);
            },
        ));
    }

    fn refilter(&mut self, ctx: &mut ViewContext<Self>) {
        let query = self.filter_editor.as_ref(ctx).buffer_text(ctx);
        self.rows = if query.trim().is_empty() {
            (0..self.symbols.len())
                .map(|index| (index, Vec::new()))
                .collect()
        } else {
            match_candidates(&query, &self.candidates, &AtomicBool::new(false))
                .into_iter()
                .map(|found| (found.id, found.positions))
                .collect()
        };
        self.row_mouse
            .resize_with(self.rows.len(), Default::default);
        ctx.notify();
    }

    /// Marks the innermost symbol whose declaration contains the cursor.
    fn update_current(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(editor) = self.live_editor(ctx) else {
            return;
        };
        let line = editor
            .as_ref(ctx)
            .editor()
            .as_ref(ctx)
            .cursor_lsp_position(ctx)
            .line;
        let current = self
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, symbol)| symbol.line <= line && line <= symbol.end_line.max(symbol.line))
            .max_by_key(|(_, symbol)| (symbol.depth, symbol.line))
            .map(|(index, _)| index);
        if current != self.current {
            self.current = current;
            if let Some(row) = self
                .rows
                .iter()
                .position(|(index, _)| Some(*index) == current)
            {
                self.list_state.scroll_to(row);
            }
            ctx.notify();
        }
    }

    fn jump(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let (Some(editor), Some(symbol)) = (self.live_editor(ctx), self.symbols.get(index)) else {
            return;
        };
        let point = Point::new(symbol.line as u32 + 1, symbol.column as u32);
        editor.update(ctx, |editor, ctx| editor.cursor_at(point, ctx));
        let inner = editor.as_ref(ctx).editor().clone();
        ctx.focus(&inner);
    }

    fn render_row(&self, row: usize, app: &AppContext) -> Box<dyn Element> {
        let Some((index, positions)) = self.rows.get(row) else {
            return Empty::new().finish();
        };
        let Some(symbol) = self.symbols.get(*index) else {
            return Empty::new().finish();
        };
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let [row_mouse, callers_mouse, callees_mouse] = self.row_mouse[row].clone();
        let is_current = self.current == Some(*index);
        let index = *index;
        let (icon, _) = symbols::icon_for_kind(symbol.kind);
        let size = appearance.ui_font_size();
        let name = symbol.name.clone();
        let positions = positions.clone();
        let indent = if positions.is_empty() {
            symbol.depth as f32 * 12.
        } else {
            0.
        };
        Hoverable::new(row_mouse, move |state| {
            let mut line = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    Container::new(
                        ConstrainedBox::new(
                            icon.to_warpui_icon(ThemeFill::Solid(
                                theme.disabled_ui_text_color().into(),
                            ))
                            .finish(),
                        )
                        .with_width(size)
                        .with_height(size)
                        .finish(),
                    )
                    .with_margin_right(6.)
                    .finish(),
                )
                .with_child(
                    Shrinkable::new(
                        1.,
                        Text::new_inline(name.clone(), appearance.ui_font_family(), size)
                            .with_color(theme.active_ui_text_color().into())
                            .with_single_highlight(
                                Highlight::new()
                                    .with_properties(Properties::default().weight(Weight::Bold)),
                                positions.clone(),
                            )
                            .finish(),
                    )
                    .finish(),
                );
            if state.is_hovered() {
                for (label, mouse, incoming) in [
                    ("callers", callers_mouse.clone(), true),
                    ("callees", callees_mouse.clone(), false),
                ] {
                    line.add_child(
                        Hoverable::new(mouse, |_| {
                            Container::new(
                                Text::new_inline(label, appearance.ui_font_family(), size - 2.)
                                    .with_color(theme.disabled_ui_text_color().into())
                                    .finish(),
                            )
                            .with_margin_left(6.)
                            .finish()
                        })
                        .with_cursor(Cursor::PointingHand)
                        .on_click(move |ctx, _, _| {
                            ctx.dispatch_typed_action(OutlinePanelAction::CallHierarchy {
                                symbol: index,
                                incoming,
                            });
                        })
                        .finish(),
                    );
                }
            }
            let mut container = Container::new(line.finish())
                .with_padding_left(6. + indent)
                .with_padding_right(6.)
                .with_vertical_padding(2.);
            if is_current {
                container = container.with_background(theme.surface_2());
            }
            container.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(OutlinePanelAction::Jump(index)))
        .finish()
    }
}

impl Entity for OutlinePanel {
    type Event = ();
}

impl View for OutlinePanel {
    fn ui_name() -> &'static str {
        "OutlinePanel"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        if !self.has_editor(app) {
            return Empty::new().finish();
        }
        let view = self.handle.clone();
        let build_rows = move |range: Range<usize>, app: &AppContext| {
            let rows: Vec<_> = match view.upgrade(app) {
                Some(view) => range
                    .map(|row| view.as_ref(app).render_row(row, app))
                    .collect(),
                None => Vec::new(),
            };
            rows.into_iter()
        };
        let list = UniformList::new(self.list_state.clone(), self.rows.len(), build_rows);
        let scrollable = Scrollable::vertical(
            self.scroll_state.clone(),
            list.finish_scrollable(),
            ScrollbarWidth::Auto,
            theme.nonactive_ui_detail().into(),
            theme.active_ui_detail().into(),
            Fill::None,
        )
        .with_overlayed_scrollbar()
        .finish();
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(
                    Text::new_inline(
                        "Outline",
                        appearance.ui_font_family(),
                        appearance.ui_font_size(),
                    )
                    .with_color(theme.disabled_ui_text_color().into())
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
                )
                .with_horizontal_padding(6.)
                .with_vertical_padding(4.)
                .finish(),
            )
            .with_child(
                Container::new(ChildView::new(&self.filter_editor).finish())
                    .with_horizontal_padding(6.)
                    .with_vertical_padding(2.)
                    .finish(),
            )
            .with_child(Shrinkable::new(1., scrollable).finish())
            .finish()
    }
}

impl TypedActionView for OutlinePanel {
    type Action = OutlinePanelAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            OutlinePanelAction::Jump(index) => self.jump(*index, ctx),
            OutlinePanelAction::CallHierarchy { symbol, incoming } => {
                let (Some(editor), Some(symbol)) =
                    (self.live_editor(ctx), self.symbols.get(*symbol))
                else {
                    return;
                };
                let position = lsp::types::Location {
                    line: symbol.line,
                    column: symbol.column,
                };
                let incoming = *incoming;
                editor.update(ctx, |editor, ctx| {
                    editor.show_call_hierarchy(Some(position), incoming, ctx)
                });
            }
        }
    }
}
