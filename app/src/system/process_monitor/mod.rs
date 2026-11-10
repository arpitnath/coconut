//! Full-width process monitor, laid out like macOS Activity Monitor.
mod chart;
mod columns;
mod details;
mod format;
mod history;
mod network;
mod ports;
#[cfg(target_os = "macos")]
mod ports_macos;
mod rows;
mod sample;
#[cfg_attr(target_family = "wasm", path = "sampler_wasm.rs")]
mod sampler;
#[cfg(target_os = "macos")]
mod sampler_macos;
mod stop;
mod stop_prompt;
mod striped_rows;
mod summary;
mod table;
mod toolbar;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use instant::Instant;
use warpui::r#async::{SpawnedFutureHandle, Timer};
use warpui::elements::{
    Border, ClippedScrollStateHandle, Container, CornerRadius, CrossAxisAlignment, Element,
    Expanded, Flex, MainAxisSize, MouseStateHandle, ParentElement, Radius, ScrollStateHandle,
    Shrinkable, UniformListState,
};
use warpui::keymap::FixedBinding;
use warpui::{
    AppContext, Entity, SingletonEntity, TypedActionView, View, ViewContext, WeakViewHandle, id,
};

use self::columns::{ColumnId, MonitorTab, SortState};
use self::history::MonitorHistory;
use self::network::{
    HAS_PER_PROCESS_NETWORK, NetworkSnapshot, NetworkUsage, network_usage, sample_network,
};
use self::rows::{
    MonitorRow, ProcessEntry, ProcessMetrics, adjacent_pid, build_rows, total_metrics,
};
use self::sample::MonitorSample;
use self::sampler::ProcessSampler;
use self::stop::{StopMode, stop_process};
use self::table::value_font_size;
use crate::appearance::Appearance;
use crate::system::process_table::shell_labels;

const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
/// Keeps the charts filling while the monitor is closed. A sample costs about 40ms of CPU, so this
/// stays under 1% of one core.
const BACKGROUND_REFRESH_INTERVAL: Duration = Duration::from_secs(5);

const OUTER_MARGIN: f32 = 16.;
const SECTION_GAP: f32 = 12.;
const CORNER_RADIUS: f32 = 6.;
const DISCLOSURE_SIZE: f32 = 16.;
const SMALL_ICON_SIZE: f32 = 12.;

pub fn init(app: &mut AppContext) {
    let context = || id!(ProcessMonitorView::ui_name());
    app.register_fixed_bindings([
        FixedBinding::new("up", ProcessMonitorViewAction::SelectPrevious, context()),
        FixedBinding::new("down", ProcessMonitorViewAction::SelectNext, context()),
        FixedBinding::new(
            "left",
            ProcessMonitorViewAction::CollapseSelected,
            context(),
        ),
        FixedBinding::new("right", ProcessMonitorViewAction::ExpandSelected, context()),
        FixedBinding::new(
            "escape",
            ProcessMonitorViewAction::ClearSelection,
            context(),
        ),
    ]);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessMonitorViewAction {
    SelectTab(MonitorTab),
    SortBy(ColumnId),
    SelectRow(u32),
    ToggleGroup(u32),
    SelectPrevious,
    SelectNext,
    CollapseSelected,
    ExpandSelected,
    ClearSelection,
    RequestStop,
    ConfirmStop(StopMode),
    CancelStop,
}

/// Kept across refreshes so hover state survives a rebuild.
#[derive(Clone, Default)]
struct RowMouseStates {
    row: MouseStateHandle,
    disclosure: MouseStateHandle,
}

#[derive(Default)]
struct StopMouseStates {
    stop: MouseStateHandle,
    quit: MouseStateHandle,
    force_quit: MouseStateHandle,
    cancel: MouseStateHandle,
}

#[derive(Default)]
struct NetworkState {
    tick: Option<SpawnedFutureHandle>,
    snapshot: NetworkSnapshot,
    measured_at: Option<Instant>,
    usage: HashMap<u32, NetworkUsage>,
}

pub struct ProcessMonitorView {
    view_handle: WeakViewHandle<Self>,
    /// Moved into the background future while it samples.
    sampler: Option<ProcessSampler>,
    sample: MonitorSample,
    app_totals: ProcessMetrics,
    rows: Vec<MonitorRow>,
    /// The widest value in each of the current tab's columns, in pixels.
    value_widths: HashMap<ColumnId, f32>,
    history: MonitorHistory,
    network: NetworkState,
    tab: MonitorTab,
    sort_by_tab: HashMap<MonitorTab, SortState>,
    collapsed: HashSet<u32>,
    selected: Option<u32>,
    /// The process waiting on the Quit, Force Quit or Cancel prompt.
    pending_stop: Option<u32>,
    is_open: bool,
    next_sample: Option<SpawnedFutureHandle>,
    list_state: UniformListState,
    scroll_state: ScrollStateHandle,
    details_scroll_state: ClippedScrollStateHandle,
    tab_mouse_states: HashMap<MonitorTab, MouseStateHandle>,
    header_mouse_states: HashMap<ColumnId, MouseStateHandle>,
    row_mouse_states: HashMap<u32, RowMouseStates>,
    close_details_mouse_state: MouseStateHandle,
    stop_mouse_states: StopMouseStates,
}

impl ProcessMonitorView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let mut view = Self {
            view_handle: ctx.handle(),
            sampler: Some(ProcessSampler::new()),
            sample: MonitorSample::default(),
            app_totals: ProcessMetrics::default(),
            rows: Vec::new(),
            value_widths: HashMap::new(),
            history: MonitorHistory::default(),
            network: NetworkState::default(),
            tab: MonitorTab::Cpu,
            sort_by_tab: MonitorTab::ALL
                .into_iter()
                .map(|tab| (tab, tab.default_sort()))
                .collect(),
            collapsed: HashSet::new(),
            selected: None,
            pending_stop: None,
            is_open: false,
            next_sample: None,
            list_state: UniformListState::new(),
            scroll_state: ScrollStateHandle::default(),
            details_scroll_state: ClippedScrollStateHandle::default(),
            tab_mouse_states: MonitorTab::ALL
                .into_iter()
                .map(|tab| (tab, MouseStateHandle::default()))
                .collect(),
            header_mouse_states: MonitorTab::ALL
                .iter()
                .flat_map(|tab| tab.columns())
                .map(|column| (*column, MouseStateHandle::default()))
                .collect(),
            row_mouse_states: HashMap::new(),
            close_details_mouse_state: MouseStateHandle::default(),
            stop_mouse_states: StopMouseStates::default(),
        };
        view.schedule_next_sample(ctx);
        view
    }

    pub fn set_open(&mut self, is_open: bool, ctx: &mut ViewContext<Self>) {
        self.is_open = is_open;
        self.sync_network_sampling(ctx);
        if is_open {
            if let Some(next_sample) = self.next_sample.take() {
                next_sample.abort();
            }
            self.take_sample(ctx);
        }
    }

    fn refresh_interval(&self) -> Duration {
        if self.is_open {
            REFRESH_INTERVAL
        } else {
            BACKGROUND_REFRESH_INTERVAL
        }
    }

    fn schedule_next_sample(&mut self, ctx: &mut ViewContext<Self>) {
        let delay = self.refresh_interval();
        let handle = ctx.spawn(
            async move {
                Timer::after(delay).await;
            },
            |me, _, ctx| me.take_sample(ctx),
        );
        self.next_sample = Some(handle);
    }

    fn take_sample(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(mut sampler) = self.sampler.take() else {
            return;
        };
        let inspected = self.selected;
        let _ = ctx.spawn(
            async move {
                let sample = sampler.sample(inspected);
                (sampler, sample)
            },
            |me, (sampler, sample), ctx| {
                me.sampler = Some(sampler);
                me.apply_sample(sample, ctx);
                me.schedule_next_sample(ctx);
            },
        );
    }

    /// While closed, only the charts need the sample, so the UI work is skipped.
    fn apply_sample(&mut self, sample: MonitorSample, ctx: &mut ViewContext<Self>) {
        self.sample = sample;
        if self.is_open {
            self.annotate_entries(ctx);
            self.rebuild_rows(ctx);
        } else {
            self.app_totals = total_metrics(&self.sample.entries);
        }
        let seconds = self.refresh_interval().as_secs() as usize;
        self.history
            .record(&self.app_totals, &self.sample.system, seconds);
    }

    /// Adds what the sampler cannot know: terminal tabs and `nettop` traffic.
    fn annotate_entries(&mut self, ctx: &mut ViewContext<Self>) {
        let labels = shell_labels(ctx.window_id(), ctx);
        for entry in &mut self.sample.entries {
            if let Some(label) = labels.get(&entry.pid) {
                entry.subtitle = Some(label.clone());
            }
            let usage = self
                .network
                .usage
                .get(&entry.pid)
                .copied()
                .unwrap_or_default();
            entry.metrics.receive_rate = usage.receive_rate;
            entry.metrics.send_rate = usage.send_rate;
            entry.metrics.bytes_received = usage.totals.received;
            entry.metrics.bytes_sent = usage.totals.sent;
        }
        self.app_totals = total_metrics(&self.sample.entries);
    }

    fn sort(&self) -> SortState {
        self.sort_by_tab
            .get(&self.tab)
            .copied()
            .unwrap_or_else(|| self.tab.default_sort())
    }

    fn rebuild_rows(&mut self, ctx: &mut ViewContext<Self>) {
        self.rows = build_rows(&self.sample.entries, &self.collapsed, self.sort());
        self.measure_values(ctx);

        let live: HashSet<u32> = self.sample.entries.iter().map(|entry| entry.pid).collect();
        self.collapsed.retain(|pid| live.contains(pid));
        self.row_mouse_states.retain(|pid, _| live.contains(pid));
        for row in &self.rows {
            self.row_mouse_states.entry(row.pid).or_default();
        }
        if self.selected.is_some_and(|pid| !live.contains(&pid)) {
            self.selected = None;
        }
        if self.pending_stop.is_some_and(|pid| !live.contains(&pid)) {
            self.pending_stop = None;
        }
        ctx.notify();
    }

    fn measure_values(&mut self, ctx: &ViewContext<Self>) {
        let appearance = Appearance::as_ref(ctx);
        // Values are monospaced, so every character is as wide as an `m`.
        let char_width = ctx.font_cache().em_width(
            appearance.monospace_font_family(),
            value_font_size(appearance),
        );
        self.value_widths = self
            .tab
            .columns()
            .iter()
            .filter(|column| column.width().is_some())
            .map(|column| {
                let longest = self
                    .rows
                    .iter()
                    .map(|row| row.cell(*column).chars().count())
                    .max()
                    .unwrap_or_default();
                (*column, longest as f32 * char_width)
            })
            .collect();
    }

    /// `nettop` is only worth running while its numbers are on screen.
    fn sync_network_sampling(&mut self, ctx: &mut ViewContext<Self>) {
        let wanted = HAS_PER_PROCESS_NETWORK && self.is_open && self.tab == MonitorTab::Network;
        if !wanted {
            if let Some(tick) = self.network.tick.take() {
                tick.abort();
            }
            // Rates across the gap would be wrong, so traffic starts over on return.
            self.network = NetworkState::default();
            return;
        }
        if self.network.tick.is_none() {
            let handle = ctx.spawn(sample_network(), |me, snapshot, ctx| {
                me.network.tick = None;
                if let Some(snapshot) = snapshot {
                    me.apply_network_snapshot(snapshot, ctx);
                }
                me.sync_network_sampling(ctx);
            });
            self.network.tick = Some(handle);
        }
    }

    fn apply_network_snapshot(&mut self, snapshot: NetworkSnapshot, ctx: &mut ViewContext<Self>) {
        let now = Instant::now();
        let elapsed_secs = self
            .network
            .measured_at
            .map_or(0., |at| now.duration_since(at).as_secs_f64());
        self.network.usage = network_usage(&self.network.snapshot, &snapshot, elapsed_secs);
        self.network.snapshot = snapshot;
        self.network.measured_at = Some(now);
        self.annotate_entries(ctx);
        self.rebuild_rows(ctx);
    }

    fn select(&mut self, pid: Option<u32>, ctx: &mut ViewContext<Self>) {
        self.selected = pid;
        if let Some(index) = pid.and_then(|pid| self.rows.iter().position(|row| row.pid == pid)) {
            self.list_state.scroll_to(index);
        }
        ctx.notify();
    }

    fn set_collapsed(&mut self, pid: u32, is_collapsed: bool, ctx: &mut ViewContext<Self>) {
        if is_collapsed {
            self.collapsed.insert(pid);
        } else {
            self.collapsed.remove(&pid);
        }
        self.rebuild_rows(ctx);
        let selection_is_hidden = self
            .selected
            .is_some_and(|selected| self.rows.iter().all(|row| row.pid != selected));
        if selection_is_hidden {
            self.select(Some(pid), ctx);
        }
    }

    fn selected_row(&self) -> Option<&MonitorRow> {
        let pid = self.selected?;
        self.rows.iter().find(|row| row.pid == pid)
    }

    fn entry(&self, pid: u32) -> Option<&ProcessEntry> {
        self.sample.entries.iter().find(|entry| entry.pid == pid)
    }

    fn selected_entry(&self) -> Option<&ProcessEntry> {
        self.entry(self.selected?)
    }

    fn confirm_stop(&mut self, mode: StopMode, ctx: &mut ViewContext<Self>) {
        let pending = self.pending_stop.take().and_then(|pid| self.entry(pid));
        if let Some(entry) = pending.filter(|entry| entry.can_be_stopped())
            && let Err(error) = stop_process(entry.pid, mode)
        {
            log::warn!("Could not stop process {}: {error}", entry.pid);
        }
        ctx.notify();
    }

    /// A rounded, outlined surface.
    fn render_section(
        &self,
        content: Box<dyn Element>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        Container::new(content)
            .with_background(theme.background())
            .with_border(Border::all(1.).with_border_fill(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(CORNER_RADIUS)))
            .finish()
    }
}

impl Drop for ProcessMonitorView {
    fn drop(&mut self) {
        if let Some(next_sample) = &self.next_sample {
            next_sample.abort();
        }
        if let Some(tick) = &self.network.tick {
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

        let mut body = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Expanded::new(1., self.render_table(appearance)).finish());
        if let Some(entry) = self.selected_entry() {
            body.add_child(
                Container::new(self.render_details(entry, appearance))
                    .with_margin_left(SECTION_GAP)
                    .finish(),
            );
        }

        let mut content = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_toolbar(appearance));
        if let Some(entry) = self.pending_stop.and_then(|pid| self.entry(pid)) {
            content.add_child(self.render_stop_prompt(entry, appearance));
        }
        let content = content
            .with_child(
                Shrinkable::new(
                    1.,
                    Container::new(body.finish())
                        .with_vertical_margin(SECTION_GAP)
                        .finish(),
                )
                .finish(),
            )
            .with_child(self.render_summary(appearance))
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
            ProcessMonitorViewAction::SelectTab(tab) => {
                self.tab = *tab;
                self.sync_network_sampling(ctx);
                self.rebuild_rows(ctx);
            }
            ProcessMonitorViewAction::SortBy(column) => {
                let sort = self.sort().clicked(*column);
                self.sort_by_tab.insert(self.tab, sort);
                self.rebuild_rows(ctx);
            }
            ProcessMonitorViewAction::SelectRow(pid) => self.select(Some(*pid), ctx),
            ProcessMonitorViewAction::ToggleGroup(pid) => {
                let is_collapsed = !self.collapsed.contains(pid);
                self.set_collapsed(*pid, is_collapsed, ctx);
            }
            ProcessMonitorViewAction::SelectPrevious => {
                self.select(adjacent_pid(&self.rows, self.selected, false), ctx);
            }
            ProcessMonitorViewAction::SelectNext => {
                self.select(adjacent_pid(&self.rows, self.selected, true), ctx);
            }
            ProcessMonitorViewAction::CollapseSelected => {
                if let Some(row) = self.selected_row()
                    && row.has_children
                {
                    let pid = row.pid;
                    self.set_collapsed(pid, true, ctx);
                }
            }
            ProcessMonitorViewAction::ExpandSelected => {
                if let Some(pid) = self.selected {
                    self.set_collapsed(pid, false, ctx);
                }
            }
            ProcessMonitorViewAction::ClearSelection => {
                if self.pending_stop.take().is_some() {
                    ctx.notify();
                } else {
                    self.select(None, ctx);
                }
            }
            ProcessMonitorViewAction::RequestStop => {
                self.pending_stop = self
                    .selected_entry()
                    .filter(|entry| entry.can_be_stopped())
                    .map(|entry| entry.pid);
                ctx.notify();
            }
            ProcessMonitorViewAction::ConfirmStop(mode) => self.confirm_stop(*mode, ctx),
            ProcessMonitorViewAction::CancelStop => {
                self.pending_stop = None;
                ctx.notify();
            }
        }
    }
}
