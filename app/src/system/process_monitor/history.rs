//! Rolling system and Coconut usage for the charts.
use std::collections::VecDeque;

use super::rows::ProcessMetrics;

/// Two minutes of one-second samples.
pub const HISTORY_CAPACITY: usize = 120;

/// Keeps a quiet rate chart flat instead of magnifying a few bytes.
const MIN_RATE_CHART_SCALE: f64 = 64. * 1024.;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SystemTotals {
    /// Percent of the whole machine.
    pub cpu_percent: f32,
    pub logical_cores: usize,
    pub total_memory: u64,
    pub used_memory: u64,
    pub total_swap: u64,
    pub used_swap: u64,
    pub disk_read_rate: u64,
    pub disk_write_rate: u64,
    pub network_receive_rate: u64,
    pub network_send_rate: u64,
    pub process_count: usize,
}

impl SystemTotals {
    /// Coconut's share of the whole machine.
    pub fn app_cpu_percent(&self, app: &ProcessMetrics) -> f32 {
        (app.cpu / self.logical_cores.max(1) as f32).min(self.cpu_percent.max(0.))
    }
}

/// One chart bar, as fractions of the chart's height.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ChartPoint {
    pub app: f32,
    pub other: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChartScale {
    Fixed(f64),
    /// Scales to the busiest sample on screen.
    Auto,
}

#[derive(Debug, Clone, Default)]
pub struct ResourceHistory {
    samples: VecDeque<(f64, f64)>,
}

impl ResourceHistory {
    pub fn push(&mut self, app: f64, total: f64) {
        if self.samples.len() == HISTORY_CAPACITY {
            self.samples.pop_front();
        }
        let total = total.max(app);
        self.samples.push_back((app, total));
    }

    pub fn points(&self, scale: ChartScale) -> Vec<ChartPoint> {
        let scale = match scale {
            ChartScale::Fixed(value) => value,
            ChartScale::Auto => self
                .samples
                .iter()
                .map(|(_, total)| *total)
                .fold(MIN_RATE_CHART_SCALE, f64::max),
        };
        if scale <= 0. {
            return vec![ChartPoint::default(); self.samples.len()];
        }
        self.samples
            .iter()
            .map(|(app, total)| {
                let app_fraction = (app / scale).clamp(0., 1.);
                let total_fraction = (total / scale).clamp(0., 1.);
                ChartPoint {
                    app: app_fraction as f32,
                    other: (total_fraction - app_fraction) as f32,
                }
            })
            .collect()
    }
}

#[derive(Debug, Clone, Default)]
pub struct MonitorHistory {
    pub cpu: ResourceHistory,
    pub memory: ResourceHistory,
    pub disk: ResourceHistory,
    pub network: ResourceHistory,
}

impl MonitorHistory {
    /// Each chart slot is one second, so a sample fills every second it covers.
    pub fn record(&mut self, app: &ProcessMetrics, system: &SystemTotals, seconds: usize) {
        for _ in 0..seconds {
            self.cpu.push(
                f64::from(system.app_cpu_percent(app)),
                f64::from(system.cpu_percent),
            );
            self.memory
                .push(app.memory_bytes as f64, system.used_memory as f64);
            self.disk.push(
                (app.read_rate + app.write_rate) as f64,
                (system.disk_read_rate + system.disk_write_rate) as f64,
            );
            self.network.push(
                (app.receive_rate + app.send_rate) as f64,
                (system.network_receive_rate + system.network_send_rate) as f64,
            );
        }
    }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
