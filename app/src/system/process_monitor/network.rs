//! Per-process network traffic, which only macOS exposes, through `nettop`.
use std::collections::HashMap;

pub const HAS_PER_PROCESS_NETWORK: bool = cfg!(target_os = "macos");

const NETTOP_NAME: &str = "nettop";

/// True for the `nettop` the app runs for its Network tab. One started in a terminal sits under a
/// shell, so it stays visible.
pub fn is_own_nettop(name: &str, is_app_child: bool) -> bool {
    is_app_child && name == NETTOP_NAME
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetworkTotals {
    pub received: u64,
    pub sent: u64,
}

pub type NetworkSnapshot = HashMap<u32, NetworkTotals>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetworkUsage {
    pub totals: NetworkTotals,
    pub receive_rate: u64,
    pub send_rate: u64,
}

/// Parses rows like `Some Name.123,10,20,`. Only the last sample in the output counts.
pub fn parse_nettop(output: &str) -> NetworkSnapshot {
    let last_sample = output.rsplit(",bytes_in,bytes_out,").next().unwrap_or("");
    last_sample
        .lines()
        .filter_map(|line| {
            let mut fields = line.trim_end_matches(',').rsplitn(3, ',');
            let sent = fields.next()?.parse().ok()?;
            let received = fields.next()?.parse().ok()?;
            let pid = fields.next()?.rsplit('.').next()?.parse().ok()?;
            Some((pid, NetworkTotals { received, sent }))
        })
        .collect()
}

/// Turns two samples into rates. Totals drop when connections close, which counts as no traffic.
pub fn network_usage(
    previous: &NetworkSnapshot,
    current: &NetworkSnapshot,
    elapsed_secs: f64,
) -> HashMap<u32, NetworkUsage> {
    current
        .iter()
        .map(|(pid, totals)| {
            let before = previous.get(pid).copied().unwrap_or(*totals);
            let rate = |now: u64, then: u64| {
                if elapsed_secs > 0. {
                    (now.saturating_sub(then) as f64 / elapsed_secs) as u64
                } else {
                    0
                }
            };
            let usage = NetworkUsage {
                totals: *totals,
                receive_rate: rate(totals.received, before.received),
                send_rate: rate(totals.sent, before.sent),
            };
            (*pid, usage)
        })
        .collect()
}

/// Runs `nettop` once. It takes a few seconds and buffers when piped, so it can't be streamed.
#[cfg(target_os = "macos")]
pub async fn sample_network() -> Option<NetworkSnapshot> {
    let output = command::r#async::Command::new("/usr/bin/nettop")
        .args(["-P", "-x", "-L", "1", "-J", "bytes_in,bytes_out"])
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    output
        .status
        .success()
        .then(|| parse_nettop(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(not(target_os = "macos"))]
pub async fn sample_network() -> Option<NetworkSnapshot> {
    None
}

#[cfg(test)]
#[path = "network_tests.rs"]
mod tests;
