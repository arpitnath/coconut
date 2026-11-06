cfg_if::cfg_if! {
    if #[cfg(not(target_family = "wasm"))] {
        mod info;
        mod memory_footprint;
        pub use info::SystemInfo;
    }
}

pub mod agents_panel_view;
pub mod network_log;
pub mod network_log_pane_manager;
pub mod network_log_view;
pub mod process_monitor;
pub mod process_panel_manager;
pub mod process_panel_view;
pub mod process_table;

use warpui::{Entity, ModelContext, SingletonEntity};

#[derive(Clone, Copy, Default, PartialEq)]
pub struct SystemStats;

impl SystemStats {
    pub fn new() -> Self {
        Default::default()
    }

    pub fn dispatch_cpu_was_awakened(&mut self, ctx: &mut ModelContext<Self>) {
        ctx.emit(SystemStatsEvent::CpuWasAwakened);
    }

    pub fn dispatch_cpu_will_sleep(&mut self, ctx: &mut ModelContext<Self>) {
        ctx.emit(SystemStatsEvent::CpuWillSleep);
    }
}

pub enum SystemStatsEvent {
    CpuWasAwakened,
    CpuWillSleep,
}

impl Entity for SystemStats {
    type Event = SystemStatsEvent;
}

impl SingletonEntity for SystemStats {}
