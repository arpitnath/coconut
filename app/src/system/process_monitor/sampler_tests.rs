use super::ProcessSampler;

#[test]
fn sample_reports_this_process_as_the_root_of_the_tree() {
    let sample = ProcessSampler::new().sample(None);

    let root = &sample.entries[0];
    assert_eq!(root.pid, std::process::id());
    assert_eq!(root.parent, None);
    assert_eq!(root.name, "Coconut");
    assert!(root.metrics.memory_bytes > 0);
    assert!(root.metrics.real_memory_bytes > 0);
    assert!(sample.system.total_memory > 0);
    assert!(sample.system.used_memory > 0);
    assert!(sample.system.logical_cores > 0);
    assert!(sample.system.process_count > 0);
    assert_eq!(sample.details, None);
}

#[test]
fn the_first_sample_of_a_process_has_no_disk_rate() {
    let sample = ProcessSampler::new().sample(None);
    assert_eq!(sample.entries[0].metrics.read_rate, 0);
    assert_eq!(sample.entries[0].metrics.write_rate, 0);
    assert_eq!(sample.system.disk_read_rate, 0);
    assert_eq!(sample.system.disk_write_rate, 0);
}

#[test]
fn details_describe_the_inspected_process() {
    let pid = std::process::id();
    let details = ProcessSampler::new()
        .sample(Some(pid))
        .details
        .expect("this process exists");

    assert_eq!(details.pid, pid);
    assert!(details.path.is_some());
    assert!(details.command.is_some());
    assert!(details.working_directory.is_some());
}

#[test]
fn details_of_an_unknown_process_are_empty() {
    let sample = ProcessSampler::new().sample(Some(u32::MAX - 1));
    assert_eq!(sample.details, None);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_reports_threads_and_the_physical_footprint() {
    let keep_alive = std::thread::Builder::new()
        .name("process-sampler-test".to_string())
        .spawn(|| std::thread::sleep(std::time::Duration::from_secs(2)))
        .expect("spawn thread");

    let sample = ProcessSampler::new().sample(Some(std::process::id()));
    assert!(sample.entries[0].metrics.threads >= 2);
    assert!(sample.entries[0].metrics.memory_bytes > 0);

    let details = sample.details.expect("this process exists");
    let thread = details
        .threads
        .iter()
        .find(|thread| thread.name.as_deref() == Some("process-sampler-test"))
        .expect("the named thread is listed");
    assert_eq!(thread.state, "Waiting");
    keep_alive.join().expect("join thread");
}
