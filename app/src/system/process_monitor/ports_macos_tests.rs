use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener, TcpStream};

use super::listening_ports;
use crate::system::process_monitor::ports::ListeningPort;

#[test]
fn finds_the_ports_this_process_listens_on() {
    let ipv4 = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind IPv4");
    let ipv6 = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).expect("bind IPv6");
    let ipv4_port = ipv4.local_addr().unwrap().port();
    let ipv6_port = ipv6.local_addr().unwrap().port();

    let ports = listening_ports(std::process::id());
    assert!(ports.contains(&ListeningPort::new(
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        ipv4_port
    )));
    assert!(ports.contains(&ListeningPort::new(
        IpAddr::V6(Ipv6Addr::LOCALHOST),
        ipv6_port
    )));
}

#[test]
fn outgoing_connections_are_not_listening_ports() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    let server_port = listener.local_addr().unwrap().port();
    let client = TcpStream::connect(listener.local_addr().unwrap()).expect("connect");
    let client_port = client.local_addr().unwrap().port();

    let ports: Vec<u16> = listening_ports(std::process::id())
        .iter()
        .map(|listening| listening.port)
        .collect();
    assert!(ports.contains(&server_port));
    assert!(!ports.contains(&client_port));
}
