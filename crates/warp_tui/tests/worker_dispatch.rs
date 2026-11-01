use command::blocking::Command;

/// Verifies a worker invocation exits through worker dispatch without starting the TUI frontend.
#[test]
fn dispatches_worker_invocation_instead_of_tui_frontend() {
    let output = Command::new(env!("CARGO_BIN_EXE_warp-tui-oss"))
        .arg("remote-server-daemon")
        .arg("--help")
        .output()
        .expect("failed to invoke warp-tui worker");

    assert!(
        output.status.success(),
        "worker invocation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("Welcome to Warp TUI"),
        "worker invocation started the TUI frontend"
    );
}
