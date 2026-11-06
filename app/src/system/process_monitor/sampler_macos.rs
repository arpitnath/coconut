//! macOS process details that sysinfo does not report, read through `libproc`.
use std::ffi::{CStr, c_int, c_void};
use std::mem;

use libc::{
    PROC_PIDTASKINFO, PROC_PIDTHREADINFO, RUSAGE_INFO_V4, proc_pid_rusage, proc_pidinfo,
    proc_taskinfo, proc_threadinfo, rusage_info_t, rusage_info_v4,
};

use super::sample::ThreadSample;
use super::sampler::TaskStats;

/// From `<sys/proc_info.h>`; `libc` does not expose it.
const PROC_PIDLISTTHREADS: c_int = 6;
/// `pth_cpu_usage` counts thousandths of a core.
const THREAD_USAGE_PER_PERCENT: f32 = 10.;
/// Threads can start while they are being listed.
const EXTRA_THREAD_SLOTS: usize = 32;

fn proc_info<T>(pid: u32, flavor: c_int, arg: u64) -> Option<T> {
    let size = mem::size_of::<T>() as c_int;
    // SAFETY: `T` is a plain C struct, zeroed first, and the kernel writes at most `size` bytes.
    unsafe {
        let mut info: T = mem::zeroed();
        let written = proc_pidinfo(
            pid as c_int,
            flavor,
            arg,
            &mut info as *mut T as *mut c_void,
            size,
        );
        (written == size).then_some(info)
    }
}

fn thread_count(pid: u32) -> u32 {
    proc_info::<proc_taskinfo>(pid, PROC_PIDTASKINFO, 0)
        .map_or(0, |info| info.pti_threadnum.max(0) as u32)
}

/// What Activity Monitor calls Memory. Unlike resident size, it counts compressed pages.
fn footprint_bytes(pid: u32) -> Option<u64> {
    // SAFETY: `RUSAGE_INFO_V4` tells the kernel to fill exactly this zeroed struct.
    unsafe {
        let mut usage: rusage_info_v4 = mem::zeroed();
        let status = proc_pid_rusage(
            pid as c_int,
            RUSAGE_INFO_V4,
            &mut usage as *mut rusage_info_v4 as *mut rusage_info_t,
        );
        (status == 0).then_some(usage.ri_phys_footprint)
    }
}

pub(super) fn task_stats(pid: u32) -> TaskStats {
    TaskStats {
        threads: thread_count(pid),
        footprint_bytes: footprint_bytes(pid),
    }
}

fn thread_ids(pid: u32) -> Vec<u64> {
    let capacity = thread_count(pid) as usize + EXTRA_THREAD_SLOTS;
    let mut ids = vec![0u64; capacity];
    // SAFETY: the exact buffer size is passed, so the kernel cannot write past it.
    let written = unsafe {
        proc_pidinfo(
            pid as c_int,
            PROC_PIDLISTTHREADS,
            0,
            ids.as_mut_ptr() as *mut c_void,
            (capacity * mem::size_of::<u64>()) as c_int,
        )
    };
    ids.truncate(written.max(0) as usize / mem::size_of::<u64>());
    ids
}

fn state_name(run_state: c_int) -> &'static str {
    // TH_STATE_* from <mach/thread_info.h>.
    match run_state {
        1 => "Running",
        2 => "Stopped",
        3 => "Waiting",
        4 => "Uninterruptible",
        5 => "Halted",
        _ => "Unknown",
    }
}

fn thread_name(info: &proc_threadinfo) -> Option<String> {
    // SAFETY: the kernel NUL-terminates `pth_name`, and the struct was zeroed first.
    let name = unsafe { CStr::from_ptr(info.pth_name.as_ptr()) };
    let name = name.to_string_lossy();
    (!name.is_empty()).then(|| name.into_owned())
}

/// Busiest first.
pub(super) fn threads(pid: u32) -> Vec<ThreadSample> {
    let mut threads: Vec<_> = thread_ids(pid)
        .into_iter()
        .filter_map(|id| {
            let info = proc_info::<proc_threadinfo>(pid, PROC_PIDTHREADINFO, id)?;
            Some(ThreadSample {
                name: thread_name(&info),
                cpu: info.pth_cpu_usage as f32 / THREAD_USAGE_PER_PERCENT,
                state: state_name(info.pth_run_state).to_string(),
            })
        })
        .collect();
    threads.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    threads
}
