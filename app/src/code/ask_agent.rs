//! The prompt that hands a place in a file, with a question about it, to a running agent session.

use std::path::Path;

use warpui::elements::{
    Align, Border, ChildView, ConstrainedBox, Container, CornerRadius, DropShadow, Flex,
    ParentElement, Radius, Text,
};
use warpui::{
    AppContext, Element, Entity, EntityId, FocusContext, SingletonEntity, TypedActionView, View,
    ViewContext, ViewHandle, WindowId,
};

use crate::appearance::Appearance;
use crate::code::editor::find::view::{FIND_BAR_PADDING, FIND_EDITOR_BORDER_RADIUS};
use crate::editor::{
    EditorView, Event as EditorEvent, InteractionState, PropagateAndNoOpNavigationKeys,
    SingleLineEditorOptions, TextOptions,
};

#[cfg(test)]
#[path = "ask_agent_tests.rs"]
mod tests;

const ASK_WIDTH: f32 = 520.;
const ASK_LABEL_FONT_SIZE: f32 = 12.;
const ASK_EDITOR_FONT_SIZE: f32 = 13.;
const ASK_EDITOR_PADDING: f32 = 6.;
const ASK_ROW_SPACING: f32 = 6.;

/// The agent session a question goes to.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub terminal: EntityId,
    pub window: WindowId,
    pub title: String,
}

/// `@path:line` or `@path:start-end`, lines 1-indexed and inclusive.
pub fn reference(path: &str, start: u32, end: u32) -> String {
    if start == end {
        format!("@{path}:{start}")
    } else {
        format!("@{path}:{start}-{end}")
    }
}

/// `file` as a session working in `cwd` would name it.
pub fn path_for_session(file: &Path, cwd: Option<&Path>) -> String {
    cwd.and_then(|cwd| file.strip_prefix(cwd).ok())
        .unwrap_or(file)
        .to_string_lossy()
        .into_owned()
}

/// How well a session fits a question about `file`, higher first: one working in a folder that
/// holds the file wins, the deepest such folder first, then one in the asking window.
pub fn fit(cwd: Option<&Path>, same_window: bool, file: &Path) -> (usize, bool) {
    let depth = cwd
        .filter(|cwd| file.starts_with(cwd))
        .map_or(0, |cwd| cwd.components().count());
    (depth, same_window)
}

#[derive(Debug)]
pub enum Event {
    Close,
    Send { question: String },
}

pub struct AskAgentView {
    question_editor: ViewHandle<EditorView>,
    /// The place asked about and who is asked, shown above the question.
    label: String,
    is_open: bool,
}

impl AskAgentView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let question_editor = ctx.add_typed_action_view(|ctx| {
            let appearance = Appearance::as_ref(ctx);
            let mut editor = EditorView::single_line(
                SingleLineEditorOptions {
                    text: TextOptions::ui_text(Some(ASK_EDITOR_FONT_SIZE), appearance),
                    clear_selections_on_blur: false,
                    propagate_and_no_op_vertical_navigation_keys:
                        PropagateAndNoOpNavigationKeys::Always,
                    ..Default::default()
                },
                ctx,
            );
            editor.set_placeholder_text("Ask or hand off a task, Enter to send", ctx);
            editor
        });
        ctx.subscribe_to_view(&question_editor, |me, _, event, ctx| match event {
            EditorEvent::Enter => {
                let question = me.question_editor.as_ref(ctx).buffer_text(ctx);
                if !question.trim().is_empty() {
                    ctx.emit(Event::Send {
                        question: question.trim().to_string(),
                    });
                }
            }
            EditorEvent::Escape => ctx.emit(Event::Close),
            _ => {}
        });
        let appearance_handle = Appearance::handle(ctx);
        ctx.observe(&appearance_handle, |_, _, ctx| ctx.notify());

        Self {
            question_editor,
            label: String::new(),
            is_open: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    pub fn open(&mut self, label: String, ctx: &mut ViewContext<Self>) {
        self.is_open = true;
        self.label = label;
        self.question_editor.update(ctx, |editor, ctx| {
            editor.set_interaction_state(InteractionState::Editable, ctx);
            editor.set_buffer_text("", ctx);
        });
        ctx.notify();
    }

    pub fn close(&mut self, ctx: &mut ViewContext<Self>) {
        self.is_open = false;
        ctx.notify();
    }
}

impl Entity for AskAgentView {
    type Event = Event;
}

impl TypedActionView for AskAgentView {
    type Action = ();

    fn handle_action(&mut self, _action: &(), _ctx: &mut ViewContext<Self>) {}
}

impl View for AskAgentView {
    fn ui_name() -> &'static str {
        "AskAgentView"
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        if focus_ctx.is_self_focused() {
            ctx.focus(&self.question_editor);
            ctx.notify();
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();

        let label = Text::new_inline(
            self.label.clone(),
            appearance.monospace_font_family(),
            ASK_LABEL_FONT_SIZE,
        )
        .with_color(theme.active_ui_text_color().into())
        .finish();

        let input_field = Container::new(ChildView::new(&self.question_editor).finish())
            .with_padding_left(8.)
            .with_padding_right(4.)
            .with_padding_top(ASK_EDITOR_PADDING)
            .with_padding_bottom(ASK_EDITOR_PADDING)
            .with_background(theme.surface_1())
            .with_border(Border::all(1.).with_border_fill(theme.surface_3()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
                FIND_EDITOR_BORDER_RADIUS,
            )))
            .finish();

        let content = Flex::column()
            .with_child(
                Container::new(label)
                    .with_margin_bottom(ASK_ROW_SPACING)
                    .finish(),
            )
            .with_child(input_field)
            .finish();

        let panel = Container::new(ConstrainedBox::new(content).with_width(ASK_WIDTH).finish())
            .with_uniform_padding(FIND_BAR_PADDING)
            .with_background(theme.surface_2())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
                FIND_EDITOR_BORDER_RADIUS,
            )))
            .with_drop_shadow(DropShadow::default())
            .finish();

        Align::new(panel).top_center().finish()
    }
}
