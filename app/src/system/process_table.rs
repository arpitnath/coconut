//! Process-tree data behind the process views: a sysinfo-backed table that is refreshed off the
//! UI thread and flattened into display rows rooted at this app.
use std::collections::HashMap;

use warpui::{AppContext, WindowId};

use crate::root_view::RootView;

pub use self::table::ProcessTable;

/// Column a process view sorts by. Children are sorted within their parent so the tree holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Memory,
    Cpu,
    Pid,
    Name,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessRow {
    pub pid: u32,
    /// Nesting below this app's own process, which is depth 0.
    pub depth: usize,
    pub name: String,
    /// "tab N · cwd" for a shell owned by a terminal pane in this window.
    pub label: Option<String>,
    pub rss_bytes: u64,
    /// Percent of one core.
    pub cpu: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub rows: Vec<ProcessRow>,
    pub total_rss_bytes: u64,
}

impl Snapshot {
    pub fn summary(&self) -> String {
        format!(
            "{} processes · {} resident",
            self.rows.len(),
            memory(self.total_rss_bytes)
        )
    }

    /// Fixed-width rendering for text surfaces; numbers lead so a narrow pane still shows them.
    pub fn plain_text(&self) -> String {
        let mut out = format!("{}\n\n", self.summary());
        out.push_str(&format!(
            "{:>9} {:>6} {:>7}  {}\n",
            "memory", "cpu", "pid", "process"
        ));
        for row in &self.rows {
            out.push_str(&format!(
                "{:>9} {:>5.1}% {:>7}  {}{}",
                memory(row.rss_bytes),
                row.cpu,
                row.pid,
                "  ".repeat(row.depth),
                row.name
            ));
            if let Some(label) = &row.label {
                out.push_str("  ");
                out.push_str(label);
            }
            out.push('\n');
        }
        out
    }
}

/// Shell pid → "tab N · cwd" for every terminal pane in this window.
///
/// Best effort: a view that is mid-update (for example the Workspace while it is opening a
/// process view) is skipped rather than read, since reading it would panic. The next refresh
/// fills the gap.
pub fn shell_labels(window_id: WindowId, ctx: &AppContext) -> HashMap<u32, String> {
    let mut labels = HashMap::new();
    let Some(root) = ctx.root_view::<RootView>(window_id) else {
        return labels;
    };
    let Some(workspace) = root
        .try_as_ref(ctx)
        .and_then(|root| root.workspace_view().cloned())
    else {
        return labels;
    };
    let Some(workspace) = workspace.try_as_ref(ctx) else {
        return labels;
    };
    for (tab_index, tab) in workspace.tabs.iter().enumerate() {
        let Some(pane_group) = tab.pane_group.try_as_ref(ctx) else {
            continue;
        };
        for terminal in pane_group.terminal_views(ctx) {
            let Some(terminal) = terminal.try_as_ref(ctx) else {
                continue;
            };
            // Keep the model lock short and never hold it across other calls.
            let pid = terminal
                .model
                .lock()
                .shell_process_info()
                .map(|info| info.pid);
            let Some(pid) = pid else {
                continue;
            };
            let cwd = terminal
                .pwd_as_local_or_remote(ctx)
                .map(|path| path.display_path())
                .unwrap_or_default();
            labels.insert(pid, format!("tab {} · {}", tab_index + 1, cwd));
        }
    }
    labels
}

pub fn memory(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let mb = bytes as f64 / MB;
    if mb >= 1024.0 {
        format!("{:.2} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

#[cfg(not(target_family = "wasm"))]
mod table {
    use std::cmp::Ordering;
    use std::collections::{BTreeMap, HashMap};

    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

    use super::{ProcessRow, Snapshot, SortKey};

    pub struct ProcessTable(System);

    impl ProcessTable {
        pub fn new() -> Self {
            Self(System::new())
        }

        pub fn refresh(&mut self) {
            // Warp skips CPU sampling across the whole table on Windows: each sample there is an
            // inter-processor interrupt and can trip the DPC watchdog (see
            // `SystemInfo::all_processes_refresh_kind`).
            #[cfg(windows)]
            let kind = ProcessRefreshKind::nothing().with_memory();
            #[cfg(not(windows))]
            let kind = ProcessRefreshKind::nothing().with_memory().with_cpu();

            self.0.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true, /* remove_dead_processes */
                kind,
            );
        }

        /// Flattens the tree rooted at this process, children sorted by `sort` within each parent.
        pub fn snapshot(&self, labels: &HashMap<u32, String>, sort: SortKey) -> Snapshot {
            let Ok(root) = sysinfo::get_current_pid() else {
                return Snapshot::default();
            };

            let mut children: BTreeMap<Pid, Vec<Pid>> = BTreeMap::new();
            for (pid, process) in self.0.processes() {
                if let Some(parent) = process.parent() {
                    children.entry(parent).or_default().push(*pid);
                }
            }
            for kids in children.values_mut() {
                kids.sort_by(|a, b| self.compare(*a, *b, sort));
            }

            let mut snapshot = Snapshot::default();
            self.walk(&children, root, 0, labels, &mut snapshot);
            snapshot
        }

        fn compare(&self, a: Pid, b: Pid, sort: SortKey) -> Ordering {
            let (Some(a), Some(b)) = (self.0.process(a), self.0.process(b)) else {
                return Ordering::Equal;
            };
            match sort {
                SortKey::Memory => b.memory().cmp(&a.memory()),
                SortKey::Cpu => b.cpu_usage().total_cmp(&a.cpu_usage()),
                SortKey::Pid => a.pid().cmp(&b.pid()),
                SortKey::Name => a.name().cmp(b.name()),
            }
        }

        fn walk(
            &self,
            children: &BTreeMap<Pid, Vec<Pid>>,
            pid: Pid,
            depth: usize,
            labels: &HashMap<u32, String>,
            snapshot: &mut Snapshot,
        ) {
            let Some(process) = self.0.process(pid) else {
                return;
            };
            snapshot.total_rss_bytes += process.memory();
            snapshot.rows.push(ProcessRow {
                pid: pid.as_u32(),
                depth,
                name: process.name().to_string_lossy().into_owned(),
                label: labels.get(&pid.as_u32()).cloned(),
                rss_bytes: process.memory(),
                cpu: process.cpu_usage(),
            });
            if let Some(kids) = children.get(&pid) {
                for kid in kids {
                    self.walk(children, *kid, depth + 1, labels, snapshot);
                }
            }
        }
    }
}

#[cfg(target_family = "wasm")]
mod table {
    use std::collections::HashMap;

    use super::{Snapshot, SortKey};

    pub struct ProcessTable;

    impl ProcessTable {
        pub fn new() -> Self {
            Self
        }

        pub fn refresh(&mut self) {}

        pub fn snapshot(&self, _labels: &HashMap<u32, String>, _sort: SortKey) -> Snapshot {
            Snapshot::default()
        }
    }
}

#[cfg(test)]
#[path = "process_table_tests.rs"]
mod tests;
