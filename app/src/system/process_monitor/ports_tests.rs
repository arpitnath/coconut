use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use super::{ListeningPort, port_badge};

#[test]
fn addresses_read_like_a_url_host_and_port() {
    let loopback = ListeningPort::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 3000);
    assert_eq!(loopback.to_string(), "127.0.0.1:3000");

    let ipv6 = ListeningPort::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 5173);
    assert_eq!(ipv6.to_string(), "[::1]:5173");
}

#[test]
fn listening_on_every_address_shows_a_star() {
    let ipv4 = ListeningPort::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8080);
    let ipv6 = ListeningPort::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 8080);
    assert_eq!(ipv4.to_string(), "*:8080");
    assert_eq!(ipv4, ipv6);
}

#[test]
fn the_badge_shows_the_lowest_port_and_counts_the_rest() {
    assert_eq!(port_badge(&[]), None);
    assert_eq!(port_badge(&[3000]).as_deref(), Some("3000"));
    assert_eq!(port_badge(&[5173, 3000, 9229]).as_deref(), Some("3000 +2"));
}
