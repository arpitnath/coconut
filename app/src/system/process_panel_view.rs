//! A compact, read-only side pane listing this app's process tree, refreshed once a second while
//! open. The full-width table lives in [`crate::system::process_monitor_view`]; this pane is the
//! glance-while-working surface. Modelled on [`crate::system::network_log_view::NetworkLogView`].
use std::time::Duration;

use warp_editor::content::buffer::InitialBufferState;
use warp_editor::render::element::VerticalExpansionBehavior;
use warp_util::path::LineAndColumnArg;
use warpui::r#async::{SpawnedFutureHandle, Timer};
use warpui::elements::ChildView;
use warpui::text_layout::ClipConfig;
use warpui::{
    AppContext, Element, Entity, ModelHandle, TypedActionView, View, ViewContext, ViewHandle,
};

use crate::code::editor::scroll::{ScrollPosition, ScrollTrigger};
use crate::code::editor::view::{CodeEditorRenderOptions, CodeEditorView};
use crate::editor::InteractionState;
use crate::pane_group::focus_state::PaneFocusHandle;
use crate::pane_group::pane::view::{self, HeaderContent, StandardHeader, StandardHeaderOptions};
use crate::pane_group::{BackingView, PaneConfiguration, PaneEvent};
use crate::system::process_table::{ProcessTable, SortKey, shell_labels};

/// Header text for the process panel pane.
pub const PROCESS_PANEL_HEADER_TEXT: &str = "Processes";

const REFRESH_INTERVAL: Duration = Duration::from_secs(1);

/// Event emitted by the [`ProcessPanelView`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessPanelViewEvent {
    Pane(PaneEvent),
}

/// Actions supported by the pane header's overflow menu (currently none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessPanelViewAction {}

/// Custom header actions (currently none; the panel is live, so no refresh button).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessPanelViewCustomAction {}

pub struct ProcessPanelView {
    editor: ViewHandle<CodeEditorView>,
    pane_configuration: ModelHandle<PaneConfiguration>,
    focus_handle: Option<PaneFocusHandle>,
    /// Owned here between ticks; moved into the background future while it refreshes so the
    /// process-table walk never runs on the UI thread.
    table: Option<ProcessTable>,
    tick: Option<SpawnedFutureHandle>,
}

impl ProcessPanelView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let pane_configuration =
            ctx.add_model(|_ctx| PaneConfiguration::new(PROCESS_PANEL_HEADER_TEXT));

        let editor = ctx.add_typed_action_view(|ctx| {
            let view = CodeEditorView::new(
                None,
                None,
                CodeEditorRenderOptions::new(VerticalExpansionBehavior::FillMaxHeight),
                ctx,
            );
            // Read-only: selection/copy/find stay available.
            view.set_interaction_state(InteractionState::Selectable, ctx);
            view
        });

        let mut table = ProcessTable::new();
        table.refresh();

        let mut me = Self {
            editor,
            pane_configuration,
            focus_handle: None,
            table: Some(table),
            tick: None,
        };
        me.render_snapshot(ctx);
        me.schedule_tick(ctx);
        me
    }

    pub fn pane_configuration(&self) -> ModelHandle<PaneConfiguration> {
        self.pane_configuration.clone()
    }

    pub fn focus(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.focus(&self.editor);
    }

    /// Sleep one interval, refresh the process table off the UI thread, then re-render and
    /// schedule the next tick.
    fn schedule_tick(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(mut table) = self.table.take() else {
            return;
        };
        let handle = ctx.spawn(
            async move {
                Timer::after(REFRESH_INTERVAL).await;
                table.refresh();
                table
            },
            |me, table, ctx| {
                me.table = Some(table);
                me.render_snapshot(ctx);
                me.schedule_tick(ctx);
            },
        );
        self.tick = Some(handle);
    }

    fn render_snapshot(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        let labels = shell_labels(ctx.window_id(), ctx);
        let text = table.snapshot(&labels, SortKey::Memory).plain_text();
        self.editor.update(ctx, |view, ctx| {
            view.reset(InitialBufferState::plain_text(&text), ctx);
            // ponytail: every tick resets the buffer and scrolls to the top, so a tree taller than
            // the pane cannot be scrolled here. The monitor view is the surface for long trees.
            let version = view.buffer_version(ctx);
            view.set_pending_scroll(ScrollTrigger::new(
                ScrollPosition::LineAndColumn(LineAndColumnArg {
                    line_num: 1,
                    column_num: Some(0),
                }),
                version,
            ));
        });
    }
}

impl Drop for ProcessPanelView {
    fn drop(&mut self) {
        if let Some(tick) = &self.tick {
            tick.abort();
        }
    }
}

impl Entity for ProcessPanelView {
    type Event = ProcessPanelViewEvent;
}

impl View for ProcessPanelView {
    fn ui_name() -> &'static str {
        "ProcessPanelView"
    }

    fn render(&self, _app: &AppContext) -> Box<dyn Element> {
        ChildView::new(&self.editor).finish()
    }
}

impl TypedActionView for ProcessPanelView {
    type Action = ProcessPanelViewAction;

    fn handle_action(&mut self, _action: &Self::Action, _ctx: &mut ViewContext<Self>) {
        // ProcessPanelViewAction is uninhabited.
    }
}

impl BackingView for ProcessPanelView {
    type PaneHeaderOverflowMenuAction = ProcessPanelViewAction;
    type CustomAction = ProcessPanelViewCustomAction;
    type AssociatedData = ();

    fn handle_pane_header_overflow_menu_action(
        &mut self,
        _action: &Self::PaneHeaderOverflowMenuAction,
        _ctx: &mut ViewContext<Self>,
    ) {
        // No overflow menu items are registered.
    }

    fn handle_custom_action(
        &mut self,
        _custom_action: &Self::CustomAction,
        _ctx: &mut ViewContext<Self>,
    ) {
        // ProcessPanelViewCustomAction is uninhabited.
    }

    fn close(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.emit(ProcessPanelViewEvent::Pane(PaneEvent::Close));
    }

    fn focus_contents(&mut self, ctx: &mut ViewContext<Self>) {
        self.focus(ctx);
    }

    fn render_header_content(
        &self,
        _ctx: &view::HeaderRenderContext<'_>,
        _app: &AppContext,
    ) -> HeaderContent {
        HeaderContent::Standard(StandardHeader {
            title: PROCESS_PANEL_HEADER_TEXT.to_string(),
            title_secondary: None,
            title_style: None,
            title_clip_config: ClipConfig::start(),
            title_max_width: None,
            left_of_title: None,
            right_of_title: None,
            left_of_overflow: None,
            options: StandardHeaderOptions::default(),
        })
    }

    fn set_focus_handle(&mut self, focus_handle: PaneFocusHandle, _ctx: &mut ViewContext<Self>) {
        self.focus_handle = Some(focus_handle);
    }
}
