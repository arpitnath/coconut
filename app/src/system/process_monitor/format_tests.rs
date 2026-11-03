use super::{format_bytes, format_cpu_time, format_rate, format_run_time};

const MB: u64 = 1024 * 1024;

#[test]
fn formats_bytes_and_rates() {
    assert_eq!(format_bytes(512), "512 bytes");
    assert_eq!(format_bytes(2048), "2.0 KB");
    assert_eq!(format_bytes(5 * MB + MB / 2), "5.5 MB");
    assert_eq!(format_bytes(3 * 1024 * MB), "3.00 GB");
    assert_eq!(format_rate(2048), "2.0 KB/s");
}

#[test]
fn formats_cpu_time() {
    assert_eq!(format_cpu_time(0), "0:00.00");
    assert_eq!(format_cpu_time(83_450), "1:23.45");
    assert_eq!(format_cpu_time(3_725_000), "1:02:05.00");
}

#[test]
fn formats_run_time() {
    assert_eq!(format_run_time(59), "0m 59s");
    assert_eq!(format_run_time(3_900), "1h 5m");
    assert_eq!(format_run_time(90_000), "1d 1h");
}
