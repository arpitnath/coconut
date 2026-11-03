//! The panel describing the selected process.
use warp_core::ui::theme::Fill as ThemeFill;
use warpui::elements::{
    Align, Border, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment, Element,
    Expanded, Fill, Flex, Hoverable, MainAxisAlignment, MainAxisSize, ParentElement,
    ScrollbarWidth, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;

use super::format::{format_bytes, format_cpu_time, format_duration};
use super::rows::ProcessEntry;
use super::sample::{ProcessDetails, ThreadSample};
use super::{DISCLOSURE_SIZE, ProcessMonitorView, ProcessMonitorViewAction, SECTION_GAP};
use crate::appearance::Appearance;
use crate::ui_components::icons::Icon;

const DETAILS_WIDTH: f32 = 320.;
const THREAD_CPU_WIDTH: f32 = 56.;
const THREAD_STATE_WIDTH: f32 = 72.;
const FIELD_GAP: f32 = 4.;

impl ProcessMonitorView {
    pub(super) fn render_details(
        &self,
        entry: &ProcessEntry,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let background = theme.background();
        let details = self
            .sample
            .details
            .as_ref()
            .filter(|details| details.pid == entry.pid);

        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_details_header(entry, appearance));
        add_process_section(&mut column, entry, details, appearance);
        add_resources_section(&mut column, entry, appearance);
        if let Some(details) = details {
            add_location_section(&mut column, details, appearance);
            add_threads_section(&mut column, details, appearance);
        }

        let scrollable = ClippedScrollable::vertical(
            self.details_scroll_state.clone(),
            Container::new(column.finish())
                .with_uniform_padding(SECTION_GAP)
                .finish(),
            ScrollbarWidth::Auto,
            theme.disabled_text_color(background).into(),
            theme.main_text_color(background).into(),
            Fill::None,
        )
        .finish();

        ConstrainedBox::new(self.render_section(scrollable, appearance))
            .with_width(DETAILS_WIDTH)
            .finish()
    }

    fn render_details_header(
        &self,
        entry: &ProcessEntry,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let background = theme.background();
        let close = Hoverable::new(self.close_details_mouse_state.clone(), move |mouse| {
            let color = if mouse.is_hovered() {
                theme.main_text_color(background)
            } else {
                theme.sub_text_color(background)
            };
            ConstrainedBox::new(Icon::X.to_warpui_icon(color).finish())
                .with_width(DISCLOSURE_SIZE)
                .with_height(DISCLOSURE_SIZE)
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(ProcessMonitorViewAction::ClearSelection);
        })
        .finish();

        let title = Text::new_inline(
            entry.name.clone(),
            appearance.ui_font_family(),
            appearance.ui_font_size() + 1.,
        )
        .with_style(Properties::default().weight(Weight::Semibold))
        .with_color(theme.main_text_color(background).into())
        .with_clip(ClipConfig::end())
        .finish();

        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Expanded::new(1., title).finish())
            .with_child(close)
            .finish()
    }
}

fn add_process_section(
    column: &mut Flex,
    entry: &ProcessEntry,
    details: Option<&ProcessDetails>,
    appearance: &Appearance,
) {
    column.add_child(render_section_heading("Process".to_string(), appearance));
    column.add_child(render_spaced_field(
        "PID",
        entry.pid.to_string(),
        appearance,
    ));
    if let Some(parent) = entry.parent {
        column.add_child(render_spaced_field(
            "Parent",
            parent.to_string(),
            appearance,
        ));
    }
    if let Some(details) = details {
        column.add_child(render_spaced_field(
            "Status",
            details.status.clone(),
            appearance,
        ));
        column.add_child(render_spaced_field(
            "Running For",
            format_duration(details.run_time_secs),
            appearance,
        ));
    }
    for (index, port) in entry.ports.iter().enumerate() {
        let label = if index == 0 { "Listening On" } else { "" };
        column.add_child(render_spaced_field(label, port.to_string(), appearance));
    }
}

fn add_resources_section(column: &mut Flex, entry: &ProcessEntry, appearance: &Appearance) {
    let metrics = &entry.metrics;
    column.add_child(render_section_heading("Resources".to_string(), appearance));
    for (label, value) in [
        ("% CPU", format!("{:.1}", metrics.cpu)),
        ("CPU Time", format_cpu_time(metrics.cpu_time_ms)),
        ("Memory", format_bytes(metrics.memory_bytes)),
        ("Real Mem", format_bytes(metrics.real_memory_bytes)),
        ("Bytes Read", format_bytes(metrics.bytes_read)),
        ("Bytes Written", format_bytes(metrics.bytes_written)),
    ] {
        column.add_child(render_spaced_field(label, value, appearance));
    }
}

fn add_location_section(column: &mut Flex, details: &ProcessDetails, appearance: &Appearance) {
    let fields: Vec<_> = [
        ("Path", &details.path),
        ("Working Directory", &details.working_directory),
        ("Command", &details.command),
    ]
    .into_iter()
    .filter_map(|(label, value)| Some((label, value.as_ref()?)))
    .collect();
    if fields.is_empty() {
        return;
    }

    column.add_child(render_section_heading("Location".to_string(), appearance));
    for (label, value) in fields {
        column.add_child(
            Container::new(render_long_field(label, value, appearance))
                .with_margin_top(FIELD_GAP)
                .finish(),
        );
    }
}

fn add_threads_section(column: &mut Flex, details: &ProcessDetails, appearance: &Appearance) {
    if details.threads.is_empty() {
        return;
    }
    let title = format!("Threads ({})", details.threads.len());
    column.add_child(render_section_heading(title, appearance));
    for (index, thread) in details.threads.iter().enumerate() {
        let name = thread
            .name
            .clone()
            .unwrap_or_else(|| format!("Thread {}", index + 1));
        column.add_child(render_thread(name, thread, appearance));
    }
}

fn render_section_heading(title: String, appearance: &Appearance) -> Box<dyn Element> {
    let theme = appearance.theme();
    Container::new(
        Text::new_inline(
            title,
            appearance.ui_font_family(),
            appearance.ui_font_size() - 1.,
        )
        .with_style(Properties::default().weight(Weight::Semibold))
        .with_color(theme.main_text_color(theme.background()).into())
        .finish(),
    )
    .with_margin_top(SECTION_GAP)
    .with_padding_bottom(FIELD_GAP)
    .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
    .finish()
}

fn render_spaced_field(
    label: &'static str,
    value: String,
    appearance: &Appearance,
) -> Box<dyn Element> {
    Container::new(render_field(label, value, appearance))
        .with_margin_top(FIELD_GAP)
        .finish()
}

/// A label on the left and its value on the right.
pub(super) fn render_field(
    label: &'static str,
    value: String,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let background = theme.background();
    let size = appearance.ui_font_size() - 1.;
    let value = Text::new_inline(value, appearance.monospace_font_family(), size)
        .with_color(theme.main_text_color(background).into())
        .with_clip(ClipConfig::start())
        .finish();

    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
        .with_child(
            Text::new_inline(label, appearance.ui_font_family(), size)
                .with_color(theme.sub_text_color(background).into())
                .finish(),
        )
        .with_child(Shrinkable::new(1., Align::new(value).right().finish()).finish())
        .finish()
}

/// A value too long for one line, such as a path.
fn render_long_field(
    label: &'static str,
    value: &str,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let background = theme.background();
    let size = appearance.ui_font_size();
    let value = Text::new(
        value.to_string(),
        appearance.monospace_font_family(),
        size - 2.,
    )
    .with_color(theme.main_text_color(background).into())
    .finish();

    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(
            Text::new_inline(label, appearance.ui_font_family(), size - 1.)
                .with_color(theme.sub_text_color(background).into())
                .finish(),
        )
        .with_child(Container::new(value).with_margin_top(2.).finish())
        .finish()
}

fn render_thread(name: String, thread: &ThreadSample, appearance: &Appearance) -> Box<dyn Element> {
    let theme = appearance.theme();
    let background = theme.background();
    let size = appearance.ui_font_size() - 1.;

    let fixed_cell = |text: String, width: f32, color: ThemeFill| {
        ConstrainedBox::new(
            Align::new(
                Text::new_inline(text, appearance.monospace_font_family(), size - 1.)
                    .with_color(color.into())
                    .finish(),
            )
            .right()
            .finish(),
        )
        .with_width(width)
        .finish()
    };

    let name = Text::new_inline(name, appearance.ui_font_family(), size)
        .with_color(theme.main_text_color(background).into())
        .with_clip(ClipConfig::end())
        .finish();
    let row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(Expanded::new(1., name).finish())
        .with_child(fixed_cell(
            format!("{:.1}%", thread.cpu),
            THREAD_CPU_WIDTH,
            theme.main_text_color(background),
        ))
        .with_child(fixed_cell(
            thread.state.clone(),
            THREAD_STATE_WIDTH,
            theme.sub_text_color(background),
        ))
        .finish();
    Container::new(row).with_vertical_padding(2.).finish()
}
