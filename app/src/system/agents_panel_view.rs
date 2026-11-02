//! Every CLI agent session running in any window, one row each, refreshed on session events and
//! once a second while open. One view type serves both the full-width content panel and the
//! toolbar popover.
use std::path::Path;
use std::time::Duration;

use instant::Instant;
use warp_core::paths::home_relative_path;
use warp_core::ui::theme::color::internal_colors;
use warp_core::ui::theme::{Fill as ThemeFill, WarpTheme};
use warpui::r#async::{SpawnedFutureHandle, Timer};
use warpui::elements::{
    Border, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container, CornerRadius,
    CrossAxisAlignment, Dismiss, DispatchEventResult, Element, Empty, EventHandler, Expanded, Fill,
    Flex, Hoverable, MainAxisSize, MouseStateHandle, ParentElement, Radius, Rect, ScrollbarWidth,
    Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::FixedBinding;
use warpui::keymap::macros::id;
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{AppContext, Entity, EntityId, SingletonEntity, TypedActionView, View, ViewContext};

use crate::appearance::Appearance;
use crate::terminal::cli_agent_sessions::registry::{
    AgentSessionEntry, agent_sessions, format_time_in_state,
};
use crate::terminal::cli_agent_sessions::{
    BlockedSource, CLIAgentSessionStatus, CLIAgentSessionsModel,
};
use crate::ui_components::icons::Icon;

const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const OUTER_MARGIN: f32 = 16.;
const ICON_SIZE: f32 = 14.;
const DOT_SIZE: f32 = 7.;
const POPOVER_WIDTH: f32 = 440.;
const POPOVER_MAX_HEIGHT: f32 = 520.;
const EMPTY_TEXT: &str = "No agent sessions. Run claude or codex in any terminal.";

/// Registers the panel's key bindings.
pub fn init(app: &mut AppContext) {
    app.register_fixed_bindings([FixedBinding::new(
        "escape",
        AgentsPanelViewAction::Close,
        id!(AgentsPanelView::ui_name()),
    )]);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentsPanelViewAction {
    Jump(EntityId),
    Close,
}

/// Event emitted by the [`AgentsPanelView`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentsPanelViewEvent {
    /// A row was clicked; the workspace closes the panel and focuses that terminal.
    Jump {
        terminal_view_id: EntityId,
    },
    Close,
}

/// Lists every live CLI agent session across windows.
pub struct AgentsPanelView {
    /// Popover chrome (fixed width, dismiss on outside click) instead of the full-width panel.
    popover: bool,
    entries: Vec<AgentSessionEntry>,
    row_mouse_states: Vec<MouseStateHandle>,
    /// Refreshes run only while the panel is showing.
    is_open: bool,
    tick: Option<SpawnedFutureHandle>,
    scroll_state: ClippedScrollStateHandle,
}

impl AgentsPanelView {
    pub fn new(popover: bool, ctx: &mut ViewContext<Self>) -> Self {
        ctx.subscribe_to_model(&CLIAgentSessionsModel::handle(ctx), |me, _, _, ctx| {
            if me.is_open {
                me.refresh(ctx);
            }
        });
        Self {
            popover,
            entries: Vec::new(),
            row_mouse_states: Vec::new(),
            is_open: false,
            tick: None,
            scroll_state: ClippedScrollStateHandle::default(),
        }
    }

    pub fn set_open(&mut self, is_open: bool, ctx: &mut ViewContext<Self>) {
        self.is_open = is_open;
        if let Some(tick) = self.tick.take() {
            tick.abort();
        }
        if is_open {
            self.refresh(ctx);
            self.schedule_tick(ctx);
        }
    }

    fn schedule_tick(&mut self, ctx: &mut ViewContext<Self>) {
        let handle = ctx.spawn(Timer::after(REFRESH_INTERVAL), |me, _, ctx| {
            if me.is_open {
                me.refresh(ctx);
                me.schedule_tick(ctx);
            }
        });
        self.tick = Some(handle);
    }

    fn refresh(&mut self, ctx: &mut ViewContext<Self>) {
        self.entries = agent_sessions(ctx);
        self.row_mouse_states
            .resize_with(self.entries.len(), MouseStateHandle::default);
        ctx.notify();
    }

    fn render_title(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let background = self.background(theme);
        let waiting = self
            .entries
            .iter()
            .filter(|entry| matches!(entry.status, CLIAgentSessionStatus::Blocked { .. }))
            .count();
        let summary = match (self.entries.len(), waiting) {
            (0, _) => String::new(),
            (1, 0) => "1 session".to_string(),
            (total, 0) => format!("{total} sessions"),
            (total, waiting) => format!("{total} sessions, {waiting} waiting"),
        };
        let size_bump = if self.popover { 1. } else { 4. };
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Text::new_inline(
                    "Agents",
                    appearance.ui_font_family(),
                    appearance.ui_font_size() + size_bump,
                )
                .with_style(Properties::default().weight(Weight::Semibold))
                .with_color(theme.main_text_color(background).into())
                .finish(),
            )
            .with_child(
                Container::new(
                    Text::new_inline(
                        summary,
                        appearance.ui_font_family(),
                        appearance.ui_font_size(),
                    )
                    .with_color(theme.sub_text_color(background).into())
                    .finish(),
                )
                .with_margin_left(12.)
                .finish(),
            )
            .finish()
    }

    fn render_row(
        &self,
        entry: &AgentSessionEntry,
        mouse_state: MouseStateHandle,
        now: Instant,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let background = self.background(theme);
        let main = theme.main_text_color(background);
        let sub = theme.sub_text_color(background);
        let font = appearance.ui_font_family();
        let mono = appearance.monospace_font_family();
        let size = appearance.ui_font_size();
        let text = |content: String, color: ThemeFill| {
            Text::new_inline(content, font, size)
                .with_color(color.into())
                .with_clip(ClipConfig::end())
                .finish()
        };

        let (icon, icon_color) = match entry.agent.icon() {
            Some(icon) => (
                icon,
                entry
                    .agent
                    .brand_color()
                    .map(ThemeFill::Solid)
                    .unwrap_or(main),
            ),
            None => (Icon::Terminal, sub),
        };
        let (word, dot_color) = status_word_and_color(&entry.status, theme);
        let dot = ConstrainedBox::new(
            Rect::new()
                .with_background(dot_color)
                .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
                .finish(),
        )
        .with_width(DOT_SIZE)
        .with_height(DOT_SIZE)
        .finish();

        let header = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                ConstrainedBox::new(icon.to_warpui_icon(icon_color).finish())
                    .with_width(ICON_SIZE)
                    .with_height(ICON_SIZE)
                    .finish(),
            )
            .with_child(
                Container::new(
                    Text::new_inline(entry.agent.display_name(), font, size)
                        .with_style(Properties::default().weight(Weight::Semibold))
                        .with_color(main.into())
                        .finish(),
                )
                .with_margin_left(8.)
                .finish(),
            )
            .with_child(Container::new(dot).with_margin_left(10.).finish())
            .with_child(
                Container::new(text(word.to_string(), main))
                    .with_margin_left(6.)
                    .finish(),
            )
            .with_child(Expanded::new(1., Empty::new().finish()).finish())
            .with_child(
                Text::new_inline(
                    format_time_in_state(now.saturating_duration_since(entry.status_since)),
                    mono,
                    size - 1.,
                )
                .with_color(sub.into())
                .finish(),
            )
            .finish();

        let place = format!(
            "{}  ·  {}",
            entry
                .location
                .project_name
                .as_deref()
                .unwrap_or("no project"),
            entry.location.tab_title
        );

        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(header)
            .with_child(
                Container::new(text(place, sub))
                    .with_margin_top(3.)
                    .finish(),
            );
        if let Some(prompt) = entry.query.as_deref().or(entry.summary.as_deref()) {
            let line = prompt.lines().next().unwrap_or_default().to_string();
            column.add_child(
                Container::new(text(line, main))
                    .with_margin_top(3.)
                    .finish(),
            );
        }
        let mut details = entry
            .cwd
            .as_deref()
            .map(|cwd| home_relative_path(Path::new(cwd)))
            .unwrap_or_default();
        if !self.popover
            && let Some(transcript) = entry.transcript_path.as_deref()
        {
            details = format!("{details}    {}", home_relative_path(Path::new(transcript)));
        }
        if !details.is_empty() {
            column.add_child(
                Container::new(
                    Text::new_inline(details, mono, size - 1.)
                        .with_color(sub.into())
                        .with_clip(ClipConfig::start())
                        .finish(),
                )
                .with_margin_top(3.)
                .finish(),
            );
        }

        let row = column.finish();
        let terminal_view_id = entry.terminal_view_id;
        let hover = internal_colors::fg_overlay_2(theme);
        Hoverable::new(mouse_state, move |state| {
            let mut container = Container::new(row)
                .with_vertical_padding(8.)
                .with_horizontal_padding(12.)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
            if state.is_hovered() {
                container = container.with_background(hover);
            }
            container.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(AgentsPanelViewAction::Jump(terminal_view_id));
        })
        .finish()
    }

    fn render_list(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let background = self.background(theme);
        if self.entries.is_empty() {
            return Container::new(
                Text::new_inline(
                    EMPTY_TEXT,
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_color(theme.sub_text_color(background).into())
                .finish(),
            )
            .with_vertical_padding(12.)
            .with_horizontal_padding(12.)
            .finish();
        }
        let now = Instant::now();
        let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (entry, mouse_state) in self.entries.iter().zip(&self.row_mouse_states) {
            rows.add_child(self.render_row(entry, mouse_state.clone(), now, appearance));
        }
        ClippedScrollable::vertical(
            self.scroll_state.clone(),
            rows.finish(),
            ScrollbarWidth::Auto,
            theme.disabled_text_color(background).into(),
            theme.main_text_color(background).into(),
            Fill::None,
        )
        .finish()
    }

    fn background(&self, theme: &WarpTheme) -> ThemeFill {
        if self.popover {
            theme.surface_2()
        } else {
            theme.background()
        }
    }
}

/// The state word and its semantic colour from the theme's normal ANSI slots.
fn status_word_and_color(
    status: &CLIAgentSessionStatus,
    theme: &WarpTheme,
) -> (&'static str, ThemeFill) {
    let ansi = theme.terminal_colors().normal;
    match status {
        CLIAgentSessionStatus::Blocked { source, .. } => {
            let word = match source {
                BlockedSource::QuestionAsked => "Question",
                BlockedSource::NeedsInput => "Needs input",
                BlockedSource::PermissionRequest => "Permission",
            };
            (word, ansi.yellow.into())
        }
        CLIAgentSessionStatus::InProgress => ("Working", ansi.blue.into()),
        CLIAgentSessionStatus::Success => ("Done", ansi.green.into()),
        CLIAgentSessionStatus::Failed { .. } => ("Failed", ansi.red.into()),
        CLIAgentSessionStatus::Cancelled => ("Cancelled", theme.sub_text_color(theme.background())),
    }
}

impl Drop for AgentsPanelView {
    fn drop(&mut self) {
        if let Some(tick) = &self.tick {
            tick.abort();
        }
    }
}

impl Entity for AgentsPanelView {
    type Event = AgentsPanelViewEvent;
}

impl View for AgentsPanelView {
    fn ui_name() -> &'static str {
        "AgentsPanelView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();

        if !self.popover {
            let content = Flex::column()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(
                    Container::new(self.render_title(appearance))
                        .with_margin_bottom(8.)
                        .finish(),
                )
                .with_child(Shrinkable::new(1., self.render_list(appearance)).finish())
                .finish();
            return Container::new(content)
                .with_uniform_margin(OUTER_MARGIN)
                .finish();
        }

        let column = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(self.render_title(appearance))
                    .with_vertical_padding(8.)
                    .with_horizontal_padding(12.)
                    .finish(),
            )
            .with_child(Shrinkable::new(1., self.render_list(appearance)).finish())
            .finish();
        let popup = Container::new(column)
            .with_padding_bottom(4.)
            .with_background(theme.surface_2())
            .with_border(Border::all(1.).with_border_fill(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
            .finish();
        let popup = EventHandler::new(popup)
            .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
            .finish();
        Dismiss::new(
            ConstrainedBox::new(popup)
                .with_width(POPOVER_WIDTH)
                .with_max_height(POPOVER_MAX_HEIGHT)
                .finish(),
        )
        .on_dismiss(|ctx, _app| ctx.dispatch_typed_action(AgentsPanelViewAction::Close))
        .prevent_interaction_with_other_elements()
        .finish()
    }
}

impl TypedActionView for AgentsPanelView {
    type Action = AgentsPanelViewAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            AgentsPanelViewAction::Jump(terminal_view_id) => {
                ctx.emit(AgentsPanelViewEvent::Jump {
                    terminal_view_id: *terminal_view_id,
                });
            }
            AgentsPanelViewAction::Close => ctx.emit(AgentsPanelViewEvent::Close),
        }
    }
}
