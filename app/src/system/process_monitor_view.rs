//! Full-width process monitor that replaces the content area, like the agent management view.
//! Shows this app's process tree as a sortable table, refreshed once a second while open.
use std::time::Duration;

use warpui::r#async::{SpawnedFutureHandle, Timer};
use warpui::elements::{
    Align, Border, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container,
    CrossAxisAlignment, Element, Expanded, Fill, Flex, Hoverable, MainAxisSize, MouseStateHandle,
    ParentElement, ScrollbarWidth, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::text_layout::ClipConfig;
use warpui::{AppContext, Entity, SingletonEntity, TypedActionView, View, ViewContext};

use crate::appearance::Appearance;
use crate::system::process_table::{
    ProcessRow, ProcessTable, Snapshot, SortKey, memory, shell_labels,
};

const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const MEMORY_COLUMN_WIDTH: f32 = 96.;
const CPU_COLUMN_WIDTH: f32 = 72.;
const PID_COLUMN_WIDTH: f32 = 80.;
const INDENT_PER_LEVEL: f32 = 16.;
const ROW_VERTICAL_PADDING: f32 = 4.;
const OUTER_MARGIN: f32 = 16.;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessMonitorViewAction {
    SortBy(SortKey),
}

#[derive(Default)]
struct HeaderMouseStates {
    memory: MouseStateHandle,
    cpu: MouseStateHandle,
    pid: MouseStateHandle,
    name: MouseStateHandle,
}

pub struct ProcessMonitorView {
    /// Owned here between ticks; moved into the background future while it refreshes so the
    /// process-table walk never runs on the UI thread.
    table: Option<ProcessTable>,
    snapshot: Snapshot,
    sort: SortKey,
    /// Ticks run only while the monitor is showing; a tick that lands after close puts the table
    /// back and stops.
    is_open: bool,
    tick: Option<SpawnedFutureHandle>,
    scroll_state: ClippedScrollStateHandle,
    header_mouse_states: HeaderMouseStates,
}

impl ProcessMonitorView {
    pub fn new(_ctx: &mut ViewContext<Self>) -> Self {
        Self {
            table: Some(ProcessTable::new()),
            snapshot: Snapshot::default(),
            sort: SortKey::Memory,
            is_open: false,
            tick: None,
            scroll_state: ClippedScrollStateHandle::default(),
            header_mouse_states: HeaderMouseStates::default(),
        }
    }

    pub fn set_open(&mut self, is_open: bool, ctx: &mut ViewContext<Self>) {
        self.is_open = is_open;
        if !is_open {
            return;
        }
        if let Some(table) = self.table.as_mut() {
            table.refresh();
            self.rebuild_snapshot(ctx);
            self.schedule_tick(ctx);
        }
    }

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
                if me.is_open {
                    me.rebuild_snapshot(ctx);
                    me.schedule_tick(ctx);
                }
            },
        );
        self.tick = Some(handle);
    }

    fn rebuild_snapshot(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        let labels = shell_labels(ctx.window_id(), ctx);
        self.snapshot = table.snapshot(&labels, self.sort);
        ctx.notify();
    }

    fn header_mouse_state(&self, key: SortKey) -> &MouseStateHandle {
        match key {
            SortKey::Memory => &self.header_mouse_states.memory,
            SortKey::Cpu => &self.header_mouse_states.cpu,
            SortKey::Pid => &self.header_mouse_states.pid,
            SortKey::Name => &self.header_mouse_states.name,
        }
    }

    fn render_title(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let title = Text::new_inline(
            "Processes",
            appearance.ui_font_family(),
            appearance.ui_font_size() + 4.,
        )
        .with_style(Properties::default().weight(Weight::Semibold))
        .with_color(theme.active_ui_text_color().into())
        .finish();
        let summary = Text::new_inline(
            self.snapshot.summary(),
            appearance.ui_font_family(),
            appearance.ui_font_size(),
        )
        .with_color(theme.sub_text_color(theme.background()).into())
        .finish();

        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(title)
            .with_child(Container::new(summary).with_margin_left(12.).finish())
            .finish()
    }

    fn render_header_cell(
        &self,
        key: SortKey,
        label: &'static str,
        width: Option<f32>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let color = if self.sort == key {
            theme.main_text_color(theme.background())
        } else {
            theme.sub_text_color(theme.background())
        };
        let text = Text::new_inline(
            label,
            appearance.ui_font_family(),
            appearance.ui_font_size() - 1.,
        )
        .with_color(color.into())
        .finish();
        let aligned = if width.is_some() {
            Align::new(text).right().finish()
        } else {
            Align::new(text).left().finish()
        };
        let cell = Hoverable::new(self.header_mouse_state(key).clone(), |_| aligned)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(ProcessMonitorViewAction::SortBy(key));
            })
            .finish();
        match width {
            Some(width) => ConstrainedBox::new(cell).with_width(width).finish(),
            None => Expanded::new(1., cell).finish(),
        }
    }

    fn render_column_headers(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(self.render_header_cell(
                SortKey::Memory,
                "Memory",
                Some(MEMORY_COLUMN_WIDTH),
                appearance,
            ))
            .with_child(self.render_header_cell(
                SortKey::Cpu,
                "CPU",
                Some(CPU_COLUMN_WIDTH),
                appearance,
            ))
            .with_child(self.render_header_cell(
                SortKey::Pid,
                "PID",
                Some(PID_COLUMN_WIDTH),
                appearance,
            ))
            .with_child(
                Container::new(self.render_header_cell(SortKey::Name, "Process", None, appearance))
                    .with_margin_left(INDENT_PER_LEVEL)
                    .finish(),
            )
            .finish();

        Container::new(row)
            .with_padding_bottom(6.)
            .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
            .finish()
    }

    fn render_row(&self, row: &ProcessRow, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let background = theme.background();
        let main = theme.main_text_color(background);
        let sub = theme.sub_text_color(background);
        let mono = appearance.monospace_font_family();
        let size = appearance.ui_font_size();

        let number = |text: String, width: f32| {
            ConstrainedBox::new(
                Align::new(
                    Text::new_inline(text, mono, size)
                        .with_color(main.into())
                        .finish(),
                )
                .right()
                .finish(),
            )
            .with_width(width)
            .finish()
        };

        let mut name = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
        name.add_child(
            Text::new_inline(row.name.clone(), appearance.ui_font_family(), size)
                .with_color(main.into())
                .with_clip(ClipConfig::end())
                .finish(),
        );
        if let Some(label) = &row.label {
            name.add_child(
                Container::new(
                    Text::new_inline(label.clone(), appearance.ui_font_family(), size)
                        .with_color(sub.into())
                        .with_clip(ClipConfig::end())
                        .finish(),
                )
                .with_margin_left(8.)
                .finish(),
            );
        }
        let name = Container::new(name.finish())
            .with_margin_left(INDENT_PER_LEVEL * (row.depth as f32 + 1.))
            .finish();

        let cells = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(number(memory(row.rss_bytes), MEMORY_COLUMN_WIDTH))
            .with_child(number(format!("{:.1}%", row.cpu), CPU_COLUMN_WIDTH))
            .with_child(number(row.pid.to_string(), PID_COLUMN_WIDTH))
            .with_child(Expanded::new(1., name).finish())
            .finish();

        Container::new(cells)
            .with_vertical_padding(ROW_VERTICAL_PADDING)
            .finish()
    }
}

impl Drop for ProcessMonitorView {
    fn drop(&mut self) {
        if let Some(tick) = &self.tick {
            tick.abort();
        }
    }
}

impl Entity for ProcessMonitorView {
    type Event = ();
}

impl View for ProcessMonitorView {
    fn ui_name() -> &'static str {
        "ProcessMonitorView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let background = theme.background();

        let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for row in &self.snapshot.rows {
            rows.add_child(self.render_row(row, appearance));
        }
        let table = ClippedScrollable::vertical(
            self.scroll_state.clone(),
            rows.finish(),
            ScrollbarWidth::Auto,
            theme.disabled_text_color(background).into(),
            theme.main_text_color(background).into(),
            Fill::None,
        )
        .finish();

        let content = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_title(appearance))
            .with_child(
                Container::new(self.render_column_headers(appearance))
                    .with_margin_top(OUTER_MARGIN)
                    .finish(),
            )
            .with_child(Shrinkable::new(1., table).finish())
            .finish();

        Container::new(content)
            .with_uniform_margin(OUTER_MARGIN)
            .finish()
    }
}

impl TypedActionView for ProcessMonitorView {
    type Action = ProcessMonitorViewAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            ProcessMonitorViewAction::SortBy(key) => {
                self.sort = *key;
                self.rebuild_snapshot(ctx);
            }
        }
    }
}
