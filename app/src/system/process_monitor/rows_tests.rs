use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};

use super::{
    ProcessEntry, ProcessMetrics, adjacent_pid, build_rows, describe_process, total_metrics,
};
use crate::system::process_monitor::columns::{ColumnId, MonitorTab, SortState};
use crate::system::process_monitor::ports::ListeningPort;

const MB: u64 = 1024 * 1024;

fn entry(pid: u32, parent: Option<u32>, name: &str, cpu: f32, memory_mb: u64) -> ProcessEntry {
    ProcessEntry {
        pid,
        parent,
        name: name.to_string(),
        subtitle: None,
        ports: Vec::new(),
        metrics: ProcessMetrics {
            cpu,
            memory_bytes: memory_mb * MB,
            threads: 2,
            ..ProcessMetrics::default()
        },
    }
}

/// app(1) -> server(2) -> { zsh(3), node(4) }, plus helper(5) under the app.
fn tree() -> Vec<ProcessEntry> {
    vec![
        entry(1, None, "Coconut", 10., 400),
        entry(2, Some(1), "Terminal Server", 1., 40),
        entry(3, Some(2), "zsh", 5., 8),
        entry(4, Some(2), "node", 30., 200),
        entry(5, Some(1), "helper", 2., 90),
    ]
}

fn pids(entries: &[ProcessEntry], collapsed: &HashSet<u32>, sort: SortState) -> Vec<u32> {
    build_rows(entries, collapsed, sort)
        .iter()
        .map(|row| row.pid)
        .collect()
}

#[test]
fn children_stay_under_their_parent_when_sorted() {
    let sort = SortState::new(ColumnId::Cpu);
    assert_eq!(pids(&tree(), &HashSet::new(), sort), vec![1, 5, 2, 4, 3]);

    let rows = build_rows(&tree(), &HashSet::new(), sort);
    let depths: Vec<_> = rows.iter().map(|row| row.depth).collect();
    assert_eq!(depths, vec![0, 1, 1, 2, 2]);
    assert!(rows[0].has_children);
    assert!(!rows[1].has_children);
}

#[test]
fn clicking_a_column_flips_direction_and_a_new_column_uses_its_natural_order() {
    let cpu = SortState::new(ColumnId::Cpu);
    assert!(cpu.descending);
    assert!(!cpu.clicked(ColumnId::Cpu).descending);

    let name = cpu.clicked(ColumnId::ProcessName);
    assert_eq!(name.column, ColumnId::ProcessName);
    assert!(!name.descending);

    let ascending = SortState {
        column: ColumnId::Cpu,
        descending: false,
    };
    assert_eq!(
        pids(&tree(), &HashSet::new(), ascending),
        vec![1, 2, 3, 4, 5]
    );
}

#[test]
fn name_sorting_ignores_case() {
    let entries = vec![
        entry(1, None, "root", 0., 0),
        entry(2, Some(1), "beta", 0., 0),
        entry(3, Some(1), "Alpha", 0., 0),
    ];
    let sort = SortState::new(ColumnId::ProcessName);
    assert_eq!(pids(&entries, &HashSet::new(), sort), vec![1, 3, 2]);
}

#[test]
fn equal_values_keep_a_stable_order() {
    let entries = vec![
        entry(1, None, "root", 0., 0),
        entry(9, Some(1), "b", 1., 0),
        entry(3, Some(1), "a", 1., 0),
    ];
    let sort = SortState::new(ColumnId::Cpu);
    assert_eq!(pids(&entries, &HashSet::new(), sort), vec![1, 3, 9]);
}

#[test]
fn a_collapsed_group_hides_children_and_shows_their_totals() {
    let collapsed = HashSet::from([2]);
    let rows = build_rows(&tree(), &collapsed, SortState::new(ColumnId::Memory));

    let group = rows.iter().find(|row| row.pid == 2).unwrap();
    assert!(group.is_collapsed);
    assert_eq!(group.hidden_count, 2);
    assert_eq!(group.metrics.cpu, 36.);
    assert_eq!(group.metrics.memory_bytes, 248 * MB);
    assert_eq!(group.metrics.threads, 6);
    assert!(rows.iter().all(|row| row.pid != 3 && row.pid != 4));
}

#[test]
fn a_collapsed_group_has_run_as_long_as_its_oldest_process() {
    let mut entries = tree();
    for (entry, run_time_secs) in entries.iter_mut().zip([500, 400, 900, 30, 60]) {
        entry.metrics.run_time_secs = run_time_secs;
    }
    let rows = build_rows(
        &entries,
        &HashSet::from([2]),
        SortState::new(ColumnId::Memory),
    );

    let group = rows.iter().find(|row| row.pid == 2).unwrap();
    assert_eq!(group.metrics.run_time_secs, 900);
}

#[test]
fn a_collapsed_group_shows_the_ports_of_everything_inside_it() {
    let local = |port| ListeningPort::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let mut entries = tree();
    entries[2].ports = vec![local(5173)];
    entries[3].ports = vec![local(3000), local(9229)];
    entries[4].ports = vec![local(8080)];

    let expanded = build_rows(&entries, &HashSet::new(), SortState::new(ColumnId::Memory));
    let node = expanded.iter().find(|row| row.pid == 4).unwrap();
    assert_eq!(node.ports, vec![3000, 9229]);

    let collapsed = build_rows(
        &entries,
        &HashSet::from([2]),
        SortState::new(ColumnId::Memory),
    );
    let group = collapsed.iter().find(|row| row.pid == 2).unwrap();
    assert_eq!(group.ports, vec![3000, 5173, 9229]);
}

#[test]
fn a_collapsed_group_sorts_by_the_totals_it_shows() {
    let sort = SortState::new(ColumnId::Cpu);
    let entries = vec![
        entry(1, None, "root", 0., 0),
        entry(2, Some(1), "server", 1., 0),
        entry(3, Some(2), "child", 9., 0),
        entry(5, Some(1), "helper", 5., 0),
    ];
    assert_eq!(pids(&entries, &HashSet::new(), sort), vec![1, 5, 2, 3]);
    assert_eq!(pids(&entries, &HashSet::from([2]), sort), vec![1, 2, 5]);
}

#[test]
fn collapsing_a_process_without_children_changes_nothing() {
    let rows = build_rows(
        &tree(),
        &HashSet::from([5]),
        SortState::new(ColumnId::Memory),
    );
    let leaf = rows.iter().find(|row| row.pid == 5).unwrap();
    assert!(!leaf.is_collapsed);
    assert_eq!(leaf.metrics.memory_bytes, 90 * MB);
}

#[test]
fn an_entry_whose_parent_is_gone_becomes_a_root() {
    let entries = vec![entry(7, Some(999), "orphan", 0., 0)];
    let sort = SortState::new(ColumnId::ProcessName);
    let rows = build_rows(&entries, &HashSet::new(), sort);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].depth, 0);
}

#[test]
fn the_app_and_its_terminal_server_cannot_be_stopped() {
    assert!(!entry(1, None, "Coconut", 0., 0).can_be_stopped());
    assert!(!entry(2, Some(1), "Terminal Server", 0., 0).can_be_stopped());
    assert!(entry(3, Some(2), "zsh", 0., 0).can_be_stopped());
}

#[test]
fn every_tab_leads_with_the_process_name_and_sorts_by_one_of_its_own_columns() {
    for tab in MonitorTab::ALL {
        assert_eq!(tab.columns()[0], ColumnId::ProcessName);
        assert!(tab.columns().contains(&tab.default_sort().column));
        assert!(tab.columns().contains(&ColumnId::Pid));
    }
}

#[test]
fn cells_show_an_unknown_thread_count_as_a_dash() {
    let mut process = entry(1, None, "app", 0., 1);
    process.metrics.threads = 0;
    let sort = SortState::new(ColumnId::ProcessName);
    let rows = build_rows(&[process], &HashSet::new(), sort);
    assert_eq!(rows[0].cell(ColumnId::Threads), "—");
    assert_eq!(rows[0].cell(ColumnId::Pid), "1");
    assert_eq!(rows[0].cell(ColumnId::ProcessName), "app");
}

#[test]
fn total_metrics_counts_each_process_once() {
    let total = total_metrics(&tree());
    assert_eq!(total.cpu, 48.);
    assert_eq!(total.memory_bytes, 738 * MB);
    assert_eq!(total.threads, 10);
}

#[test]
fn keyboard_moves_stop_at_the_ends_of_the_table() {
    let sort = SortState::new(ColumnId::ProcessName);
    let rows = build_rows(&tree(), &HashSet::new(), sort);
    let first = rows[0].pid;
    let last = rows[rows.len() - 1].pid;

    assert_eq!(adjacent_pid(&rows, None, true), Some(first));
    assert_eq!(adjacent_pid(&rows, None, false), Some(last));
    assert_eq!(adjacent_pid(&rows, Some(first), false), Some(first));
    assert_eq!(adjacent_pid(&rows, Some(last), true), Some(last));
    assert_eq!(adjacent_pid(&rows, Some(first), true), Some(rows[1].pid));
    assert_eq!(adjacent_pid(&[], None, true), None);
    assert_eq!(adjacent_pid(&[], None, false), None);
}

#[test]
fn describes_the_app_helpers_and_interpreter_scripts() {
    let command = |args: &[&str]| args.iter().map(ToString::to_string).collect::<Vec<_>>();

    assert_eq!(
        describe_process("coconut", &[], true),
        ("Coconut".to_string(), None)
    );
    assert_eq!(
        describe_process("coconut", &command(&["coconut", "terminal-server"]), false),
        ("Terminal Server".to_string(), None)
    );
    assert_eq!(
        describe_process(
            "node",
            &command(&["node", "--stdio", "/x/bin/typescript-language-server"]),
            false
        ),
        (
            "node".to_string(),
            Some("typescript-language-server".to_string())
        )
    );
    assert_eq!(
        describe_process("zsh", &command(&["zsh", "script.sh"]), false),
        ("zsh".to_string(), None)
    );
}
