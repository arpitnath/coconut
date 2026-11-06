//! The web build has no processes to measure.
use super::sample::MonitorSample;

pub struct ProcessSampler;

impl ProcessSampler {
    pub fn new() -> Self {
        Self
    }

    pub fn sample(&mut self, _inspected: Option<u32>) -> MonitorSample {
        MonitorSample::default()
    }
}
