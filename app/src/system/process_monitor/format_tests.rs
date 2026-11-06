use super::{format_bytes, format_cpu_time, format_duration, format_rate};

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
fn formats_durations_from_the_largest_unit() {
    assert_eq!(format_duration(0), "0s");
    assert_eq!(format_duration(45), "45s");
    assert_eq!(format_duration(225), "3m 45s");
    assert_eq!(format_duration(3_605), "1h 0m 5s");
    assert_eq!(format_duration(93_825), "1d 2h 3m 45s");
    assert_eq!(format_duration(31 * 86_400), "1mo 1d 0h 0m 0s");
    assert_eq!(format_duration(365 * 86_400 + 61), "1y 0mo 0d 0h 1m 1s");
}

#[test]
fn cpu_time_under_a_second_is_not_shown_as_zero() {
    assert_eq!(format_cpu_time(0), "0s");
    assert_eq!(format_cpu_time(110), "<1s");
    assert_eq!(format_cpu_time(63_930), "1m 3s");
}
