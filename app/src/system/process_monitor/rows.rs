//! Per-process metrics and the grouped rows the table shows.
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use super::columns::{ColumnId, SortState};
use super::format::{format_bytes, format_cpu_time, format_duration, format_rate};
use super::network::HAS_PER_PROCESS_NETWORK;
use super::ports::ListeningPort;

const APP_NAME: &str = "Coconut";
const TERMINAL_SERVER_NAME: &str = "Terminal Server";
const INTERPRETERS: &[&str] = &["node", "bun", "deno", "ruby", "java", "php"];

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ProcessMetrics {
    /// Percent of one core.
    pub cpu: f32,
    pub cpu_time_ms: u64,
    pub run_time_secs: u64,
    /// Zero when the platform does not report it.
    pub threads: u32,
    /// Physical footprint where available, otherwise resident memory.
    pub memory_bytes: u64,
    pub real_memory_bytes: u64,
    pub virtual_memory_bytes: u64,
    pub read_rate: u64,
    pub write_rate: u64,
    pub bytes_read: u64,
    pub bytes_written: u64,
    pub receive_rate: u64,
    pub send_rate: u64,
    pub bytes_received: u64,
    pub bytes_sent: u64,
}

impl ProcessMetrics {
    fn add(&mut self, other: &Self) {
        self.cpu += other.cpu;
        self.cpu_time_ms += other.cpu_time_ms;
        // A group has been running as long as its oldest process.
        self.run_time_secs = self.run_time_secs.max(other.run_time_secs);
        self.threads += other.threads;
        self.memory_bytes += other.memory_bytes;
        self.real_memory_bytes += other.real_memory_bytes;
        self.virtual_memory_bytes += other.virtual_memory_bytes;
        self.read_rate += other.read_rate;
        self.write_rate += other.write_rate;
        self.bytes_read += other.bytes_read;
        self.bytes_written += other.bytes_written;
        self.receive_rate += other.receive_rate;
        self.send_rate += other.send_rate;
        self.bytes_received += other.bytes_received;
        self.bytes_sent += other.bytes_sent;
    }

    fn compare(&self, other: &Self, column: ColumnId) -> Ordering {
        match column {
            ColumnId::Cpu => self.cpu.total_cmp(&other.cpu),
            ColumnId::CpuTime => self.cpu_time_ms.cmp(&other.cpu_time_ms),
            ColumnId::RunTime => self.run_time_secs.cmp(&other.run_time_secs),
            ColumnId::Threads => self.threads.cmp(&other.threads),
            ColumnId::Memory => self.memory_bytes.cmp(&other.memory_bytes),
            ColumnId::RealMemory => self.real_memory_bytes.cmp(&other.real_memory_bytes),
            ColumnId::VirtualMemory => self.virtual_memory_bytes.cmp(&other.virtual_memory_bytes),
            ColumnId::ReadRate => self.read_rate.cmp(&other.read_rate),
            ColumnId::WriteRate => self.write_rate.cmp(&other.write_rate),
            ColumnId::BytesRead => self.bytes_read.cmp(&other.bytes_read),
            ColumnId::BytesWritten => self.bytes_written.cmp(&other.bytes_written),
            ColumnId::ReceiveRate => self.receive_rate.cmp(&other.receive_rate),
            ColumnId::SendRate => self.send_rate.cmp(&other.send_rate),
            ColumnId::BytesReceived => self.bytes_received.cmp(&other.bytes_received),
            ColumnId::BytesSent => self.bytes_sent.cmp(&other.bytes_sent),
            ColumnId::ProcessName | ColumnId::Pid => Ordering::Equal,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessEntry {
    pub pid: u32,
    pub parent: Option<u32>,
    pub name: String,
    /// A terminal tab, or the script an interpreter is running.
    pub subtitle: Option<String>,
    /// Sorted, with no repeats.
    pub ports: Vec<ListeningPort>,
    pub metrics: ProcessMetrics,
}

impl ProcessEntry {
    /// The app and its terminal server are protected: stopping either ends every terminal.
    pub fn can_be_stopped(&self) -> bool {
        self.parent.is_some() && self.name != TERMINAL_SERVER_NAME
    }
}

/// A table row. A collapsed group shows the totals of everything inside it.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorRow {
    pub pid: u32,
    pub depth: usize,
    pub name: String,
    pub subtitle: Option<String>,
    /// Listening port numbers, sorted, with no repeats.
    pub ports: Vec<u16>,
    pub metrics: ProcessMetrics,
    pub has_children: bool,
    pub is_collapsed: bool,
    pub hidden_count: usize,
}

impl MonitorRow {
    pub fn cell(&self, column: ColumnId) -> String {
        let metrics = &self.metrics;
        let network_bytes = |bytes| {
            if HAS_PER_PROCESS_NETWORK {
                format_bytes(bytes)
            } else {
                UNAVAILABLE.to_string()
            }
        };
        let network_rate = |rate| {
            if HAS_PER_PROCESS_NETWORK {
                format_rate(rate)
            } else {
                UNAVAILABLE.to_string()
            }
        };
        match column {
            ColumnId::ProcessName => self.name.clone(),
            ColumnId::Cpu => format!("{:.1}", metrics.cpu),
            ColumnId::CpuTime => format_cpu_time(metrics.cpu_time_ms),
            ColumnId::RunTime => format_duration(metrics.run_time_secs),
            ColumnId::Threads if metrics.threads == 0 => UNAVAILABLE.to_string(),
            ColumnId::Threads => metrics.threads.to_string(),
            ColumnId::Pid => self.pid.to_string(),
            ColumnId::Memory => format_bytes(metrics.memory_bytes),
            ColumnId::RealMemory => format_bytes(metrics.real_memory_bytes),
            ColumnId::VirtualMemory => format_bytes(metrics.virtual_memory_bytes),
            ColumnId::ReadRate => format_rate(metrics.read_rate),
            ColumnId::WriteRate => format_rate(metrics.write_rate),
            ColumnId::BytesRead => format_bytes(metrics.bytes_read),
            ColumnId::BytesWritten => format_bytes(metrics.bytes_written),
            ColumnId::ReceiveRate => network_rate(metrics.receive_rate),
            ColumnId::SendRate => network_rate(metrics.send_rate),
            ColumnId::BytesReceived => network_bytes(metrics.bytes_received),
            ColumnId::BytesSent => network_bytes(metrics.bytes_sent),
        }
    }
}

const UNAVAILABLE: &str = "—";

/// Flattens the process tree into rows. Siblings are sorted, so parents stay above children.
pub fn build_rows(
    entries: &[ProcessEntry],
    collapsed: &HashSet<u32>,
    sort: SortState,
) -> Vec<MonitorRow> {
    let pids: HashSet<u32> = entries.iter().map(|entry| entry.pid).collect();
    let mut children: HashMap<u32, Vec<&ProcessEntry>> = HashMap::new();
    let mut roots = Vec::new();
    for entry in entries {
        match entry.parent.filter(|parent| pids.contains(parent)) {
            Some(parent) => children.entry(parent).or_default().push(entry),
            None => roots.push(entry),
        }
    }

    let tree = Tree {
        children,
        collapsed,
        sort,
    };
    let mut rows = Vec::with_capacity(entries.len());
    tree.append_siblings(roots, 0, &mut rows);
    rows
}

struct Tree<'a> {
    children: HashMap<u32, Vec<&'a ProcessEntry>>,
    collapsed: &'a HashSet<u32>,
    sort: SortState,
}

impl<'a> Tree<'a> {
    fn subtree(&self, entry: &ProcessEntry) -> (ProcessMetrics, usize) {
        let mut metrics = entry.metrics;
        let mut count = 0;
        if let Some(children) = self.children.get(&entry.pid) {
            for child in children {
                let (child_metrics, child_count) = self.subtree(child);
                metrics.add(&child_metrics);
                count += child_count + 1;
            }
        }
        (metrics, count)
    }

    fn collect_ports(&self, entry: &ProcessEntry, ports: &mut Vec<u16>) {
        ports.extend(entry.ports.iter().map(|listening| listening.port));
        for child in self.children.get(&entry.pid).into_iter().flatten() {
            self.collect_ports(child, ports);
        }
    }

    fn displayed_metrics(&self, entry: &ProcessEntry) -> ProcessMetrics {
        if self.collapsed.contains(&entry.pid) {
            self.subtree(entry).0
        } else {
            entry.metrics
        }
    }

    fn compare(&self, a: &ProcessEntry, b: &ProcessEntry) -> Ordering {
        let ordering = match self.sort.column {
            ColumnId::ProcessName => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            ColumnId::Pid => a.pid.cmp(&b.pid),
            column => self
                .displayed_metrics(a)
                .compare(&self.displayed_metrics(b), column),
        };
        let ordering = if self.sort.descending {
            ordering.reverse()
        } else {
            ordering
        };
        // Keeps equal rows from swapping places between refreshes.
        ordering.then(a.pid.cmp(&b.pid))
    }

    fn append_siblings(
        &self,
        mut siblings: Vec<&'a ProcessEntry>,
        depth: usize,
        rows: &mut Vec<MonitorRow>,
    ) {
        siblings.sort_by(|a, b| self.compare(a, b));
        for entry in siblings {
            let children = self.children.get(&entry.pid);
            let has_children = children.is_some();
            let is_collapsed = has_children && self.collapsed.contains(&entry.pid);
            let (metrics, hidden_count) = if is_collapsed {
                self.subtree(entry)
            } else {
                (entry.metrics, 0)
            };
            let mut ports = Vec::new();
            if is_collapsed {
                self.collect_ports(entry, &mut ports);
            } else {
                ports.extend(entry.ports.iter().map(|listening| listening.port));
            }
            ports.sort_unstable();
            ports.dedup();
            rows.push(MonitorRow {
                pid: entry.pid,
                depth,
                name: entry.name.clone(),
                subtitle: entry.subtitle.clone(),
                ports,
                metrics,
                has_children,
                is_collapsed,
                hidden_count,
            });
            if !is_collapsed && let Some(children) = children {
                self.append_siblings(children.clone(), depth + 1, rows);
            }
        }
    }
}

pub fn total_metrics(entries: &[ProcessEntry]) -> ProcessMetrics {
    let mut total = ProcessMetrics::default();
    for entry in entries {
        total.add(&entry.metrics);
    }
    total
}

/// The row an arrow key moves the selection to.
pub fn adjacent_pid(rows: &[MonitorRow], selected: Option<u32>, forward: bool) -> Option<u32> {
    let current = selected.and_then(|pid| rows.iter().position(|row| row.pid == pid));
    let next = match (current, forward) {
        (None, true) => 0,
        (None, false) => rows.len().checked_sub(1)?,
        (Some(index), true) => (index + 1).min(rows.len().checked_sub(1)?),
        (Some(index), false) => index.saturating_sub(1),
    };
    rows.get(next).map(|row| row.pid)
}

/// The name and subtitle to show. Interpreters are identified by their script.
pub fn describe_process(name: &str, command: &[String], is_app: bool) -> (String, Option<String>) {
    if is_app {
        return (APP_NAME.to_string(), None);
    }
    if command.iter().any(|arg| arg == "terminal-server") {
        return (TERMINAL_SERVER_NAME.to_string(), None);
    }
    let is_interpreter =
        INTERPRETERS.contains(&name) || name.starts_with("python") || name.starts_with("Python");
    let subtitle = is_interpreter
        .then(|| {
            command
                .iter()
                .skip(1)
                .find(|arg| !arg.starts_with('-'))
                .and_then(|script| script.rsplit('/').next())
                .map(str::to_string)
        })
        .flatten();
    (name.to_string(), subtitle)
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
