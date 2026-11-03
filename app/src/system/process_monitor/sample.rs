//! What one measurement returns.
use super::history::SystemTotals;
use super::rows::ProcessEntry;

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadSample {
    pub name: Option<String>,
    /// Percent of one core.
    pub cpu: f32,
    pub state: String,
}

/// Extra information for the selected process.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessDetails {
    pub pid: u32,
    pub status: String,
    pub path: Option<String>,
    pub working_directory: Option<String>,
    pub command: Option<String>,
    pub run_time_secs: u64,
    pub threads: Vec<ThreadSample>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MonitorSample {
    pub entries: Vec<ProcessEntry>,
    pub system: SystemTotals,
    pub details: Option<ProcessDetails>,
}
