//! The bottom section: system stats, the history chart and Coconut stats.
use pathfinder_color::ColorU;
use warp_core::ui::theme::Fill;
use warp_core::ui::theme::color::internal_colors;
use warpui::elements::{
    ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Element, Expanded, Flex,
    MainAxisAlignment, MainAxisSize, ParentElement, Radius, Rect, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};

use super::chart::{ChartColors, ResourceChart};
use super::columns::MonitorTab;
use super::details::render_field;
use super::format::{format_bytes, format_rate};
use super::history::{ChartPoint, ChartScale};
use super::network::HAS_PER_PROCESS_NETWORK;
use super::{ProcessMonitorView, SECTION_GAP};
use crate::appearance::Appearance;

const SUMMARY_HEIGHT: f32 = 148.;
const STATS_WIDTH: f32 = 200.;
const LEGEND_SWATCH_SIZE: f32 = 10.;

struct StatLine {
    label: &'static str,
    value: String,
}

fn stat(label: &'static str, value: String) -> StatLine {
    StatLine { label, value }
}

struct ResourceSummary {
    system_stats: Vec<StatLine>,
    app_stats: Vec<StatLine>,
    chart_title: &'static str,
    chart_points: Vec<ChartPoint>,
}

impl ProcessMonitorView {
    pub(super) fn render_summary(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let summary = self.resource_summary();
        let chart = render_chart(summary.chart_title, summary.chart_points, appearance);

        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(render_stats(
                "System",
                theme.main_text_color(theme.background()),
                summary.system_stats,
                appearance,
            ))
            .with_child(
                Expanded::new(
                    1.,
                    Container::new(chart).with_horizontal_margin(16.).finish(),
                )
                .finish(),
            )
            .with_child(render_stats(
                "Coconut",
                theme.accent(),
                summary.app_stats,
                appearance,
            ))
            .finish();

        let section = Container::new(row)
            .with_uniform_padding(SECTION_GAP)
            .finish();
        ConstrainedBox::new(self.render_section(section, appearance))
            .with_height(SUMMARY_HEIGHT)
            .finish()
    }

    fn resource_summary(&self) -> ResourceSummary {
        match self.tab {
            MonitorTab::Cpu => self.cpu_summary(),
            MonitorTab::Memory => self.memory_summary(),
            MonitorTab::Disk => self.disk_summary(),
            MonitorTab::Network => self.network_summary(),
        }
    }

    fn cpu_summary(&self) -> ResourceSummary {
        let system = &self.sample.system;
        let app = &self.app_totals;
        let idle = (100. - system.cpu_percent).max(0.);
        ResourceSummary {
            system_stats: vec![
                stat("Usage", format!("{:.1}%", system.cpu_percent)),
                stat("Idle", format!("{idle:.1}%")),
                stat("Cores", system.logical_cores.to_string()),
                stat("Processes", system.process_count.to_string()),
            ],
            app_stats: vec![
                stat(
                    "Share of System",
                    format!("{:.1}%", system.app_cpu_percent(app)),
                ),
                stat("% of One Core", format!("{:.1}%", app.cpu)),
                stat("Threads", app.threads.to_string()),
                stat("Processes", self.sample.entries.len().to_string()),
            ],
            chart_title: "CPU Load",
            chart_points: self.history.cpu.points(ChartScale::Fixed(100.)),
        }
    }

    fn memory_summary(&self) -> ResourceSummary {
        let system = &self.sample.system;
        let app = &self.app_totals;
        let share = app.memory_bytes as f64 / system.used_memory.max(1) as f64 * 100.;
        ResourceSummary {
            system_stats: vec![
                stat("Physical Memory", format_bytes(system.total_memory)),
                stat("Memory Used", format_bytes(system.used_memory)),
                stat("Swap Used", format_bytes(system.used_swap)),
            ],
            app_stats: vec![
                stat("Memory", format_bytes(app.memory_bytes)),
                stat("Real Mem", format_bytes(app.real_memory_bytes)),
                stat("Share of Used", format!("{share:.1}%")),
            ],
            chart_title: "Memory Used",
            chart_points: self
                .history
                .memory
                .points(ChartScale::Fixed(system.total_memory as f64)),
        }
    }

    fn disk_summary(&self) -> ResourceSummary {
        let system = &self.sample.system;
        let app = &self.app_totals;
        ResourceSummary {
            system_stats: vec![
                stat("Read/s", format_rate(system.disk_read_rate)),
                stat("Written/s", format_rate(system.disk_write_rate)),
            ],
            app_stats: vec![
                stat("Read/s", format_rate(app.read_rate)),
                stat("Written/s", format_rate(app.write_rate)),
                stat("Bytes Read", format_bytes(app.bytes_read)),
                stat("Bytes Written", format_bytes(app.bytes_written)),
            ],
            chart_title: "Disk Activity",
            chart_points: self.history.disk.points(ChartScale::Auto),
        }
    }

    fn network_summary(&self) -> ResourceSummary {
        let system = &self.sample.system;
        let app = &self.app_totals;
        let app_stats = if HAS_PER_PROCESS_NETWORK {
            vec![
                stat("Received/s", format_rate(app.receive_rate)),
                stat("Sent/s", format_rate(app.send_rate)),
                stat("Rcvd Bytes", format_bytes(app.bytes_received)),
                stat("Sent Bytes", format_bytes(app.bytes_sent)),
            ]
        } else {
            Vec::new()
        };
        ResourceSummary {
            system_stats: vec![
                stat("Received/s", format_rate(system.network_receive_rate)),
                stat("Sent/s", format_rate(system.network_send_rate)),
            ],
            app_stats,
            chart_title: "Network Activity",
            chart_points: self.history.network.points(ChartScale::Auto),
        }
    }
}

fn render_stats(
    title: &'static str,
    title_color: Fill,
    stats: Vec<StatLine>,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let title = Text::new_inline(
        title,
        appearance.ui_font_family(),
        appearance.ui_font_size() - 1.,
    )
    .with_style(Properties::default().weight(Weight::Semibold))
    .with_color(title_color.into())
    .finish();

    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(Container::new(title).with_margin_bottom(6.).finish());
    for line in stats {
        column.add_child(
            Container::new(render_field(line.label, line.value, appearance))
                .with_margin_bottom(3.)
                .finish(),
        );
    }
    ConstrainedBox::new(column.finish())
        .with_width(STATS_WIDTH)
        .finish()
}

fn render_legend_item(
    label: &'static str,
    color: ColorU,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let swatch = ConstrainedBox::new(
        Rect::new()
            .with_background_color(color)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.)))
            .finish(),
    )
    .with_width(LEGEND_SWATCH_SIZE)
    .with_height(LEGEND_SWATCH_SIZE)
    .finish();
    let label = Text::new_inline(
        label,
        appearance.ui_font_family(),
        appearance.ui_font_size() - 2.,
    )
    .with_color(theme.sub_text_color(theme.background()).into())
    .finish();

    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(swatch)
        .with_child(Container::new(label).with_margin_left(4.).finish())
        .finish()
}

fn render_chart(
    title: &'static str,
    points: Vec<ChartPoint>,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let app_color = theme.accent().into_solid();
    let other_color = internal_colors::neutral_4(theme);

    let title = Text::new_inline(
        title,
        appearance.ui_font_family(),
        appearance.ui_font_size() - 1.,
    )
    .with_style(Properties::default().weight(Weight::Semibold))
    .with_color(theme.main_text_color(theme.background()).into())
    .finish();
    let legend = Flex::row()
        .with_child(render_legend_item("Coconut", app_color, appearance))
        .with_child(
            Container::new(render_legend_item(
                "Rest of System",
                other_color,
                appearance,
            ))
            .with_margin_left(12.)
            .finish(),
        )
        .finish();
    let heading = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(title)
        .with_child(legend)
        .finish();

    let chart = ResourceChart::new(
        points,
        ChartColors {
            app: app_color,
            other: other_color,
            background: theme.surface_1().into(),
            grid: theme.surface_overlay_1().into(),
            border: theme.outline().into(),
        },
    )
    .finish();

    Flex::column()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(Container::new(heading).with_margin_bottom(6.).finish())
        .with_child(Shrinkable::new(1., chart).finish())
        .finish()
}
