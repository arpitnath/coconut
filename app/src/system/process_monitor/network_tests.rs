use super::{NetworkTotals, is_own_nettop, network_usage, parse_nettop};

#[test]
fn only_the_apps_own_nettop_is_recognised() {
    assert!(is_own_nettop("nettop", true));
    assert!(!is_own_nettop("nettop", false));
    assert!(!is_own_nettop("zsh", true));
}

#[test]
fn parses_nettop_output_and_uses_only_the_last_sample() {
    let output = "\
,bytes_in,bytes_out,
Old Sample.42,1,2,
,bytes_in,bytes_out,
Google Chrome H.3169,18427156,20599,
com.apple.WebKit.77,10,20,
coconut.96007,0,0,
";
    let parsed = parse_nettop(output);
    assert_eq!(parsed.len(), 3);
    assert_eq!(parsed[&3169].received, 18_427_156);
    assert_eq!(parsed[&3169].sent, 20_599);
    assert_eq!(parsed[&77].sent, 20);
    assert!(!parsed.contains_key(&42));
}

#[test]
fn nettop_output_with_unexpected_rows_is_skipped() {
    assert!(parse_nettop("").is_empty());
    assert!(parse_nettop("garbage\n,,\nno-pid,1,2,\n").is_empty());
}

#[test]
fn network_rates_come_from_the_change_between_samples() {
    let totals = |received, sent| NetworkTotals { received, sent };
    let previous = [(1, totals(1_000, 500)), (2, totals(900, 900))].into();
    let current = [
        (1, totals(6_000, 1_500)),
        (2, totals(100, 100)),
        (3, totals(7_000, 7_000)),
    ]
    .into();

    let usage = network_usage(&previous, &current, 5.);
    assert_eq!(usage[&1].receive_rate, 1_000);
    assert_eq!(usage[&1].send_rate, 200);
    assert_eq!(usage[&1].totals.received, 6_000);
    // Shrinking totals and first sightings have no measurable rate yet.
    assert_eq!(usage[&2].receive_rate, 0);
    assert_eq!(usage[&3].receive_rate, 0);
}
