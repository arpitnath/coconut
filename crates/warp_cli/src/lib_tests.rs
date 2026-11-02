use super::*;

#[test]
fn identifies_worker_subcommands() {
    assert!(is_worker_invocation("remote-server-proxy"));

    #[cfg(unix)]
    assert!(is_worker_invocation(&terminal_server_subcommand()));
    assert!(!is_worker_invocation("--prompt"));
}
