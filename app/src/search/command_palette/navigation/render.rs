use warpui::Element;
use warpui::elements::{
    Align, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Flex, Highlight,
    ParentElement, Radius, Shrinkable,
};
use warpui::fonts::{Properties, Weight};
use warpui::ui_components::components::{UiComponent, UiComponentStyles};

use crate::appearance::Appearance;
use crate::search::command_palette::navigation::search::SessionHighlightIndices;
use crate::search::result_renderer::ItemHighlightState;
use crate::session_management::{CommandContext, SessionNavigationData};

/// The CLI agent running in a session, as the palette shows it.
pub struct AgentRow {
    pub name: &'static str,
    pub status: String,
    pub title: Option<String>,
}

/// Renders a navigation session on one line: what it is doing, then where.
pub fn render_navigation_session(
    session: &SessionNavigationData,
    agent: Option<&AgentRow>,
    appearance: &Appearance,
    item_highlight_state: ItemHighlightState,
    is_active_session: bool,
    highlight_indices: &SessionHighlightIndices,
) -> Box<dyn Element> {
    let (primary, primary_highlights, state) = match agent {
        Some(agent) => (
            agent
                .title
                .clone()
                .unwrap_or_else(|| agent.name.to_string()),
            None,
            Some(format!("{} · {}", agent.name, agent.status)),
        ),
        None => match session.command_context() {
            CommandContext::RunningCommand {
                running_command: text,
            }
            | CommandContext::RunningAIBlock { prompt: text } => (
                text,
                highlight_indices.command_indices.clone(),
                Some("running".to_string()),
            ),
            CommandContext::LastRunCommand {
                last_run_command: text,
                ..
            }
            | CommandContext::LastRunAIBlock { prompt: text }
                if !text.is_empty() =>
            {
                (text, highlight_indices.command_indices.clone(), None)
            }
            CommandContext::LastRunCommand { .. }
            | CommandContext::LastRunAIBlock { .. }
            | CommandContext::None => ("Terminal".to_string(), None, None),
        },
    };
    let folder = session.cwd().map(folder_name);
    let detail = [state, folder]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");

    let font_size = appearance.monospace_font_size();
    let main_color = item_highlight_state.main_text_fill(appearance).into_solid();
    let mut primary = appearance
        .ui_builder()
        .span(primary)
        .with_style(UiComponentStyles {
            font_family_id: Some(appearance.ui_font_family()),
            font_size: Some(font_size),
            font_color: Some(main_color),
            ..Default::default()
        });
    if let Some(indices) = primary_highlights {
        let highlight = Highlight::new()
            .with_properties(Properties::default().weight(Weight::Bold))
            .with_foreground_color(main_color);
        primary = primary.with_highlights(indices, highlight);
    }

    let mut row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
    row.add_child(Shrinkable::new(1., primary.build().finish()).finish());
    if !detail.is_empty() {
        let detail = appearance
            .ui_builder()
            .span(detail)
            .with_style(UiComponentStyles {
                font_family_id: Some(appearance.ui_font_family()),
                font_size: Some(font_size - 2.),
                font_color: Some(item_highlight_state.sub_text_fill(appearance).into_solid()),
                ..Default::default()
            });
        row.add_child(
            Container::new(detail.build().finish())
                .with_margin_left(styles::DETAIL_MARGIN)
                .finish(),
        );
    }
    if is_active_session {
        row.add_child(render_current_session_pill(appearance));
    }

    ConstrainedBox::new(Align::new(row.finish()).left().finish())
        .with_height(styles::NAVIGATION_PALETTE_ITEM_HEIGHT)
        .finish()
}

/// The last component of a working directory, so rows stay short.
fn folder_name(cwd: &str) -> String {
    let trimmed = cwd.trim_end_matches('/');
    trimmed
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(cwd)
        .to_string()
}

fn render_current_session_pill(appearance: &Appearance) -> Box<dyn Element> {
    appearance
        .ui_builder()
        .span("Current".to_string())
        .with_style(UiComponentStyles {
            font_family_id: Some(appearance.ui_font_family()),
            font_size: Some(appearance.monospace_font_size() * 0.85),
            font_color: Some(
                appearance
                    .theme()
                    .main_text_color(appearance.theme().background())
                    .into_solid(),
            ),
            ..Default::default()
        })
        .build()
        .with_padding_left(5.)
        .with_padding_right(5.)
        .with_margin_left(10.)
        .with_background_color(appearance.theme().background().into_solid())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
        .finish()
}

pub(super) struct CommandRenderInfo {
    pub hint_text: String,
}

impl CommandRenderInfo {
    pub fn from_context(command_context: CommandContext) -> CommandRenderInfo {
        let hint_text = match command_context {
            CommandContext::RunningCommand { .. } | CommandContext::RunningAIBlock { .. } => {
                "Running...".to_string()
            }
            CommandContext::LastRunCommand {
                mins_since_completion,
                ..
            } => match mins_since_completion {
                Some(mins) if mins >= 60 => "Completed over 1 hour ago".to_string(),
                Some(mins) if mins == 1 => format!("Completed {mins} minute ago"),
                Some(mins) => format!("Completed {mins} minutes ago"),
                None => "No timestamp found".to_string(),
            },
            CommandContext::LastRunAIBlock { .. } => "Completed".to_string(),
            CommandContext::None => "Empty Session".to_string(),
        };
        CommandRenderInfo { hint_text }
    }
}

mod styles {
    pub const NAVIGATION_PALETTE_ITEM_HEIGHT: f32 = 28.;
    pub const DETAIL_MARGIN: f32 = 10.;
}
