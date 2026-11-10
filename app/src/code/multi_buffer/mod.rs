//! A view over excerpts of many files, one section per file. Each section is an editor on the
//! file's shared buffer from [`GlobalBufferModel`] with every line outside the excerpts hidden,
//! so editing an excerpt edits the file and saving saves it. Sections are laid out lazily by a
//! viewported list, and each editor lays out its own lines lazily.
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;

use rangemap::RangeSet;
use string_offset::CharOffset;
use vec1::Vec1;
use warp_core::ui::Icon;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::theme::Fill as ThemeFill;
use warp_editor::content::anchor::Anchor;
use warp_editor::content::buffer::ToBufferCharOffset;
use warp_editor::content::text::LineCount;
use warp_editor::render::element::VerticalExpansionBehavior;
use warp_util::local_or_remote_path::LocalOrRemotePath;
use warp_util::path::LineAndColumnArg;
use warpui::elements::new_scrollable::{
    NewScrollable, NewScrollableElement, ScrollableAppearance, SingleAxisConfig,
};
use warpui::elements::{
    Border, ChildView, ConstrainedBox, Container, CrossAxisAlignment, Empty, Flex, Hoverable, List,
    ListState, MainAxisAlignment, MainAxisSize, MouseStateHandle, ParentElement, ScrollStateHandle,
    ScrollbarWidth, Shrinkable, Stack, Text,
};
use warpui::keymap::FixedBinding;
use warpui::platform::Cursor;
use warpui::text::point::Point;
use warpui::{
    AppContext, Element, Entity, SingletonEntity, TypedActionView, View, ViewContext, ViewHandle,
};

use crate::code::editor::view::{
    CODE_EDITOR_LINE_HEIGHT_RATIO, CodeEditorEvent, CodeEditorRenderOptions, CodeEditorView,
};
use crate::code::local_code_editor::{LocalCodeEditorEvent, LocalCodeEditorView};
use crate::editor::{EditorOptions, EditorView, TextOptions};
use crate::search::files::search_item::root_label;

/// Lines of context shown around each excerpt.
pub const DEFAULT_CONTEXT_LINES: usize = 2;
/// Sections ahead of and behind the first visible one that get an editor.
const EDITORS_AHEAD: usize = 24;
const EDITORS_BEHIND: usize = 8;

pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;

    let context = id!(MultiBufferView::ui_name());
    app.register_fixed_bindings([
        FixedBinding::new("cmd-s", MultiBufferAction::Save, context.clone()),
        FixedBinding::new("enter", MultiBufferAction::OpenAtCursor, context.clone()),
        FixedBinding::new(
            "alt-enter",
            MultiBufferAction::OpenAtCursor,
            context.clone(),
        ),
        FixedBinding::new(
            "cmd-enter",
            MultiBufferAction::OpenAtCursor,
            context.clone(),
        ),
        FixedBinding::new("cmd-shift-F", MultiBufferAction::Requery, context),
    ]);
}

/// A matched range in a file: 0-based line, 0-based char column and length in chars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchSpan {
    pub line: usize,
    pub column: usize,
    pub len: usize,
}

pub enum MultiBufferEvent {
    /// Open `location` at `line_col` in the editor.
    Open {
        location: LocalOrRemotePath,
        line_col: LineAndColumnArg,
    },
    /// Run the query that produced these excerpts again.
    Requery,
    /// "Replace all" finished: how many matches in how many files were replaced.
    Replaced { matches: usize, files: usize },
}

#[derive(Debug, Clone)]
pub enum MultiBufferAction {
    ToggleCollapsed(usize),
    OpenFile(usize),
    OpenAtCursor,
    Save,
    Requery,
    ReplaceAll,
}

/// One highlighted range, anchored in the file's buffer so it follows edits.
struct Excerpt {
    start: Anchor,
    end: Anchor,
    /// The text the range held when it was added; "Replace all" skips ranges edited since.
    text: String,
}

struct FileSection {
    location: LocalOrRemotePath,
    header: String,
    /// Created when the section first comes near the viewport.
    editor: Option<ViewHandle<LocalCodeEditorView>>,
    /// Spans waiting for the file to load before they can be anchored.
    pending: Vec<MatchSpan>,
    excerpts: Vec<Excerpt>,
    collapsed: bool,
    loaded: bool,
    header_mouse: MouseStateHandle,
    chevron_mouse: MouseStateHandle,
}

/// Excerpts of many files, grouped by file, each group an editor over the real buffer.
pub struct MultiBufferView {
    title: String,
    roots: Vec<PathBuf>,
    context_lines: usize,
    sections: Vec<FileSection>,
    by_location: HashMap<LocalOrRemotePath, usize>,
    list_state: ListState<()>,
    scroll_state: ScrollStateHandle,
    replace_editor: ViewHandle<EditorView>,
    replace_mouse: MouseStateHandle,
    refresh_mouse: MouseStateHandle,
    focused_section: Option<usize>,
    in_progress: bool,
    /// A "Replace all" text still to apply to sections whose files have not loaded.
    pending_replacement: Option<String>,
}

impl MultiBufferView {
    pub fn new(title: impl Into<String>, ctx: &mut ViewContext<Self>) -> Self {
        let replace_editor = ctx.add_typed_action_view(|ctx| {
            let appearance = Appearance::as_ref(ctx);
            let options = EditorOptions {
                text: TextOptions::ui_text(Some(13.), appearance),
                single_line: true,
                ..Default::default()
            };
            let mut editor = EditorView::new(options, ctx);
            editor.set_placeholder_text("Replace", ctx);
            editor
        });
        Self {
            title: title.into(),
            roots: Vec::new(),
            context_lines: DEFAULT_CONTEXT_LINES,
            sections: Vec::new(),
            by_location: HashMap::new(),
            list_state: Self::new_list_state(ctx),
            scroll_state: ScrollStateHandle::default(),
            replace_editor,
            replace_mouse: MouseStateHandle::default(),
            refresh_mouse: MouseStateHandle::default(),
            focused_section: None,
            in_progress: false,
            pending_replacement: None,
        }
    }

    fn new_list_state(ctx: &mut ViewContext<Self>) -> ListState<()> {
        let handle = ctx.handle();
        let (state, scrolled) = ListState::new_with_scroll_preservation(
            move |index, _, app| match handle.upgrade(app) {
                Some(view) => view.as_ref(app).render_section(index, app),
                None => Empty::new().finish(),
            },
            |_, _, _| None,
        );
        ctx.spawn_stream_local(
            scrolled,
            |me, offset, ctx| me.create_editors_near(offset.list_item_index(), ctx),
            |_, _| {},
        );
        state
    }

    /// Creates the editors of the sections around `index`, so only sections near the viewport
    /// hold an editor and load their file.
    fn create_editors_near(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let start = index.saturating_sub(EDITORS_BEHIND);
        let end = (index + EDITORS_AHEAD).min(self.sections.len());
        for index in start..end {
            self.ensure_editor(index, ctx);
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// Roots that header paths are shown relative to; with several, headers carry the root's
    /// name as a prefix.
    pub fn set_roots(&mut self, roots: Vec<PathBuf>) {
        self.roots = roots;
    }

    pub fn set_in_progress(&mut self, in_progress: bool, ctx: &mut ViewContext<Self>) {
        self.in_progress = in_progress;
        ctx.notify();
    }

    /// Drops every section and starts over under `title`.
    pub fn clear(&mut self, title: impl Into<String>, ctx: &mut ViewContext<Self>) {
        self.title = title.into();
        self.sections.clear();
        self.by_location.clear();
        self.focused_section = None;
        self.pending_replacement = None;
        self.list_state = Self::new_list_state(ctx);
        ctx.notify();
    }

    pub fn file_count(&self) -> usize {
        self.sections.len()
    }

    pub fn match_count(&self) -> usize {
        self.sections
            .iter()
            .map(|section| section.excerpts.len() + section.pending.len())
            .sum()
    }

    /// Adds excerpts around `spans` in `location`, creating the file's section on first use.
    pub fn add_matches(
        &mut self,
        location: LocalOrRemotePath,
        spans: impl IntoIterator<Item = MatchSpan>,
        ctx: &mut ViewContext<Self>,
    ) {
        let index = self.section_for(location);
        self.sections[index].pending.extend(spans);
        if index < EDITORS_AHEAD + self.list_state.get_scroll_index() {
            self.ensure_editor(index, ctx);
        }
        self.materialize(index, ctx);
        ctx.notify();
    }

    fn section_for(&mut self, location: LocalOrRemotePath) -> usize {
        if let Some(&index) = self.by_location.get(&location) {
            return index;
        }
        let index = self.sections.len();
        self.sections.push(FileSection {
            header: self.header_for(&location),
            location: location.clone(),
            editor: None,
            pending: Vec::new(),
            excerpts: Vec::new(),
            collapsed: false,
            loaded: false,
            header_mouse: MouseStateHandle::default(),
            chevron_mouse: MouseStateHandle::default(),
        });
        self.by_location.insert(location, index);
        self.list_state.add_item();
        index
    }

    fn ensure_editor(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        if self.sections[index].editor.is_some() {
            return;
        }
        let editor = ctx.add_typed_action_view(|ctx| {
            LocalCodeEditorView::new_with_global_buffer(
                self.sections[index].location.clone(),
                |buffer_state, ctx| {
                    ctx.add_typed_action_view(|ctx| {
                        let mut editor = CodeEditorView::new(
                            None,
                            Some(buffer_state.buffer),
                            CodeEditorRenderOptions::new(VerticalExpansionBehavior::InfiniteHeight)
                                .lazy_layout(),
                            ctx,
                        )
                        .disable_find_and_replace();
                        editor.set_show_nav_bar(false);
                        editor
                    })
                },
                false,
                None,
                ctx,
            )
        });
        ctx.subscribe_to_view(&editor, move |me, _, event, ctx| {
            me.handle_editor_event(index, event, ctx);
        });
        let inner = editor.as_ref(ctx).editor().clone();
        ctx.subscribe_to_view(&inner, move |me, _, event, _| match event {
            CodeEditorEvent::Focused => me.focused_section = Some(index),
            CodeEditorEvent::HiddenSectionExpanded => {
                me.list_state.invalidate_height_for_index(index)
            }
            _ => {}
        });
        let loaded = editor.update(ctx, |editor, ctx| editor.file_loaded(ctx));
        let section = &mut self.sections[index];
        section.editor = Some(editor);
        section.loaded = loaded;
        self.materialize(index, ctx);
        self.list_state.invalidate_height_for_index(index);
    }

    fn code_editor(&self, index: usize, app: &AppContext) -> Option<ViewHandle<CodeEditorView>> {
        Some(
            self.sections[index]
                .editor
                .as_ref()?
                .as_ref(app)
                .editor()
                .clone(),
        )
    }

    fn header_for(&self, location: &LocalOrRemotePath) -> String {
        let Some(path) = location.to_local_path() else {
            return location.display_path();
        };
        let Some(root) = self.roots.iter().find(|root| path.starts_with(root)) else {
            return path.display().to_string();
        };
        let relative = path
            .strip_prefix(root)
            .unwrap_or(path)
            .display()
            .to_string();
        if self.roots.len() > 1 {
            format!("{}/{relative}", root_label(root))
        } else {
            relative
        }
    }

    fn handle_editor_event(
        &mut self,
        index: usize,
        event: &LocalCodeEditorEvent,
        ctx: &mut ViewContext<Self>,
    ) {
        if index >= self.sections.len() {
            return;
        }
        match event {
            LocalCodeEditorEvent::FileLoaded => {
                self.sections[index].loaded = true;
                self.materialize(index, ctx);
            }
            LocalCodeEditorEvent::UserEdited => self.refresh_highlights(index, ctx),
            _ => {}
        }
        self.list_state.invalidate_height_for_index(index);
        ctx.notify();
    }

    /// Anchors the section's pending spans, then shows only the excerpt lines and highlights the
    /// matches. Waits for the file to load.
    fn materialize(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let section = &mut self.sections[index];
        if !section.loaded || section.pending.is_empty() {
            return;
        }
        let Some(code_editor) = section
            .editor
            .as_ref()
            .map(|editor| editor.as_ref(ctx).editor().clone())
        else {
            return;
        };
        let pending = std::mem::take(&mut section.pending);
        let model = code_editor.as_ref(ctx).model.clone();
        let (buffer, selections) = {
            let model = model.as_ref(ctx);
            (
                model.buffer().clone(),
                model.buffer_selection_model().clone(),
            )
        };
        let ranges: Vec<(Range<CharOffset>, String)> = {
            let buffer = buffer.as_ref(ctx);
            pending
                .iter()
                .map(|span| {
                    let start = Point::new(span.line as u32 + 1, span.column as u32)
                        .to_buffer_char_offset(buffer);
                    let end = start + CharOffset::from(span.len);
                    (start..end, buffer.text_in_range(start..end).into_string())
                })
                .collect()
        };
        let excerpts: Vec<Excerpt> = selections.update(ctx, |selections, ctx| {
            ranges
                .into_iter()
                .map(|(range, text)| Excerpt {
                    start: selections.anchor(range.start, ctx),
                    end: selections.anchor(range.end, ctx),
                    text,
                })
                .collect()
        });
        self.sections[index].excerpts.extend(excerpts);
        self.update_hidden_lines(index, ctx);
        if let Some(replacement) = self.pending_replacement.clone() {
            self.replace_in_section(index, &replacement, ctx);
        }
        self.refresh_highlights(index, ctx);
        self.list_state.invalidate_height_for_index(index);
    }

    fn resolved_ranges(&self, index: usize, app: &AppContext) -> Vec<Range<CharOffset>> {
        let Some(code_editor) = self.code_editor(index, app) else {
            return Vec::new();
        };
        let selections = code_editor
            .as_ref(app)
            .model
            .as_ref(app)
            .buffer_selection_model()
            .as_ref(app);
        self.sections[index]
            .excerpts
            .iter()
            .filter_map(|excerpt| {
                Some(
                    selections.resolve_anchor(&excerpt.start)?
                        ..selections.resolve_anchor(&excerpt.end)?,
                )
            })
            .collect()
    }

    fn update_hidden_lines(&self, index: usize, ctx: &mut ViewContext<Self>) {
        let Some(code_editor) = self.code_editor(index, ctx) else {
            return;
        };
        let ranges = self.resolved_ranges(index, ctx);
        let model = code_editor.as_ref(ctx).model.clone();
        let hidden = {
            use warp_editor::content::buffer::ToBufferPoint;
            let buffer = model.as_ref(ctx).buffer().as_ref(ctx);
            let line_count = buffer.max_point().row as usize;
            let lines: Vec<usize> = ranges
                .iter()
                .map(|range| (range.start.to_buffer_point(buffer).row as usize).saturating_sub(1))
                .collect();
            hidden_lines(&lines, self.context_lines, line_count)
        };
        model.update(ctx, |model, ctx| model.set_hidden_lines(hidden, ctx));
    }

    fn refresh_highlights(&self, index: usize, ctx: &mut ViewContext<Self>) {
        let Some(code_editor) = self.code_editor(index, ctx) else {
            return;
        };
        let ranges = self.resolved_ranges(index, ctx);
        code_editor.update(ctx, |editor, ctx| {
            editor.set_find_highlights(ranges, None, ctx)
        });
    }

    /// Replaces every match whose text is unchanged with the replace field's text. Each file is
    /// one edit on its buffer, so one undo there reverts it. Sections without a loaded file get
    /// an editor now and are replaced when their file loads.
    fn replace_all(&mut self, ctx: &mut ViewContext<Self>) {
        let replacement = self.replace_editor.as_ref(ctx).buffer_text(ctx);
        self.pending_replacement = Some(replacement.clone());
        let mut matches = 0;
        let mut files = 0;
        for index in 0..self.sections.len() {
            self.ensure_editor(index, ctx);
            if !self.sections[index].loaded {
                continue;
            }
            let replaced = self.replace_in_section(index, &replacement, ctx);
            if replaced > 0 {
                matches += replaced;
                files += 1;
            }
        }
        if self.sections.iter().all(|section| section.loaded) {
            self.pending_replacement = None;
        }
        ctx.emit(MultiBufferEvent::Replaced { matches, files });
        ctx.notify();
    }

    /// Replaces the section's unchanged matches with `replacement`; returns how many.
    fn replace_in_section(
        &mut self,
        index: usize,
        replacement: &str,
        ctx: &mut ViewContext<Self>,
    ) -> usize {
        let Some(code_editor) = self.code_editor(index, ctx) else {
            return 0;
        };
        let edits: Vec<(String, Range<CharOffset>)> = {
            let ranges = self.resolved_ranges(index, ctx);
            let buffer = code_editor
                .as_ref(ctx)
                .model
                .as_ref(ctx)
                .buffer()
                .as_ref(ctx);
            self.sections[index]
                .excerpts
                .iter()
                .zip(ranges)
                .filter(|(excerpt, range)| {
                    excerpt.text != replacement
                        && buffer.text_in_range(range.clone()).into_string() == excerpt.text
                })
                .map(|(_, range)| (replacement.to_string(), range))
                .collect()
        };
        let Ok(mut edits) = Vec1::try_from_vec(edits) else {
            return 0;
        };
        edits.sort_by_key(|(_, range)| range.start);
        let count = edits.len();
        code_editor.update(ctx, |editor, ctx| editor.apply_edits(edits, ctx));
        for excerpt in &mut self.sections[index].excerpts {
            excerpt.text = replacement.to_string();
        }
        self.refresh_highlights(index, ctx);
        self.list_state.invalidate_height_for_index(index);
        count
    }

    /// Saves the file whose excerpt has focus.
    pub fn save_focused(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(section) = self
            .focused_section
            .and_then(|index| self.sections.get(index))
        else {
            return;
        };
        let Some(editor) = &section.editor else {
            return;
        };
        if let Err(error) = editor.update(ctx, |editor, ctx| editor.save_local(ctx)) {
            log::warn!("Failed to save {}: {error:?}", section.header);
        }
    }

    /// The 1-based position of the section's first excerpt, or of the cursor when `at_cursor`
    /// and the section's editor has focus.
    fn position_in(&self, index: usize, at_cursor: bool, app: &AppContext) -> LineAndColumnArg {
        let section = &self.sections[index];
        let Some(code_editor) = self.code_editor(index, app) else {
            return match section.pending.first() {
                Some(span) => LineAndColumnArg {
                    line_num: span.line + 1,
                    column_num: Some(span.column + 1),
                },
                None => LineAndColumnArg {
                    line_num: 1,
                    column_num: None,
                },
            };
        };
        let code_editor = code_editor.as_ref(app);
        let position = match self.resolved_ranges(index, app).first() {
            _ if at_cursor && code_editor.is_focused(app) => code_editor.cursor_lsp_position(app),
            Some(range) => code_editor.offset_to_lsp_position(range.start, app),
            None => code_editor.cursor_lsp_position(app),
        };
        LineAndColumnArg {
            line_num: position.line + 1,
            column_num: Some(position.column + 1),
        }
    }

    fn open_at_cursor(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(index) = self
            .focused_section
            .or((!self.sections.is_empty()).then_some(0))
        else {
            return;
        };
        let line_col = self.position_in(index, true, ctx);
        ctx.emit(MultiBufferEvent::Open {
            location: self.sections[index].location.clone(),
            line_col,
        });
    }

    fn open_file(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        if index >= self.sections.len() {
            return;
        }
        self.focused_section = Some(index);
        let line_col = self.position_in(index, false, ctx);
        ctx.emit(MultiBufferEvent::Open {
            location: self.sections[index].location.clone(),
            line_col,
        });
    }

    fn render_section(&self, index: usize, app: &AppContext) -> Box<dyn Element> {
        let Some(section) = self.sections.get(index) else {
            return Empty::new().finish();
        };
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        column.add_child(self.render_header(index, section, app));
        if !section.collapsed {
            match &section.editor {
                Some(editor) => column.add_child(ChildView::new(editor).finish()),
                None => {
                    let line_height = Appearance::as_ref(app).monospace_font_size()
                        * CODE_EDITOR_LINE_HEIGHT_RATIO;
                    let lines = section.pending.len() * (2 * self.context_lines + 1);
                    column.add_child(
                        ConstrainedBox::new(Empty::new().finish())
                            .with_height(lines as f32 * line_height)
                            .finish(),
                    );
                }
            }
        }
        Container::new(column.finish())
            .with_margin_bottom(8.)
            .finish()
    }

    fn render_header(
        &self,
        index: usize,
        section: &FileSection,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let count = section.excerpts.len() + section.pending.len();
        let chevron = if section.collapsed {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        };
        let icon_size = appearance.ui_font_size();
        let chevron = Hoverable::new(section.chevron_mouse.clone(), |_| {
            ConstrainedBox::new(
                chevron
                    .to_warpui_icon(ThemeFill::Solid(theme.disabled_ui_text_color().into()))
                    .finish(),
            )
            .with_width(icon_size)
            .with_height(icon_size)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(MultiBufferAction::ToggleCollapsed(index));
        })
        .finish();
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Container::new(chevron).with_margin_right(6.).finish())
            .with_child(
                Shrinkable::new(
                    1.,
                    Text::new_inline(
                        section.header.clone(),
                        appearance.ui_font_family(),
                        appearance.ui_font_size(),
                    )
                    .with_color(theme.active_ui_text_color().into())
                    .finish(),
                )
                .finish(),
            )
            .with_child(
                Container::new(
                    Text::new_inline(
                        format!("{count}"),
                        appearance.ui_font_family(),
                        appearance.ui_font_size() - 1.,
                    )
                    .with_color(theme.disabled_ui_text_color().into())
                    .finish(),
                )
                .with_margin_left(8.)
                .finish(),
            )
            .finish();
        Hoverable::new(section.header_mouse.clone(), |_| {
            Container::new(row)
                .with_horizontal_padding(10.)
                .with_vertical_padding(5.)
                .with_background(theme.surface_2())
                .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(MultiBufferAction::OpenFile(index));
        })
        .finish()
    }

    fn render_toolbar(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let summary = format!(
            "{}{} results in {} files",
            if self.in_progress {
                "Searching… "
            } else {
                ""
            },
            self.match_count(),
            self.file_count()
        );
        let button = |label: &str, mouse: &MouseStateHandle, action: MultiBufferAction| {
            let label = label.to_string();
            Hoverable::new(mouse.clone(), move |state| {
                let background = if state.is_hovered() {
                    theme.surface_3()
                } else {
                    theme.surface_2()
                };
                Container::new(
                    Text::new_inline(
                        label.clone(),
                        appearance.ui_font_family(),
                        appearance.ui_font_size(),
                    )
                    .with_color(theme.active_ui_text_color().into())
                    .finish(),
                )
                .with_horizontal_padding(8.)
                .with_vertical_padding(3.)
                .with_background(background)
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
            .finish()
        };
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_alignment(MainAxisAlignment::Start)
                .with_main_axis_size(MainAxisSize::Max)
                .with_child(
                    Shrinkable::new(
                        1.,
                        Text::new_inline(
                            format!("{}  ·  {summary}", self.title),
                            appearance.ui_font_family(),
                            appearance.ui_font_size(),
                        )
                        .with_color(theme.disabled_ui_text_color().into())
                        .finish(),
                    )
                    .finish(),
                )
                .with_child(
                    Container::new(
                        ConstrainedBox::new(ChildView::new(&self.replace_editor).finish())
                            .with_width(200.)
                            .finish(),
                    )
                    .with_horizontal_padding(6.)
                    .with_vertical_padding(2.)
                    .with_border(Border::all(1.).with_border_fill(theme.outline()))
                    .with_margin_left(8.)
                    .finish(),
                )
                .with_child(
                    Container::new(button(
                        "Replace all",
                        &self.replace_mouse,
                        MultiBufferAction::ReplaceAll,
                    ))
                    .with_margin_left(6.)
                    .finish(),
                )
                .with_child(
                    Container::new(button(
                        "Refresh",
                        &self.refresh_mouse,
                        MultiBufferAction::Requery,
                    ))
                    .with_margin_left(6.)
                    .finish(),
                )
                .finish(),
        )
        .with_horizontal_padding(10.)
        .with_vertical_padding(6.)
        .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
        .finish()
    }
}

/// The 0-based lines to hide in a file of `line_count` lines so that only `context` lines around
/// each of `lines` stay visible.
pub fn hidden_lines(lines: &[usize], context: usize, line_count: usize) -> RangeSet<LineCount> {
    let mut visible: RangeSet<usize> = RangeSet::new();
    for &line in lines {
        let start = line.saturating_sub(context);
        let end = (line + context + 1).min(line_count);
        if start < end {
            visible.insert(start..end);
        }
    }
    let mut hidden = RangeSet::new();
    if line_count > 0 {
        for gap in visible.gaps(&(0..line_count)) {
            hidden.insert(LineCount::from(gap.start)..LineCount::from(gap.end));
        }
    }
    hidden
}

impl Entity for MultiBufferView {
    type Event = MultiBufferEvent;
}

impl View for MultiBufferView {
    fn ui_name() -> &'static str {
        "MultiBufferView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let list = NewScrollable::vertical(
            SingleAxisConfig::Manual {
                handle: self.scroll_state.clone(),
                child: NewScrollableElement::finish_scrollable(List::new(self.list_state.clone())),
            },
            theme.nonactive_ui_detail().into(),
            theme.active_ui_detail().into(),
            warpui::elements::Fill::None,
        )
        .with_vertical_scrollbar(ScrollableAppearance::new(ScrollbarWidth::Auto, false))
        .finish();

        let mut stack = Stack::new().with_child(list);
        let scroll_index = self.list_state.get_scroll_index();
        if self.list_state.get_scroll_offset().as_f32() > 0.
            && let Some(section) = self.sections.get(scroll_index)
        {
            stack.add_child(self.render_header(scroll_index, section, app));
        }

        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_toolbar(app))
            .with_child(Shrinkable::new(1., stack.finish()).finish())
            .finish()
    }
}

impl TypedActionView for MultiBufferView {
    type Action = MultiBufferAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            MultiBufferAction::ToggleCollapsed(index) => {
                if let Some(section) = self.sections.get_mut(*index) {
                    section.collapsed = !section.collapsed;
                    self.list_state.invalidate_height_for_index(*index);
                    ctx.notify();
                }
            }
            MultiBufferAction::OpenFile(index) => self.open_file(*index, ctx),
            MultiBufferAction::OpenAtCursor => self.open_at_cursor(ctx),
            MultiBufferAction::Save => self.save_focused(ctx),
            MultiBufferAction::Requery => ctx.emit(MultiBufferEvent::Requery),
            MultiBufferAction::ReplaceAll => self.replace_all(ctx),
        }
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
