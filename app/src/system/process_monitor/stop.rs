//! Stops a process, like Activity Monitor's Quit and Force Quit.
use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopMode {
    /// Asks the process to exit, so it can clean up.
    Quit,
    /// Ends the process immediately.
    ForceQuit,
}

#[cfg(unix)]
pub fn stop_process(pid: u32, mode: StopMode) -> io::Result<()> {
    let signal = match mode {
        StopMode::Quit => libc::SIGTERM,
        StopMode::ForceQuit => libc::SIGKILL,
    };
    // SAFETY: `kill` takes two integers and touches no memory of ours.
    let status = unsafe { libc::kill(pid as libc::pid_t, signal) };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
pub fn stop_process(pid: u32, mode: StopMode) -> io::Result<()> {
    let mut command = command::blocking::Command::new("taskkill");
    command.args(["/PID", &pid.to_string()]);
    if mode == StopMode::ForceQuit {
        command.arg("/F");
    }
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("taskkill exited with {status}")))
    }
}

#[cfg(target_family = "wasm")]
pub fn stop_process(_pid: u32, _mode: StopMode) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(all(test, unix))]
#[path = "stop_tests.rs"]
mod tests;
