//! Measures this app's processes and the machine around it. Walks every process, so it must run
//! off the UI thread.
use std::collections::{HashMap, HashSet};

use instant::Instant;
use sysinfo::{Networks, Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use super::history::SystemTotals;
use super::network::is_own_nettop;
use super::ports::ListeningPort;
use super::rows::{ProcessEntry, ProcessMetrics, describe_process};
use super::sample::{MonitorSample, ProcessDetails, ThreadSample};

pub struct ProcessSampler {
    system: System,
    networks: Networks,
    last_sample: Option<Instant>,
    /// sysinfo reports a new process's lifetime disk traffic, so rates start at its second sample.
    known_pids: HashSet<Pid>,
}

impl ProcessSampler {
    pub fn new() -> Self {
        Self {
            system: System::new(),
            networks: Networks::new_with_refreshed_list(),
            last_sample: None,
            known_pids: HashSet::new(),
        }
    }

    /// Also collects details for the `inspected` process.
    pub fn sample(&mut self, inspected: Option<u32>) -> MonitorSample {
        let elapsed_secs = self
            .last_sample
            .map_or(1., |at| at.elapsed().as_secs_f64().max(0.001));
        self.last_sample = Some(Instant::now());

        self.refresh();
        let Ok(app_pid) = sysinfo::get_current_pid() else {
            return MonitorSample::default();
        };
        let tree = self.process_tree(app_pid);
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&tree),
            false, /* remove_dead_processes */
            ProcessRefreshKind::nothing().with_cmd(UpdateKind::OnlyIfNotSet),
        );

        let entries = tree
            .iter()
            .filter_map(|pid| self.entry(*pid, app_pid, elapsed_secs))
            .collect();
        let system = self.system_totals(elapsed_secs);
        let details = inspected.and_then(|pid| self.details(Pid::from_u32(pid)));
        self.known_pids = self.system.processes().keys().copied().collect();

        MonitorSample {
            entries,
            system,
            details,
        }
    }

    fn refresh(&mut self) {
        // CPU sampling every process on Windows can trip the DPC watchdog. See
        // `SystemInfo::all_processes_refresh_kind`.
        #[cfg(windows)]
        let kind = ProcessRefreshKind::nothing()
            .with_memory()
            .with_disk_usage();
        #[cfg(not(windows))]
        let kind = ProcessRefreshKind::nothing()
            .with_memory()
            .with_cpu()
            .with_disk_usage();

        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true, /* remove_dead_processes */
            kind,
        );
        self.networks
            .refresh(true /* remove_not_listed_interfaces */);
    }

    /// This app and its descendants, parents first. Linux lists threads as processes; skip them.
    fn process_tree(&self, root: Pid) -> Vec<Pid> {
        let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
        for (pid, process) in self.system.processes() {
            if process.thread_kind().is_none()
                && let Some(parent) = process.parent()
            {
                children.entry(parent).or_default().push(*pid);
            }
        }

        let mut tree = vec![root];
        let mut next = 0;
        while let Some(pid) = tree.get(next).copied() {
            next += 1;
            if let Some(kids) = children.remove(&pid) {
                tree.extend(kids);
            }
        }
        tree
    }

    fn disk_rates(&self, pid: Pid, process: &Process, elapsed_secs: f64) -> (u64, u64) {
        if !self.known_pids.contains(&pid) {
            return (0, 0);
        }
        let usage = process.disk_usage();
        (
            (usage.read_bytes as f64 / elapsed_secs) as u64,
            (usage.written_bytes as f64 / elapsed_secs) as u64,
        )
    }

    fn entry(&self, pid: Pid, app_pid: Pid, elapsed_secs: f64) -> Option<ProcessEntry> {
        let process = self.system.process(pid)?;
        let name = process.name().to_string_lossy();
        if is_own_nettop(&name, process.parent() == Some(app_pid)) {
            return None;
        }
        let command: Vec<String> = process
            .cmd()
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let (name, subtitle) = describe_process(&name, &command, pid == app_pid);

        let (read_rate, write_rate) = self.disk_rates(pid, process, elapsed_secs);
        let disk = process.disk_usage();
        let stats = task_stats(pid, process);
        Some(ProcessEntry {
            pid: pid.as_u32(),
            parent: (pid != app_pid)
                .then(|| process.parent().map(Pid::as_u32))
                .flatten(),
            name,
            subtitle,
            ports: listening_ports(pid),
            metrics: ProcessMetrics {
                cpu: process.cpu_usage(),
                cpu_time_ms: process.accumulated_cpu_time(),
                run_time_secs: process.run_time(),
                threads: stats.threads,
                memory_bytes: stats.footprint_bytes.unwrap_or(process.memory()),
                real_memory_bytes: process.memory(),
                virtual_memory_bytes: process.virtual_memory(),
                read_rate,
                write_rate,
                bytes_read: disk.total_read_bytes,
                bytes_written: disk.total_written_bytes,
                ..ProcessMetrics::default()
            },
        })
    }

    fn system_totals(&self, elapsed_secs: f64) -> SystemTotals {
        let mut totals = SystemTotals {
            cpu_percent: self.system.global_cpu_usage(),
            logical_cores: self.system.cpus().len().max(1),
            total_memory: self.system.total_memory(),
            used_memory: self.system.used_memory(),
            total_swap: self.system.total_swap(),
            used_swap: self.system.used_swap(),
            ..SystemTotals::default()
        };
        for (pid, process) in self.system.processes() {
            if process.thread_kind().is_some() {
                continue;
            }
            totals.process_count += 1;
            let (read_rate, write_rate) = self.disk_rates(*pid, process, elapsed_secs);
            totals.disk_read_rate += read_rate;
            totals.disk_write_rate += write_rate;
        }
        for network in self.networks.list().values() {
            totals.network_receive_rate += (network.received() as f64 / elapsed_secs) as u64;
            totals.network_send_rate += (network.transmitted() as f64 / elapsed_secs) as u64;
        }
        totals
    }

    fn details(&mut self, pid: Pid) -> Option<ProcessDetails> {
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            false, /* remove_dead_processes */
            ProcessRefreshKind::nothing()
                .with_cmd(UpdateKind::OnlyIfNotSet)
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_cwd(UpdateKind::Always),
        );
        let process = self.system.process(pid)?;
        let command = process
            .cmd()
            .iter()
            .map(|arg| arg.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        Some(ProcessDetails {
            pid: pid.as_u32(),
            status: process.status().to_string(),
            path: process.exe().map(|path| path.display().to_string()),
            working_directory: process.cwd().map(|path| path.display().to_string()),
            command: (!command.is_empty()).then_some(command),
            run_time_secs: process.run_time(),
            threads: self.threads(pid, process),
        })
    }

    #[cfg(target_os = "macos")]
    fn threads(&self, pid: Pid, _process: &Process) -> Vec<ThreadSample> {
        super::sampler_macos::threads(pid.as_u32())
    }

    #[cfg(not(target_os = "macos"))]
    fn threads(&self, _pid: Pid, process: &Process) -> Vec<ThreadSample> {
        let mut threads: Vec<_> = process
            .tasks()
            .into_iter()
            .flatten()
            .filter_map(|task| {
                let thread = self.system.process(*task)?;
                Some(ThreadSample {
                    name: Some(thread.name().to_string_lossy().into_owned()),
                    cpu: thread.cpu_usage(),
                    state: thread.status().to_string(),
                })
            })
            .collect();
        threads.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        threads
    }
}

pub(super) struct TaskStats {
    pub(super) threads: u32,
    pub(super) footprint_bytes: Option<u64>,
}

#[cfg(target_os = "macos")]
fn task_stats(pid: Pid, _process: &Process) -> TaskStats {
    super::sampler_macos::task_stats(pid.as_u32())
}

#[cfg(not(target_os = "macos"))]
fn task_stats(_pid: Pid, process: &Process) -> TaskStats {
    TaskStats {
        threads: process.tasks().map_or(0, |tasks| tasks.len() as u32),
        footprint_bytes: None,
    }
}

#[cfg(target_os = "macos")]
fn listening_ports(pid: Pid) -> Vec<ListeningPort> {
    super::ports_macos::listening_ports(pid.as_u32())
}

#[cfg(not(target_os = "macos"))]
fn listening_ports(_pid: Pid) -> Vec<ListeningPort> {
    Vec::new()
}

#[cfg(test)]
#[path = "sampler_tests.rs"]
mod tests;
