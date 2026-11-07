//! Body of the "Open a pull request" modal: one URL field.

use warpui::elements::{
    Border, ChildView, Container, CrossAxisAlignment, Element, Fill, Flex, MainAxisAlignment,
    MainAxisSize, MouseStateHandle, Padding, ParentElement, Text,
};
use warpui::fonts::Weight;
use warpui::ui_components::button::ButtonVariant;
use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui::{AppContext, Entity, SingletonEntity, TypedActionView, View, ViewContext, ViewHandle};

use super::PrRef;
use crate::appearance::Appearance;
use crate::editor::{EditorView, Event as EditorEvent, SingleLineEditorOptions};

const HORIZONTAL_PADDING: f32 = 24.;

pub struct OpenPrModal {
    url_editor: ViewHandle<EditorView>,
    cancel_mouse_state: MouseStateHandle,
    open_mouse_state: MouseStateHandle,
}

pub enum OpenPrModalEvent {
    Close,
    Open(String),
}

#[derive(Clone, Debug)]
pub enum OpenPrModalAction {
    Cancel,
    Open,
}

impl OpenPrModal {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let url_editor = ctx.add_typed_action_view(|ctx| {
            let mut editor = EditorView::single_line(SingleLineEditorOptions::default(), ctx);
            editor.set_placeholder_text("https://github.com/owner/repo/pull/123", ctx);
            editor
        });
        ctx.subscribe_to_view(&url_editor, |me, _, event, ctx| match event {
            EditorEvent::Enter => me.open(ctx),
            EditorEvent::Escape => ctx.emit(OpenPrModalEvent::Close),
            EditorEvent::Edited(_) => ctx.notify(),
            _ => {}
        });
        Self {
            url_editor,
            cancel_mouse_state: Default::default(),
            open_mouse_state: Default::default(),
        }
    }

    pub fn on_open(&mut self, ctx: &mut ViewContext<Self>) {
        self.url_editor.update(ctx, |editor, ctx| {
            editor.clear_buffer_and_reset_undo_stack(ctx)
        });
        ctx.focus(&self.url_editor);
        ctx.notify();
    }

    fn url(&self, app: &AppContext) -> Option<String> {
        let url = self.url_editor.as_ref(app).buffer_text(app);
        let url = url.trim();
        PrRef::parse(url).map(|_| url.to_string())
    }

    fn open(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(url) = self.url(ctx) {
            ctx.emit(OpenPrModalEvent::Open(url));
        }
    }

    fn text_button(
        label: &str,
        mouse_state: MouseStateHandle,
        action: Option<OpenPrModalAction>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let color = if action.is_some() {
            theme.main_text_color(theme.background())
        } else {
            theme.disabled_text_color(theme.background())
        };
        let button = appearance
            .ui_builder()
            .button(ButtonVariant::Text, mouse_state)
            .with_text_label(label.to_string())
            .with_style(UiComponentStyles {
                font_size: Some(appearance.ui_font_size() + 2.),
                font_weight: Some(Weight::Semibold),
                font_color: Some(color.into()),
                height: Some(32.),
                padding: Some(Coords::uniform(0.).left(12.).right(12.)),
                background: Some(Fill::None),
                border_width: Some(0.),
                ..Default::default()
            })
            .build();
        match action {
            Some(action) => button
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
                .finish(),
            None => button.disable().finish(),
        }
    }
}

impl Entity for OpenPrModal {
    type Event = OpenPrModalEvent;
}

impl View for OpenPrModal {
    fn ui_name() -> &'static str {
        "OpenPrModal"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let body = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(
                    Text::new_inline(
                        "Pull request URL",
                        appearance.ui_font_family(),
                        appearance.ui_font_size(),
                    )
                    .with_color(theme.sub_text_color(theme.background()).into())
                    .finish(),
                )
                .with_margin_bottom(4.)
                .finish(),
            )
            .with_child(ChildView::new(&self.url_editor).finish())
            .finish();
        let footer = Container::new(
            Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_main_axis_alignment(MainAxisAlignment::End)
                .with_spacing(8.)
                .with_child(Self::text_button(
                    "Cancel",
                    self.cancel_mouse_state.clone(),
                    Some(OpenPrModalAction::Cancel),
                    appearance,
                ))
                .with_child(Self::text_button(
                    "Open",
                    self.open_mouse_state.clone(),
                    self.url(app).map(|_| OpenPrModalAction::Open),
                    appearance,
                ))
                .finish(),
        )
        .with_padding(
            Padding::uniform(12.)
                .with_left(HORIZONTAL_PADDING)
                .with_right(HORIZONTAL_PADDING),
        )
        .with_border(Border::top(1.).with_border_fill(theme.outline()))
        .finish();
        Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(body)
                    .with_padding(
                        Padding::uniform(0.)
                            .with_left(HORIZONTAL_PADDING)
                            .with_right(HORIZONTAL_PADDING)
                            .with_bottom(16.),
                    )
                    .finish(),
            )
            .with_child(footer)
            .finish()
    }
}

impl TypedActionView for OpenPrModal {
    type Action = OpenPrModalAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            OpenPrModalAction::Cancel => ctx.emit(OpenPrModalEvent::Close),
            OpenPrModalAction::Open => self.open(ctx),
        }
    }
}
