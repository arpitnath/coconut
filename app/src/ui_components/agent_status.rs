use warp_core::ui::theme::color::internal_colors;
use warpui::color::ColorU;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::theme::{AnsiColorIdentifier, WarpTheme};

use crate::ui_components::icons::Icon;

fn ansi_icon(
    icon: Icon,
    color: AnsiColorIdentifier,
    appearance: &Appearance,
) -> warpui::elements::Icon {
    warpui::elements::Icon::new(
        icon.into(),
        color.to_ansi_color(&appearance.theme().terminal_colors().normal),
    )
}

#[derive(Clone, Copy)]
pub enum StatusColorStyle {
    /// Foreground-blend colors (`ansi_fg`) used by the regular status badge.
    Standard,
    /// Background-blend colors (`ansi_bg`) used by the cloud overlay badge.
    Cloud,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ConversationStatus {
    /// Agent is running.
    InProgress,

    /// The last turn of the agent finished with success.
    Success,

    /// The last turn of the agent completed with error.
    Error,

    /// The last turn failed transiently and an automatic recovery (retry or resume)
    /// is pending. Non-terminal: returns to `InProgress` when the recovery request
    /// sends, or falls to `Error` if recovery is exhausted.
    TransientError,

    /// The last turn of the agent was cancelled by the user.
    Cancelled,

    /// The last turn of the agent resulted in an action whose execution is blocked by the user.
    Blocked { blocked_action: String },

    /// Agent yielded via wait_for_events and is listening for inbound
    /// input. Quiescent but not terminal.
    WaitingForEvents,
}

impl std::fmt::Display for ConversationStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConversationStatus::InProgress => write!(f, "In progress"),
            ConversationStatus::Success => write!(f, "Done"),
            ConversationStatus::Error => write!(f, "Error"),
            ConversationStatus::TransientError => write!(f, "Reconnecting"),
            ConversationStatus::Cancelled => write!(f, "Cancelled"),
            ConversationStatus::Blocked { .. } => write!(f, "Blocked"),
            ConversationStatus::WaitingForEvents => write!(f, "Waiting"),
        }
    }
}

impl ConversationStatus {
    pub fn render_icon(&self, appearance: &Appearance) -> warpui::elements::Icon {
        match self {
            ConversationStatus::InProgress => ansi_icon(Icon::Circle, AnsiColorIdentifier::Magenta, appearance),
            ConversationStatus::Success => ansi_icon(Icon::Check, AnsiColorIdentifier::Green, appearance),
            ConversationStatus::Blocked { .. } => ansi_icon(Icon::StopFilled, AnsiColorIdentifier::Yellow, appearance),
            ConversationStatus::Error => ansi_icon(Icon::Triangle, AnsiColorIdentifier::Red, appearance),
            // Recovery pending: keep the in-progress treatment rather than an error one.
            ConversationStatus::TransientError => ansi_icon(Icon::Circle, AnsiColorIdentifier::Magenta, appearance),
            ConversationStatus::Cancelled => warpui::elements::Icon::new(
                Icon::StopFilled.into(),
                internal_colors::neutral_5(appearance.theme()),
            ),
            ConversationStatus::WaitingForEvents => ansi_icon(Icon::Circle, AnsiColorIdentifier::Magenta, appearance),
        }
    }

    pub fn status_icon_and_color(
        &self,
        theme: &WarpTheme,
        color_style: StatusColorStyle,
    ) -> (Icon, ColorU) {
        match self {
            ConversationStatus::InProgress => (
                Icon::ClockLoader,
                match color_style {
                    StatusColorStyle::Standard => theme.ansi_fg_magenta(),
                    StatusColorStyle::Cloud => theme.ansi_bg_magenta(),
                },
            ),
            ConversationStatus::Success => (
                Icon::Check,
                match color_style {
                    StatusColorStyle::Standard => theme.ansi_fg_green(),
                    StatusColorStyle::Cloud => theme.ansi_bg_green(),
                },
            ),
            ConversationStatus::Error => (
                Icon::Triangle,
                match color_style {
                    StatusColorStyle::Standard => theme.ansi_fg_red(),
                    StatusColorStyle::Cloud => theme.ansi_bg_red(),
                },
            ),
            ConversationStatus::TransientError => (
                Icon::ClockLoader,
                match color_style {
                    StatusColorStyle::Standard => theme.ansi_fg_yellow(),
                    StatusColorStyle::Cloud => theme.ansi_bg_yellow(),
                },
            ),
            ConversationStatus::Cancelled => (Icon::StopFilled, internal_colors::neutral_5(theme)),
            ConversationStatus::Blocked { .. } => (
                Icon::StopFilled,
                match color_style {
                    StatusColorStyle::Standard => theme.ansi_fg_yellow(),
                    StatusColorStyle::Cloud => theme.ansi_bg_yellow(),
                },
            ),
            ConversationStatus::WaitingForEvents => (
                Icon::ClockLoader,
                match color_style {
                    StatusColorStyle::Standard => theme.ansi_fg_magenta(),
                    StatusColorStyle::Cloud => theme.ansi_bg_magenta(),
                },
            ),
        }
    }

    pub fn is_in_progress(&self) -> bool {
        matches!(self, ConversationStatus::InProgress)
    }

    /// True while a transient failure is being automatically recovered.
    pub fn is_transient_error(&self) -> bool {
        matches!(self, ConversationStatus::TransientError)
    }

    pub fn is_blocked(&self) -> bool {
        matches!(self, ConversationStatus::Blocked { .. })
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(self, ConversationStatus::Cancelled)
    }

    /// True iff the run is finished and cannot resume on its own.
    pub fn is_done(&self) -> bool {
        matches!(
            self,
            ConversationStatus::Success | ConversationStatus::Error | ConversationStatus::Cancelled
        )
    }

    /// True iff the agent has yielded via `wait_for_events` and is listening
    /// for inbound input.
    pub fn is_waiting_for_events(&self) -> bool {
        matches!(self, ConversationStatus::WaitingForEvents)
    }

    pub fn is_error(&self) -> bool {
        matches!(self, ConversationStatus::Error)
    }
}
