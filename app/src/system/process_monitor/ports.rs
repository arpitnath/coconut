//! TCP ports a process is listening on.
use std::fmt;
use std::net::{IpAddr, SocketAddr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ListeningPort {
    pub port: u16,
    /// `None` when the process listens on every address.
    pub address: Option<IpAddr>,
}

impl ListeningPort {
    pub fn new(address: IpAddr, port: u16) -> Self {
        Self {
            port,
            address: (!address.is_unspecified()).then_some(address),
        }
    }
}

impl fmt::Display for ListeningPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.address {
            Some(address) => SocketAddr::new(address, self.port).fmt(f),
            None => write!(f, "*:{}", self.port),
        }
    }
}

/// The lowest port, plus how many others there are: `3000` or `3000 +2`.
pub fn port_badge(ports: &[u16]) -> Option<String> {
    let lowest = ports.iter().min()?;
    Some(match ports.len() - 1 {
        0 => lowest.to_string(),
        others => format!("{lowest} +{others}"),
    })
}

#[cfg(test)]
#[path = "ports_tests.rs"]
mod tests;
