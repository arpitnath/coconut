//! Display text for monitor values.

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.;
    const MB: f64 = KB * 1024.;
    const GB: f64 = MB * 1024.;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.2} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{bytes} bytes")
    }
}

pub fn format_rate(bytes_per_second: u64) -> String {
    format!("{}/s", format_bytes(bytes_per_second))
}

/// Like [`format_duration`], but a process that has used any CPU never reads as `0s`.
pub fn format_cpu_time(milliseconds: u64) -> String {
    if (1..1000).contains(&milliseconds) {
        return "<1s".to_string();
    }
    format_duration(milliseconds / 1000)
}

/// `1y 2mo 3d 4h 5m 6s`, starting from the largest unit that isn't zero. A year is 365 days and a
/// month 30 days.
pub fn format_duration(seconds: u64) -> String {
    const DAY: u64 = 86_400;
    const MONTH: u64 = 30 * DAY;
    const YEAR: u64 = 365 * DAY;
    let parts = [
        (seconds / YEAR, "y"),
        (seconds % YEAR / MONTH, "mo"),
        (seconds % YEAR % MONTH / DAY, "d"),
        (seconds / 3600 % 24, "h"),
        (seconds / 60 % 60, "m"),
        (seconds % 60, "s"),
    ];
    let first = parts
        .iter()
        .position(|(value, _)| *value > 0)
        .unwrap_or(parts.len() - 1);
    parts[first..]
        .iter()
        .map(|(value, unit)| format!("{value}{unit}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod tests;
