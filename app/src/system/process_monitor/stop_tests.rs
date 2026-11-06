use std::os::unix::process::ExitStatusExt;

use command::blocking::Command;

use super::{StopMode, stop_process};

fn exit_signal(mode: StopMode) -> Option<i32> {
    let mut child = Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn sleep");
    stop_process(child.id(), mode).expect("signal the child");
    child.wait().expect("wait for the child").signal()
}

#[test]
fn quit_asks_the_process_to_exit() {
    assert_eq!(exit_signal(StopMode::Quit), Some(libc::SIGTERM));
}

#[test]
fn force_quit_ends_the_process() {
    assert_eq!(exit_signal(StopMode::ForceQuit), Some(libc::SIGKILL));
}

#[test]
fn stopping_a_process_that_does_not_exist_is_an_error() {
    assert!(stop_process(u32::MAX / 2, StopMode::Quit).is_err());
}
